//! Non-blocking bounded input pipeline, word-boundary state machine, and
//! loop-free immediate Backspace Undo manager.
//!
//! Design guarantees:
//! - Hook callback (`InputQueueProducer::push_from_hook`) performs ZERO allocations,
//!   ZERO dictionary lookups, ZERO I/O, and NEVER blocks (`try_send` on bounded channel).
//! - Queue overflow cleanly increments a drop counter and signals a buffer reset so
//!   partial/corrupted word state is never evaluated.
//! - Immediate Backspace after an auto-correction restores the exact original word
//!   and delimiter within `MAX_UNDO_WINDOW_MS` and records a one-shot suppression
//!   token so it cannot loop.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use parking_lot::RwLock;

use ac_core::{CorrectionDecision, CorrectionEngine, DecisionKind, WordContext};
use ac_storage::config::AppConfig;

use crate::compat::CompatManager;
use crate::replacement::{ReplacementCoordinator, ReplacementRequest};
use crate::traits::{
    ClipboardGuard, KeyEventKind, SequencedKeyEvent, TextInjector, WindowFocusProvider,
};

pub const DEFAULT_QUEUE_CAPACITY: usize = 256;
const MAX_WORD_BUFFER_CHARS: usize = 64;
/// Maximum elapsed time (ms) after an auto-correction during which Backspace acts as Undo.
pub const MAX_UNDO_WINDOW_MS: u64 = 5_000;
/// How long the last correction stays undoable from the tray menu / undo shortcut.
pub const MAX_MANUAL_UNDO_WINDOW_MS: u64 = 60_000;
/// How long a suggestion offered in the popup can be picked.
pub const SUGGESTION_LIFETIME_MS: u64 = 8_000;
/// At most this many candidates are offered (picked with Ctrl+1..Ctrl+3).
pub const MAX_SUGGESTIONS: usize = 3;
/// A tray-menu undo involves exactly two mouse presses (open the menu, click the item).
/// More presses mean the caret may have moved, so the undo is refused.
const MAX_MOUSE_PRESSES_FOR_TRAY_UNDO: u32 = 2;

/// Where a manual undo request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualUndoSource {
    /// Global shortcut or AutoHotkey command: valid only if NOTHING was typed or clicked since.
    Shortcut,
    /// Tray menu: the two mouse presses needed to use the menu are tolerated, typing is not.
    TrayMenu,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ManualUndo {
    undo: PendingUndo,
    /// Input sequence id right after the correction was typed.
    seq_id: u64,
    mouse_presses: u32,
}

/// A moderate-confidence suggestion currently shown in the popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSuggestion {
    pub window_id: u64,
    pub original_word: String,
    pub candidates: Vec<String>,
    pub trailing_delimiter: Option<char>,
    seq_id: u64,
    created_at_ms: u64,
}

/// State of the most recent automatic correction, eligible for immediate Backspace undo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUndo {
    pub window_id: u64,
    pub original_word: String,
    pub replacement_word: String,
    pub trailing_delimiter: Option<char>,
    pub applied_at_ms: u64,
}

/// Non-blocking producer handle held by the Windows keyboard hook callback.
#[derive(Clone)]
pub struct InputQueueProducer {
    tx: Sender<SequencedKeyEvent>,
    seq_counter: Arc<AtomicU64>,
    dropped_events: Arc<AtomicU64>,
    enabled: Arc<AtomicBool>,
}

impl InputQueueProducer {
    /// Called inside the low-level keyboard hook callback.
    /// Strictly O(1), non-blocking, lock-free.
    pub fn push_from_hook(&self, kind: KeyEventKind, timestamp_ms: u64) -> Option<u64> {
        if !self.enabled.load(Ordering::Acquire) {
            return None;
        }
        let seq_id = self.seq_counter.fetch_add(1, Ordering::AcqRel) + 1;
        let ev = SequencedKeyEvent {
            seq_id,
            timestamp_ms,
            kind,
        };
        match self.tx.try_send(ev) {
            Ok(()) => Some(seq_id),
            Err(TrySendError::Full(_)) => {
                self.dropped_events.fetch_add(1, Ordering::Relaxed);
                None
            }
            Err(TrySendError::Disconnected(_)) => None,
        }
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped_events.load(Ordering::Relaxed)
    }

    pub fn latest_seq_id(&self) -> u64 {
        self.seq_counter.load(Ordering::Acquire)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Release);
    }
}

