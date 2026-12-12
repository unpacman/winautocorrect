//! Platform-agnostic pipeline worker loop.
//!
//! Owns the [`InputPipeline`] on ONE dedicated thread: it drains the bounded hook queue,
//! handles out-of-band commands (manual undo, stop), and runs a periodic idle callback
//! (used by the app to hot-reload settings written by other processes). The hook callback
//! never touches the pipeline; it only pushes into the lock-free queue.

use std::time::Duration;

use crossbeam_channel::{select, Receiver};

use crate::pipeline::{InputPipeline, ManualUndoSource, PipelineEventOutcome};
use crate::traits::{ClipboardGuard, TextInjector, WindowFocusProvider};

/// Interval of the idle callback while no input arrives.
pub const IDLE_TICK: Duration = Duration::from_millis(250);

/// Commands accepted by the worker besides keystrokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerCommand {
    /// Undo the most recent automatic correction (tray menu / shortcut / AutoHotkey).
    UndoLast(ManualUndoSource),
    /// Replace the word with suggestion number N (0-based) from the popup.
    AcceptSuggestion(u8),
    /// Stop the loop and return.
    Stop,
}

/// Runs until [`WorkerCommand::Stop`] is received or the command channel disconnects.
///
/// - `clock_ms` must be the same monotonic millisecond clock that stamps hook events.
/// - `on_idle` runs at most once per [`IDLE_TICK`] while idle (and is skipped under load).
/// - `on_outcome` observes each processed event's outcome (metrics/diagnostics; it must
///   never log typed text).
pub fn run_pipeline_worker<F, I, C>(
    mut pipeline: InputPipeline<F, I, C>,
    commands: Receiver<WorkerCommand>,
    clock_ms: impl Fn() -> u64,
    mut on_idle: impl FnMut(),
    mut on_outcome: impl FnMut(&PipelineEventOutcome),
) where
    F: WindowFocusProvider,
    I: TextInjector,
    C: ClipboardGuard,
{
    let events = pipeline.receiver().clone();
    loop {
        select! {
            recv(events) -> ev => match ev {
                Ok(ev) => {
                    let seq = ev.seq_id;
                    let out = pipeline.process_event(ev, clock_ms());
                    pipeline.notify_processed(seq);
                    on_outcome(&out);
                }
                Err(_) => return,
            },
            recv(commands) -> cmd => {
                if matches!(cmd, Ok(WorkerCommand::UndoLast(_) | WorkerCommand::AcceptSuggestion(_))) {
                    // Input that arrived before the command must be seen first, otherwise the
                    // freshness checks below could not tell that the user kept typing.
                    while let Ok(ev) = events.try_recv() {
                        let seq = ev.seq_id;
                        let out = pipeline.process_event(ev, clock_ms());
                        pipeline.notify_processed(seq);
                        on_outcome(&out);
                    }
                }
                match cmd {
                    Ok(WorkerCommand::UndoLast(src)) => {
                        if let Some(out) = pipeline.trigger_manual_undo(src, clock_ms()) {
                            on_outcome(&out);
                        }
                    }
                    Ok(WorkerCommand::AcceptSuggestion(i)) => {
                        if let Some(out) = pipeline.accept_suggestion(usize::from(i), clock_ms()) {
                            on_outcome(&out);
                        }
                    }
                    Ok(WorkerCommand::Stop) | Err(_) => return,
                }
            },
            default(IDLE_TICK) => on_idle(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::CompatManager;
    use crate::mock::{MockClipboard, MockWindowFocus, SimulatedTextField};
    use crate::traits::KeyEventKind;
    use ac_core::CorrectionEngine;
    use ac_storage::config::AppConfig;
    use crossbeam_channel::unbounded;
    use parking_lot::RwLock;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn worker_corrects_undoes_idles_and_stops_cleanly() {
        let engine = Arc::new(RwLock::new(CorrectionEngine::default()));
        let config = Arc::new(RwLock::new(AppConfig::default()));
        let focus = Arc::new(MockWindowFocus::default());
        let field = Arc::new(SimulatedTextField::default());
        let clip = Arc::new(MockClipboard::default());
        let (prod, pipe) = InputPipeline::create(
            64,
            engine,
            config,
            Arc::new(CompatManager::new()),
            Arc::clone(&focus),
            Arc::clone(&field),
            clip,
        );
        let (cmd_tx, cmd_rx) = unbounded();
        let idles = Arc::new(AtomicUsize::new(0));
        let corrected = Arc::new(AtomicUsize::new(0));
        let undone = Arc::new(AtomicUsize::new(0));
        let (i2, c2, u2) = (idles.clone(), corrected.clone(), undone.clone());

        let handle = std::thread::spawn(move || {
            run_pipeline_worker(
                pipe,
                cmd_rx,
                || 100,
                move || {
                    i2.fetch_add(1, Ordering::SeqCst);
                },
                move |o| match o {
                    PipelineEventOutcome::AutoCorrected { .. } => {
                        c2.fetch_add(1, Ordering::SeqCst);
                    }
                    PipelineEventOutcome::Undone { .. } => {
                        u2.fetch_add(1, Ordering::SeqCst);
                    }
                    _ => {}
                },
            )
        });

        for ch in ['t', 'e', 'h'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 100);
        }
        field.type_char(' ');
        prod.push_from_hook(KeyEventKind::Delimiter(' '), 100);

        let wait = |flag: &Arc<AtomicUsize>| {
            for _ in 0..200 {
                if flag.load(Ordering::SeqCst) > 0 {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            false
        };
        assert!(wait(&corrected), "worker must auto-correct");
        assert_eq!(field.contents(), "the ");

        cmd_tx
            .send(WorkerCommand::UndoLast(ManualUndoSource::Shortcut))
            .expect("send");
        assert!(wait(&undone), "manual undo must run on the worker");
        assert_eq!(field.contents(), "teh ");

        assert!(wait(&idles), "idle callback must fire while idle");
        cmd_tx.send(WorkerCommand::Stop).expect("send");
        handle.join().expect("worker thread exits cleanly");
    }

    #[test]
    fn worker_reports_each_processed_event_for_key_holding() {
        let config = Arc::new(RwLock::new(AppConfig::default()));
        let (prod, mut pipe) = InputPipeline::create(
            16,
            Arc::new(RwLock::new(CorrectionEngine::default())),
            Arc::clone(&config),
            Arc::new(CompatManager::new()),
            Arc::new(MockWindowFocus::default()),
            Arc::new(SimulatedTextField::default()),
            Arc::new(MockClipboard::default()),
        );
        let seen = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let seen2 = Arc::clone(&seen);
        pipe.set_processed_notifier(Box::new(move |seq, useful| {
            seen2.lock().push((seq, useful))
        }));
        let (cmd_tx, cmd_rx) = unbounded();
        let h = std::thread::spawn(move || run_pipeline_worker(pipe, cmd_rx, || 0, || {}, |_| {}));
        let s1 = prod
            .push_from_hook(KeyEventKind::Char('a'), 0)
            .expect("queued");
        let s2 = prod
            .push_from_hook(KeyEventKind::Delimiter(' '), 0)
            .expect("queued");
        for _ in 0..200 {
            if seen.lock().len() == 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*seen.lock(), vec![(s1, true), (s2, true)]);
        // Switched off in settings: events are still reported, but holding is not useful.
        config.write().replacement.hold_keys_during_fix = false;
        let s3 = prod
            .push_from_hook(KeyEventKind::Delimiter(' '), 0)
            .expect("queued");
        for _ in 0..200 {
            if seen.lock().len() == 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(seen.lock().last().copied(), Some((s3, false)));
        cmd_tx.send(WorkerCommand::Stop).expect("send");
        h.join().expect("exits");
    }

    #[test]
    fn worker_exits_when_command_channel_disconnects() {
        let (_prod, pipe) = InputPipeline::create(
            16,
            Arc::new(RwLock::new(CorrectionEngine::default())),
            Arc::new(RwLock::new(AppConfig::default())),
            Arc::new(CompatManager::new()),
            Arc::new(MockWindowFocus::default()),
            Arc::new(SimulatedTextField::default()),
            Arc::new(MockClipboard::default()),
        );
        let (cmd_tx, cmd_rx) = unbounded::<WorkerCommand>();
        let h = std::thread::spawn(move || run_pipeline_worker(pipe, cmd_rx, || 0, || {}, |_| {}));
        drop(cmd_tx);
        h.join().expect("exits on disconnect");
    }
}
