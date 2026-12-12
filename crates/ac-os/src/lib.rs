//! `ac-os`: OS-isolated input monitoring, compatibility profiles, safe replacement,
//! immediate Backspace undo, startup integration, and cross-platform mock harness.

pub mod compat;
pub mod input_hold;
pub mod keymap;
pub mod mock;
pub mod pipeline;
pub mod replacement;
pub mod traits;
pub mod worker;

#[cfg(windows)]
pub mod uia;
#[cfg(windows)]
pub mod windows_impl;
#[cfg(windows)]
pub mod windows_runtime;

pub use compat::{AppCategory, CompatDecision, CompatManager};
pub use pipeline::{
    InputPipeline, InputQueueProducer, ManualUndoSource, PendingSuggestion, PendingUndo,
    PipelineEventOutcome, ProcessedNotifier, DEFAULT_QUEUE_CAPACITY, MAX_SUGGESTIONS,
    SUGGESTION_LIFETIME_MS,
};
pub use replacement::{ReplacementCoordinator, ReplacementOutcome, ReplacementRequest};
pub use traits::{
    ActiveWindowInfo, ClipboardGuard, ClipboardSnapshot, InjectionMethod, KeyEventKind, OsError,
    OsResult, SequencedKeyEvent, StartupRegistrar, StartupStatus, TextInjector, TrayMenuAction,
    TrayStatus, WindowFocusProvider, SYNTHETIC_EVENT_TAG,
};
pub use worker::{run_pipeline_worker, WorkerCommand};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockClipboard, MockStartupRegistrar, MockWindowFocus, SimulatedTextField};
    use ac_core::CorrectionEngine;
    use ac_storage::config::AppConfig;
    use parking_lot::RwLock;
    use std::path::Path;
    use std::sync::Arc;

    type Harness = (
        InputQueueProducer,
        InputPipeline<MockWindowFocus, SimulatedTextField, MockClipboard>,
        Arc<MockWindowFocus>,
        Arc<SimulatedTextField>,
        Arc<MockClipboard>,
        Arc<CompatManager>,
    );

    fn setup_harness() -> Harness {
        let engine = Arc::new(RwLock::new(CorrectionEngine::default()));
        let config = Arc::new(RwLock::new(AppConfig::default()));
        let compat = Arc::new(CompatManager::new());
        let focus = Arc::new(MockWindowFocus::default());
        let field = Arc::new(SimulatedTextField::new());
        let clip = Arc::new(MockClipboard::default());

        let (prod, pipe) = InputPipeline::create(
            64,
            engine,
            config,
            Arc::clone(&compat),
            Arc::clone(&focus),
            Arc::clone(&field),
            Arc::clone(&clip),
        );
        (prod, pipe, focus, field, clip, compat)
    }

    #[test]
    fn end_to_end_autocorrect_and_loop_free_backspace_undo() {
        let (prod, mut pipe, _focus, field, _clip, _compat) = setup_harness();

        // User types "teh "
        for ch in ['t', 'e', 'h'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        field.type_char(' ');
        prod.push_from_hook(KeyEventKind::Delimiter(' '), 20);

        let outcomes = pipe.drain_pending(25);
        assert!(outcomes.iter().any(|o| matches!(
            o,
            PipelineEventOutcome::AutoCorrected { original, replacement, .. }
            if original == "teh" && replacement == "the"
        )));
        assert_eq!(field.contents(), "the ");

        // User immediately presses Backspace -> restores exact "teh "
        field.press_backspace();
        prod.push_from_hook(KeyEventKind::Backspace, 30);
        let undo_outcomes = pipe.drain_pending(35);
        assert!(undo_outcomes.iter().any(|o| matches!(
            o,
            PipelineEventOutcome::Undone { restored_original, .. } if restored_original == "teh"
        )));
        assert_eq!(field.contents(), "teh ");
    }

    #[test]
    fn untrackable_key_taints_word_until_delimiter_and_never_corrupts() {
        let (prod, mut pipe, _focus, field, _clip, _compat) = setup_harness();
        // The user types "te" + dead-key composed char + "h": the screen text differs from
        // what the hook can track, so "teh"-like leftovers must NOT be corrected.
        for ch in ['t', 'e'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        field.type_char('é');
        prod.push_from_hook(KeyEventKind::Untrackable, 11);
        field.type_char('h');
        prod.push_from_hook(KeyEventKind::Char('h'), 12);
        field.type_char(' ');
        prod.push_from_hook(KeyEventKind::Delimiter(' '), 13);
        let out = pipe.drain_pending(20);
        assert!(
            !out.iter()
                .any(|o| matches!(o, PipelineEventOutcome::AutoCorrected { .. })),
            "{out:?}"
        );
        assert_eq!(field.contents(), "teéh ");

        // Tracking resumes cleanly with the next word.
        for ch in ['t', 'e', 'h'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 30);
        }
        field.type_char(' ');
        prod.push_from_hook(KeyEventKind::Delimiter(' '), 31);
        let out2 = pipe.drain_pending(40);
        assert!(out2
            .iter()
            .any(|o| matches!(o, PipelineEventOutcome::AutoCorrected { .. })));
        assert_eq!(field.contents(), "teéh the ");
    }

    #[test]
    fn stale_input_race_aborts_replacement_cleanly() {
        let (prod, mut pipe, _focus, field, _clip, _compat) = setup_harness();

        for ch in ['t', 'e', 'h'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        field.type_char(' ');
        let delim_seq = prod
            .push_from_hook(KeyEventKind::Delimiter(' '), 20)
            .expect("seq");

        // User keeps typing BEFORE the worker evaluates the delimiter!
        field.type_char('x');
        let next_seq = prod
            .push_from_hook(KeyEventKind::Char('x'), 21)
            .expect("next_seq");
        assert!(next_seq > delim_seq);

        let outcomes = pipe.drain_pending(25);
        assert!(outcomes
            .iter()
            .any(|o| matches!(o, PipelineEventOutcome::ReplacementAborted(_))));
        // Original text is untouched — zero corruption!
        assert_eq!(field.contents(), "teh x");
    }

    #[test]
    fn focus_switch_mid_evaluation_aborts_safely() {
        let (prod, mut pipe, focus, field, _clip, _compat) = setup_harness();

        for ch in ['t', 'e', 'h'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        field.type_char(' ');
        prod.push_from_hook(KeyEventKind::Delimiter(' '), 20);

        // Process the 3 chars in window 1, then switch to window 2 before delimiter
        let mut drained = 0;
        while drained < 3 {
            let ev = pipe.receiver().try_recv().expect("ev");
            pipe.process_event(ev, 21);
            drained += 1;
        }
        focus.set_window(ActiveWindowInfo {
            window_id: 2,
            process_name: "notepad.exe".into(),
            ..Default::default()
        });
        let delim_ev = pipe.receiver().try_recv().expect("delim");
        let outcome = pipe.process_event(delim_ev, 22);
        assert_eq!(outcome, PipelineEventOutcome::ResetBuffer);
        assert_eq!(field.contents(), "teh ");
    }

    #[test]
    fn password_fields_and_ides_never_autocorrected() {
        let (prod, mut pipe, focus, field, _clip, _compat) = setup_harness();

        // Password field
        focus.set_window(ActiveWindowInfo {
            window_id: 99,
            process_name: "chrome.exe".into(),
            is_password_field: true,
            ..Default::default()
        });
        for ch in ['t', 'e', 'h'] {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        field.type_char(' ');
        prod.push_from_hook(KeyEventKind::Delimiter(' '), 20);
        let _ = pipe.drain_pending(25);
        assert_eq!(field.contents(), "teh ");

        // IDE (VS Code): careful mode by default (owner's decision 2026-12-12), fully off
        // when `disable_in_ides` is set.
        let field2 = Arc::new(SimulatedTextField::new());
        let mut cfg = AppConfig::default();
        let compat = CompatManager::new();
        let ide_win = ActiveWindowInfo {
            window_id: 100,
            process_name: "Code.exe".into(),
            ..Default::default()
        };
        let d = compat.evaluate(&ide_win, &cfg.compatibility);
        assert!(d.allows_autocorrect());
        assert_eq!(d.mode, ac_storage::AppCompatMode::Conservative);
        cfg.compatibility.disable_in_ides = true;
        assert!(!compat
            .evaluate(&ide_win, &cfg.compatibility)
            .allows_autocorrect());
        let _ = field2;
    }

    #[test]
    fn bounded_queue_overflow_never_blocks_and_tracks_drops() {
        let (prod, mut pipe, _focus, _field, _clip, _compat) = setup_harness();
        for i in 0..200 {
            prod.push_from_hook(KeyEventKind::Char('a'), i);
        }
        assert!(prod.dropped_count() > 0);
        let _ = pipe.drain_pending(300);
    }

    #[test]
    fn clipboard_interference_preserves_user_clipboard() {
        let focus = Arc::new(MockWindowFocus::default());
        let field = Arc::new(SimulatedTextField::new());
        let clip = Arc::new(MockClipboard::new(Some("important_user_text".into())));
        let seq = Arc::new(std::sync::atomic::AtomicU64::new(5));
        let coord = ReplacementCoordinator::new(focus, field, Arc::clone(&clip), seq);

        // Non-text format (e.g., screenshot) aborts without touching clipboard
        clip.set_non_text_format(true);
        let mut cfg = ac_storage::config::AppConfig::default().replacement;
        cfg.prefer_unicode_send_input = false;
        cfg.allow_clipboard_fallback = true;

        let req = ReplacementRequest {
            expected_seq_id: 5,
            expected_window_id: 1,
            original_word: "teh".into(),
            replacement_word: "the".into(),
            trailing_delimiter: Some(' '),
            decision_age_ms: 5,
        };
        assert!(coord.apply(&req, &cfg).is_err());
        assert_eq!(clip.current_text().as_deref(), Some("important_user_text"));
    }

    #[test]
    fn startup_relocation_detection_and_repair() {
        let reg = MockStartupRegistrar::new();
        let p1 = Path::new(r"C:\Portable Apps\AutoCorrect\AutoCorrect.exe");
        let p2 = Path::new(r"D:\Moved Folder\AutoCorrect.exe");

        assert_eq!(reg.inspect(p1).expect("inspect"), StartupStatus::Disabled);
        reg.enable(p1).expect("enable");
        assert!(matches!(
            reg.inspect(p1).expect("ok"),
            StartupStatus::EnabledCurrentPath(_)
        ));
        assert!(matches!(
            reg.inspect(p2).expect("stale"),
            StartupStatus::EnabledStalePath { .. }
        ));
        // Repair
        reg.enable(p2).expect("repair");
        assert!(matches!(
            reg.inspect(p2).expect("repaired"),
            StartupStatus::EnabledCurrentPath(_)
        ));
        reg.disable().expect("disable");
        assert_eq!(reg.inspect(p2).expect("disabled"), StartupStatus::Disabled);
    }
}

#[cfg(test)]
mod manual_undo_and_suggestion_tests;