/// Outcome of processing a single queued input event (useful for tests & metrics).
#[derive(Debug, Clone, PartialEq)]
pub enum PipelineEventOutcome {
    Buffered,
    ResetBuffer,
    SkippedDisabledOrCompat(String),
    NoChange(CorrectionDecision),
    Suggested(CorrectionDecision),
    /// The user picked a candidate from the suggestions popup.
    SuggestionAccepted {
        original: String,
        replacement: String,
        delimiter: Option<char>,
    },
    AutoCorrected {
        original: String,
        replacement: String,
        delimiter: Option<char>,
    },
    ReplacementAborted(String),
    Undone {
        restored_original: String,
        delimiter: Option<char>,
    },
}

/// Stateful worker processor consuming events from the bounded hook queue.
pub struct InputPipeline<F, I, C>
where
    F: WindowFocusProvider,
    I: TextInjector,
    C: ClipboardGuard,
{
    rx: Receiver<SequencedKeyEvent>,
    seq_counter: Arc<AtomicU64>,
    enabled: Arc<AtomicBool>,
    engine: Arc<RwLock<CorrectionEngine>>,
    config: Arc<RwLock<AppConfig>>,
    compat: Arc<CompatManager>,
    focus: Arc<F>,
    coordinator: ReplacementCoordinator<F, I, C>,

    // Transient typing state (never logged or persisted)
    word_buf: String,
    word_buf_overflowed: bool,
    /// Set by `KeyEventKind::Untrackable`; the current word is never corrected.
    word_tainted: bool,
    last_window_id: Option<u64>,
    at_sentence_start: bool,
    previous_word: Option<String>,
    pending_undo: Option<PendingUndo>,
    /// Last correction, for the undo shortcut / tray menu (survives mouse presses only).
    manual_undo: Option<ManualUndo>,
    /// Suggestion currently offered in the popup (cleared by the next input event).
    pending_suggestion: Option<PendingSuggestion>,
    /// One-shot suppression to guarantee Backspace undo never triggers a re-correction loop.
    suppressed_word_once: Option<String>,
    last_processed_seq: u64,
    /// Whether the last event reached the correction logic (autocorrect on, window allowed) and
    /// holding keys during a fix is switched on: only then is holding keys worth it.
    hold_useful: bool,
    /// Told after each event is fully processed (see [`InputPipeline::notify_processed`]).
    processed_notifier: Option<ProcessedNotifier>,
}

/// Callback run on the worker thread after an event is fully handled: `(seq_id, hold_useful)`.
/// The Windows host uses it to release keys held while the word was being fixed.
pub type ProcessedNotifier = Box<dyn Fn(u64, bool) + Send>;

impl<F, I, C> InputPipeline<F, I, C>
where
    F: WindowFocusProvider,
    I: TextInjector,
    C: ClipboardGuard,
{
    pub fn create(
        capacity: usize,
        engine: Arc<RwLock<CorrectionEngine>>,
        config: Arc<RwLock<AppConfig>>,
        compat: Arc<CompatManager>,
        focus: Arc<F>,
        injector: Arc<I>,
        clipboard: Arc<C>,
    ) -> (InputQueueProducer, Self) {
        let (tx, rx) = bounded(capacity.max(16));
        let seq_counter = Arc::new(AtomicU64::new(0));
        let dropped_events = Arc::new(AtomicU64::new(0));
        let enabled = Arc::new(AtomicBool::new(config.read().general.enabled));

        let coordinator = ReplacementCoordinator::new(
            Arc::clone(&focus),
            injector,
            clipboard,
            Arc::clone(&seq_counter),
        );

        let producer = InputQueueProducer {
            tx,
            seq_counter: Arc::clone(&seq_counter),
            dropped_events,
            enabled: Arc::clone(&enabled),
        };

        let pipeline = Self {
            rx,
            seq_counter,
            enabled,
            engine,
            config,
            compat,
            focus,
            coordinator,
            word_buf: String::with_capacity(MAX_WORD_BUFFER_CHARS),
            word_buf_overflowed: false,
            word_tainted: false,
            last_window_id: None,
            at_sentence_start: true,
            previous_word: None,
            pending_undo: None,
            manual_undo: None,
            pending_suggestion: None,
            suppressed_word_once: None,
            last_processed_seq: 0,
            hold_useful: false,
            processed_notifier: None,
        };

        (producer, pipeline)
    }

    pub fn receiver(&self) -> &Receiver<SequencedKeyEvent> {
        &self.rx
    }

    /// Installs the callback run after each event is fully processed.
    pub fn set_processed_notifier(&mut self, notifier: ProcessedNotifier) {
        self.processed_notifier = Some(notifier);
    }

    /// Whether holding keys during a fix is useful for the last processed event.
    pub fn hold_useful(&self) -> bool {
        self.hold_useful
    }

    /// Reports that event `seq_id` is done, including any replacement it sent. The worker calls
    /// this after [`InputPipeline::process_event`].
    pub fn notify_processed(&self, seq_id: u64) {
        if let Some(n) = &self.processed_notifier {
            n(seq_id, self.hold_useful);
        }
    }

    pub fn pending_undo(&self) -> Option<&PendingUndo> {
        self.pending_undo.as_ref()
    }

    /// Manually triggers undo of the last automatic correction (undo shortcut, AutoHotkey,
    /// tray menu). The caller must process queued events first (the worker does); any event
    /// still unprocessed changes the sequence id and makes this refuse. Refused when anything was typed since the correction
    /// (or, for the tray menu, when the mouse was pressed more than the menu needs), when it is
    /// older than [`MAX_MANUAL_UNDO_WINDOW_MS`], or when another window has focus.
    pub fn trigger_manual_undo(
        &mut self,
        source: ManualUndoSource,
        now_ms: u64,
    ) -> Option<PipelineEventOutcome> {
        let mu = self.manual_undo.take()?;
        let fresh = now_ms.saturating_sub(mu.undo.applied_at_ms) <= MAX_MANUAL_UNDO_WINDOW_MS;
        let untouched = match source {
            ManualUndoSource::Shortcut => {
                mu.mouse_presses == 0 && self.seq_counter.load(Ordering::Acquire) == mu.seq_id
            }
            ManualUndoSource::TrayMenu => {
                mu.mouse_presses <= MAX_MOUSE_PRESSES_FOR_TRAY_UNDO
                    && self.seq_counter.load(Ordering::Acquire)
                        == mu.seq_id + u64::from(mu.mouse_presses)
            }
        };
        if !fresh || !untouched {
            return Some(PipelineEventOutcome::ReplacementAborted(
                "Nothing to undo: text was typed or clicked since the last correction.".into(),
            ));
        }
        let undo = mu.undo;
        self.pending_undo = None;
        match self.coordinator.apply_undo(
            undo.window_id,
            &undo.replacement_word,
            &undo.original_word,
            undo.trailing_delimiter,
            0,
        ) {
            Ok(_) => {
                self.suppressed_word_once = Some(undo.original_word.clone());
                self.word_buf.clear();
                Some(PipelineEventOutcome::Undone {
                    restored_original: undo.original_word,
                    delimiter: undo.trailing_delimiter,
                })
            }
            Err(e) => Some(PipelineEventOutcome::ReplacementAborted(e.to_string())),
        }
    }

    /// The suggestion currently offered, if any.
    pub fn pending_suggestion(&self) -> Option<&PendingSuggestion> {
        self.pending_suggestion.as_ref()
    }

    /// Replaces the word that triggered the current suggestion with candidate `index`
    /// (0-based). Only allowed while nothing at all was typed or clicked since the
    /// suggestion appeared, within [`SUGGESTION_LIFETIME_MS`], in the same window.
    /// Backspace right after an accepted suggestion restores what was typed.
    pub fn accept_suggestion(&mut self, index: usize, now_ms: u64) -> Option<PipelineEventOutcome> {
        let sug = self.pending_suggestion.take()?;
        let chosen = sug.candidates.get(index)?.clone();
        if self.seq_counter.load(Ordering::Acquire) != sug.seq_id
            || now_ms.saturating_sub(sug.created_at_ms) > SUGGESTION_LIFETIME_MS
        {
            return Some(PipelineEventOutcome::ReplacementAborted(
                "Suggestion expired: text was typed or clicked after it appeared.".into(),
            ));
        }
        match self.coordinator.apply_undo(
            sug.window_id,
            &sug.original_word,
            &chosen,
            sug.trailing_delimiter,
            0,
        ) {
            Ok(_) => {
                let undo = PendingUndo {
                    window_id: sug.window_id,
                    original_word: sug.original_word.clone(),
                    replacement_word: chosen.clone(),
                    trailing_delimiter: sug.trailing_delimiter,
                    applied_at_ms: now_ms,
                };
                self.pending_undo = Some(undo.clone());
                self.manual_undo = Some(ManualUndo {
                    undo,
                    seq_id: sug.seq_id,
                    mouse_presses: 0,
                });
                self.previous_word = Some(chosen.clone());
                Some(PipelineEventOutcome::SuggestionAccepted {
                    original: sug.original_word,
                    replacement: chosen,
                    delimiter: sug.trailing_delimiter,
                })
            }
            Err(e) => Some(PipelineEventOutcome::ReplacementAborted(e.to_string())),
        }
    }

    /// Processes a single queued event deterministically.
    pub fn process_event(&mut self, ev: SequencedKeyEvent, now_ms: u64) -> PipelineEventOutcome {
        // Detect dropped events from bounded queue overflow -> safely reset word state
        if self.last_processed_seq > 0 && ev.seq_id > self.last_processed_seq + 1 {
            self.reset_transient_state();
        }
        self.last_processed_seq = ev.seq_id;
        self.hold_useful = false;
        // Any input ends a shown suggestion; typing ends manual undo, a mouse press is counted.
        self.pending_suggestion = None;
        if matches!(ev.kind, KeyEventKind::FocusOrMouseReset) {
            if let Some(mu) = self.manual_undo.as_mut() {
                mu.mouse_presses += 1;
            }
        } else {
            self.manual_undo = None;
        }

        if !self.enabled.load(Ordering::Acquire) {
            self.reset_transient_state();
            return PipelineEventOutcome::SkippedDisabledOrCompat("Autocorrect disabled".into());
        }

        // Check active window & focus continuity
        let win = match self.focus.active_window() {
            Ok(w) => w,
            Err(e) => {
                self.reset_transient_state();
                return PipelineEventOutcome::SkippedDisabledOrCompat(e.to_string());
            }
        };

        if self.last_window_id != Some(win.window_id) {
            self.reset_transient_state();
            self.last_window_id = Some(win.window_id);
        }

        let cfg = self.config.read().clone();
        let compat_decision = self.compat.evaluate(&win, &cfg.compatibility);
        if !compat_decision.allows_autocorrect() {
            self.reset_transient_state();
            return PipelineEventOutcome::SkippedDisabledOrCompat(compat_decision.reason);
        }
        self.hold_useful = cfg.replacement.hold_keys_during_fix;

        match ev.kind {
            KeyEventKind::FocusOrMouseReset | KeyEventKind::NavigationOrReset => {
                self.reset_transient_state();
                PipelineEventOutcome::ResetBuffer
            }
            KeyEventKind::Untrackable => {
                self.word_buf.clear();
                self.word_tainted = true;
                self.pending_undo = None;
                self.suppressed_word_once = None;
                PipelineEventOutcome::ResetBuffer
            }
            KeyEventKind::Backspace => {
                // Immediate Backspace Undo right after an auto-correction (bounded by MAX_UNDO_WINDOW_MS)
                if self.word_buf.is_empty() {
                    if let Some(undo) = self.pending_undo.take() {
                        let age_ms = now_ms.saturating_sub(undo.applied_at_ms);
                        if undo.window_id == win.window_id && age_ms <= MAX_UNDO_WINDOW_MS {
                            return match self.coordinator.apply_undo(
                                undo.window_id,
                                &undo.replacement_word,
                                &undo.original_word,
                                undo.trailing_delimiter,
                                1, // The Backspace keypress already deleted 1 char
                            ) {
                                Ok(_) => {
                                    self.suppressed_word_once = Some(undo.original_word.clone());
                                    PipelineEventOutcome::Undone {
                                        restored_original: undo.original_word,
                                        delimiter: undo.trailing_delimiter,
                                    }
                                }
                                Err(e) => PipelineEventOutcome::ReplacementAborted(e.to_string()),
                            };
                        }
                    }
                }
                self.pending_undo = None;
                self.word_buf.pop();
                PipelineEventOutcome::Buffered
            }
            KeyEventKind::Char(ch) => {
                self.pending_undo = None;
                if self.word_tainted || self.word_buf_overflowed {
                    return PipelineEventOutcome::Buffered;
                }
                if self.word_buf.chars().count() < MAX_WORD_BUFFER_CHARS {
                    self.word_buf.push(ch);
                } else {
                    // Mark token as overflowed so trailing chars of >64-char URLs/tokens are NEVER autocorrected!
                    self.word_buf.clear();
                    self.word_buf_overflowed = true;
                }
                PipelineEventOutcome::Buffered
            }
            KeyEventKind::Delimiter(delim) | KeyEventKind::HeldDelimiter(delim) => {
                // Enter and Tab may send a chat line or move focus to another field. A fix is
                // only safe while the key is still held back (it then reaches the app after the
                // fix); once it has passed, the word is left alone.
                let held = matches!(ev.kind, KeyEventKind::HeldDelimiter(_));
                let moves_on = matches!(delim, '\n' | '\r' | '\t');
                // The delimiter that is on screen after the word when a fix is sent.
                let on_screen_delim = if held { None } else { Some(delim) };
                self.pending_undo = None;
                if self.word_buf_overflowed || self.word_tainted {
                    self.word_tainted = false;
                    self.word_buf_overflowed = false;
                    self.word_buf.clear();
                    if matches!(delim, '\n' | '\r' | '.' | '!' | '?') {
                        self.at_sentence_start = true;
                    }
                    return PipelineEventOutcome::ResetBuffer;
                }
                if self.word_buf.is_empty() {
                    if matches!(delim, '\n' | '\r' | '.' | '!' | '?') {
                        self.at_sentence_start = true;
                    }
                    return PipelineEventOutcome::ResetBuffer;
                }

                let word = std::mem::take(&mut self.word_buf);

                // Loop-prevention guard after an immediate Backspace undo
                if self.suppressed_word_once.as_deref() == Some(word.as_str()) {
                    self.suppressed_word_once = None;
                    self.previous_word = Some(word.clone());
                    self.at_sentence_start = matches!(delim, '.' | '!' | '?' | '\n' | '\r');
                    return PipelineEventOutcome::NoChange(CorrectionDecision::no_change(
                        word,
                        ac_core::IgnoreReason::UserException,
                        "Suppressed re-correction immediately after user Backspace undo.",
                    ));
                }
                self.suppressed_word_once = None;

                let ctx = WordContext {
                    at_sentence_start: self.at_sentence_start,
                    previous_word: self.previous_word.clone(),
                    app_exe: Some(win.process_name.clone()),
                    delimiter: Some(delim),
                };

                let decision = {
                    let eng = self.engine.read();
                    eng.evaluate_word(&word, &ctx)
                };

                self.at_sentence_start = matches!(delim, '.' | '!' | '?' | '\n' | '\r');

                match decision.kind {
                    DecisionKind::NoChange => {
                        self.previous_word = Some(word);
                        PipelineEventOutcome::NoChange(decision)
                    }
                    DecisionKind::Suggest => {
                        let candidates: Vec<String> = decision
                            .candidates
                            .iter()
                            .map(|c| c.replacement.clone())
                            .filter(|c| !c.is_empty() && *c != word)
                            .take(MAX_SUGGESTIONS)
                            .collect();
                        if !candidates.is_empty() && !moves_on {
                            self.pending_suggestion = Some(PendingSuggestion {
                                window_id: win.window_id,
                                original_word: word.clone(),
                                candidates,
                                trailing_delimiter: Some(delim),
                                seq_id: ev.seq_id,
                                created_at_ms: now_ms,
                            });
                        }
                        self.previous_word = Some(word);
                        PipelineEventOutcome::Suggested(decision)
                    }
                    DecisionKind::AutoCorrect => {
                        let Some(replacement) = decision.replacement.clone() else {
                            self.previous_word = Some(word);
                            return PipelineEventOutcome::NoChange(decision);
                        };
                        if moves_on && !held {
                            self.previous_word = Some(word.clone());
                            return PipelineEventOutcome::NoChange(CorrectionDecision::no_change(
                                word,
                                ac_core::IgnoreReason::LowConfidence,
                                "Enter/Tab already reached the program (it may have sent the line or moved to another field); not fixing.",
                            ));
                        }
                        if compat_decision.mode == ac_storage::AppCompatMode::Conservative
                            && !careful_mode_allows(&decision, &word)
                        {
                            self.previous_word = Some(word.clone());
                            return PipelineEventOutcome::NoChange(CorrectionDecision::no_change(
                                word,
                                ac_core::IgnoreReason::LowConfidence,
                                "Careful mode in this program: only explicit rules and the most certain dictionary fixes are applied.",
                            ));
                        }
                        let age_ms = now_ms.saturating_sub(ev.timestamp_ms);
                        let req = ReplacementRequest {
                            expected_seq_id: ev.seq_id,
                            expected_window_id: win.window_id,
                            original_word: word.clone(),
                            replacement_word: replacement.clone(),
                            trailing_delimiter: on_screen_delim,
                            decision_age_ms: age_ms,
                        };
                        match self.coordinator.apply(&req, &cfg.replacement) {
                            Ok(_) => {
                                self.previous_word = Some(replacement.clone());
                                let undo = PendingUndo {
                                    window_id: win.window_id,
                                    original_word: word.clone(),
                                    replacement_word: replacement.clone(),
                                    trailing_delimiter: Some(delim),
                                    applied_at_ms: now_ms,
                                };
                                // After Enter/Tab the word may be in a sent line or another
                                // field: neither Backspace nor the shortcut may undo it.
                                if !moves_on {
                                    self.manual_undo = Some(ManualUndo {
                                        undo: undo.clone(),
                                        seq_id: ev.seq_id,
                                        mouse_presses: 0,
                                    });
                                    self.pending_undo = Some(undo);
                                }
                                PipelineEventOutcome::AutoCorrected {
                                    original: word,
                                    replacement,
                                    delimiter: Some(delim),
                                }
                            }
                            Err(e) => {
                                self.previous_word = Some(word);
                                PipelineEventOutcome::ReplacementAborted(e.to_string())
                            }
                        }
                    }
                }
            }
        }
    }

    /// Drains all currently queued events (useful in tests and graceful shutdown).
    pub fn drain_pending(&mut self, now_ms: u64) -> Vec<PipelineEventOutcome> {
        let mut outcomes = Vec::new();
        while let Ok(ev) = self.rx.try_recv() {
            outcomes.push(self.process_event(ev, now_ms));
        }
        outcomes
    }

    pub fn current_seq_id(&self) -> u64 {
        self.seq_counter.load(Ordering::Acquire)
    }

    fn reset_transient_state(&mut self) {
        self.word_buf.clear();
        self.word_buf_overflowed = false;
        self.word_tainted = false;
        self.pending_undo = None;
        self.suppressed_word_once = None;
    }
}

/// Careful ("conservative") program mode, the default in code editors: explicit rules
/// (built-in, user, per-program, language rules) always apply; a dictionary (fuzzy) fix only
/// when it is long enough to be unambiguous and scored at least as high as the Conservative
/// aggressiveness preset demands (0.92, words of 5+ letters).
pub fn careful_mode_allows(decision: &CorrectionDecision, word: &str) -> bool {
    use ac_core::MatchSource as S;
    match decision.source {
        Some(S::UserRule | S::BuiltInRule | S::AppSpecificRule | S::LanguageImprovement) => true,
        Some(S::PrefixSuffixRule | S::FuzzyDictionary) | None => {
            decision.confidence_score >= CAREFUL_MIN_SCORE
                && word.chars().count() >= CAREFUL_MIN_WORD_CHARS
        }
    }
}

/// Fuzzy-fix floor in careful mode (same as the Conservative aggressiveness preset).
pub const CAREFUL_MIN_SCORE: f32 = 0.92;
/// Shortest word that careful mode lets the dictionary fix (Conservative preset).
pub const CAREFUL_MIN_WORD_CHARS: usize = 5;

#[cfg(test)]
mod careful_mode_tests {
    use super::*;
    use ac_core::{ConfidenceTier, MatchSource};

    fn fix(source: MatchSource, score: f32, word: &str) -> CorrectionDecision {
        let mut d = CorrectionDecision::no_change(word, ac_core::IgnoreReason::LowConfidence, "");
        d.kind = DecisionKind::AutoCorrect;
        d.replacement = Some("x".into());
        d.confidence = ConfidenceTier::High;
        d.confidence_score = score;
        d.source = Some(source);
        d
    }

    #[test]
    fn careful_mode_keeps_rules_and_only_the_surest_dictionary_fixes() {
        assert!(careful_mode_allows(
            &fix(MatchSource::BuiltInRule, 0.5, "teh"),
            "teh"
        ));
        assert!(careful_mode_allows(
            &fix(MatchSource::UserRule, 0.5, "ot"),
            "ot"
        ));
        assert!(careful_mode_allows(
            &fix(MatchSource::FuzzyDictionary, 0.95, "freind"),
            "freind"
        ));
        assert!(!careful_mode_allows(
            &fix(MatchSource::FuzzyDictionary, 0.90, "freind"),
            "freind"
        ));
        assert!(!careful_mode_allows(
            &fix(MatchSource::FuzzyDictionary, 0.99, "fnuc"),
            "fnuc"
        ));
    }
}
