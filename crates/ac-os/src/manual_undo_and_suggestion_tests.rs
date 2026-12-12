//! Undo from the shortcut / tray menu, and picking a suggestion from the popup.

use std::sync::Arc;

use ac_core::CorrectionEngine;
use ac_storage::config::AppConfig;
use parking_lot::RwLock;

use crate::compat::CompatManager;
use crate::mock::{MockClipboard, MockWindowFocus, SimulatedTextField};
use crate::pipeline::{InputPipeline, InputQueueProducer, ManualUndoSource, PipelineEventOutcome};
use crate::traits::{ActiveWindowInfo, KeyEventKind};

type Pipe = InputPipeline<MockWindowFocus, SimulatedTextField, MockClipboard>;

fn harness(
    suggestions: bool,
) -> (
    InputQueueProducer,
    Pipe,
    Arc<MockWindowFocus>,
    Arc<SimulatedTextField>,
) {
    let mut engine = CorrectionEngine::default();
    if suggestions {
        engine.policy.suggestions_enabled = true;
        // Nothing is confident enough to auto-correct: every fuzzy match becomes a suggestion.
        engine.policy.high_confidence_threshold = 0.999;
        engine.policy.moderate_confidence_threshold = 0.3;
    }
    let focus = Arc::new(MockWindowFocus::default());
    let field = Arc::new(SimulatedTextField::new());
    let (prod, pipe) = InputPipeline::create(
        64,
        Arc::new(RwLock::new(engine)),
        Arc::new(RwLock::new(AppConfig::default())),
        Arc::new(CompatManager::new()),
        Arc::clone(&focus),
        Arc::clone(&field),
        Arc::new(MockClipboard::default()),
    );
    (prod, pipe, focus, field)
}

fn type_word(prod: &InputQueueProducer, field: &SimulatedTextField, word: &str, t: u64) {
    for ch in word.chars() {
        field.type_char(ch);
        prod.push_from_hook(KeyEventKind::Char(ch), t);
    }
    field.type_char(' ');
    prod.push_from_hook(KeyEventKind::Delimiter(' '), t);
}

fn mouse_press(prod: &InputQueueProducer, t: u64) {
    prod.push_from_hook(KeyEventKind::FocusOrMouseReset, t);
}

fn undone(o: &Option<PipelineEventOutcome>) -> bool {
    matches!(o, Some(PipelineEventOutcome::Undone { restored_original, .. }) if restored_original == "teh")
}

#[test]
fn undo_shortcut_restores_the_last_correction() {
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    assert_eq!(field.contents(), "the ");
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 1_000);
    assert!(undone(&out), "{out:?}");
    assert_eq!(field.contents(), "teh ");
    // Only once.
    assert!(pipe
        .trigger_manual_undo(ManualUndoSource::Shortcut, 1_100)
        .is_none());
    // And the restored word is not corrected again when the user carries on.
    type_word(&prod, &field, "ok", 1_200);
    pipe.drain_pending(1_300);
    assert_eq!(field.contents(), "teh ok ");
}

#[test]
fn undo_shortcut_is_refused_after_typing_or_clicking() {
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    field.type_char('x');
    prod.push_from_hook(KeyEventKind::Char('x'), 30);
    pipe.drain_pending(40);
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 50);
    assert!(matches!(
        out,
        None | Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), "the x");

    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    mouse_press(&prod, 30);
    pipe.drain_pending(40);
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 50);
    assert!(matches!(
        out,
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), "the ");
}

#[test]
fn undo_is_refused_when_an_event_is_still_queued() {
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    // Typed but not yet processed by the worker.
    field.type_char('x');
    prod.push_from_hook(KeyEventKind::Char('x'), 30);
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 40);
    assert!(matches!(
        out,
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), "the x");
}

#[test]
fn tray_undo_tolerates_the_two_menu_clicks_but_not_more() {
    let (prod, mut pipe, focus, field) = harness(false);
    let user_app = ActiveWindowInfo::default();
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    // Right-click the tray icon, click "Undo": the taskbar is briefly in front.
    focus.set_window(ActiveWindowInfo {
        window_id: 999,
        process_name: "explorer.exe".into(),
        ..ActiveWindowInfo::default()
    });
    mouse_press(&prod, 30);
    mouse_press(&prod, 40);
    pipe.drain_pending(50);
    // The host gives focus back to the user's window before sending the command.
    focus.set_window(user_app.clone());
    let out = pipe.trigger_manual_undo(ManualUndoSource::TrayMenu, 60);
    assert!(undone(&out), "{out:?}");
    assert_eq!(field.contents(), "teh ");

    // Three presses: the caret may have been moved by a click in the document.
    let (prod, mut pipe, _focus, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    for t in [30, 40, 50] {
        mouse_press(&prod, t);
    }
    pipe.drain_pending(60);
    let out = pipe.trigger_manual_undo(ManualUndoSource::TrayMenu, 70);
    assert!(matches!(
        out,
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), "the ");
}

#[test]
fn manual_undo_expires_and_needs_the_same_window() {
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 20 + 61_000);
    assert!(matches!(
        out,
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), "the ");

    let (prod, mut pipe, focus, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    focus.set_window(ActiveWindowInfo {
        window_id: 4242,
        ..ActiveWindowInfo::default()
    });
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 30);
    assert!(matches!(
        out,
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), "the ");
}

/// Types candidate typos until one produces a suggestion (the built-in test vocabulary is small).
fn first_suggestion(
    prod: &InputQueueProducer,
    pipe: &mut Pipe,
    field: &SimulatedTextField,
) -> String {
    for w in [
        "helo", "wrold", "thnk", "plase", "becuase", "agian", "freind", "wierd",
    ] {
        type_word(prod, field, w, 10);
        let outs = pipe.drain_pending(20);
        if outs
            .iter()
            .any(|o| matches!(o, PipelineEventOutcome::Suggested(_)))
            && pipe.pending_suggestion().is_some()
        {
            return w.to_string();
        }
    }
    panic!("no test word produced a suggestion: {}", field.contents());
}

#[test]
fn picking_a_suggestion_replaces_the_word_and_backspace_undoes_it() {
    let (prod, mut pipe, _f, field) = harness(true);
    let typed = first_suggestion(&prod, &mut pipe, &field);
    let before = field.contents();
    let sug = pipe.pending_suggestion().expect("shown").clone();
    assert!(!sug.candidates.is_empty() && sug.candidates.len() <= crate::MAX_SUGGESTIONS);
    assert_eq!(sug.original_word, typed);
    let pick = sug.candidates[0].clone();
    let out = pipe.accept_suggestion(0, 30);
    assert!(
        matches!(&out, Some(PipelineEventOutcome::SuggestionAccepted { original, replacement, .. }) if *original == typed && *replacement == pick),
        "{out:?}"
    );
    let expected = format!("{}{} ", &before[..before.len() - typed.len() - 1], pick);
    assert_eq!(field.contents(), expected);
    // Immediate Backspace restores what was typed.
    field.press_backspace();
    prod.push_from_hook(KeyEventKind::Backspace, 40);
    pipe.drain_pending(50);
    assert_eq!(field.contents(), before);
}

#[test]
fn a_suggestion_cannot_be_picked_after_typing_expiry_or_twice() {
    let (prod, mut pipe, _f, field) = harness(true);
    first_suggestion(&prod, &mut pipe, &field);
    field.type_char('x');
    prod.push_from_hook(KeyEventKind::Char('x'), 30);
    // Unprocessed keystroke: refused.
    let snapshot = field.contents();
    assert!(matches!(
        pipe.accept_suggestion(0, 35),
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    pipe.drain_pending(40);
    assert!(
        pipe.pending_suggestion().is_none(),
        "typing hides the suggestion"
    );
    assert!(pipe.accept_suggestion(0, 45).is_none());
    assert_eq!(field.contents(), snapshot);

    let (prod, mut pipe, _f, field) = harness(true);
    first_suggestion(&prod, &mut pipe, &field);
    let snapshot = field.contents();
    assert!(matches!(
        pipe.accept_suggestion(0, 20 + crate::SUGGESTION_LIFETIME_MS + 1),
        Some(PipelineEventOutcome::ReplacementAborted(_))
    ));
    assert_eq!(field.contents(), snapshot);

    let (prod, mut pipe, _f, field) = harness(true);
    first_suggestion(&prod, &mut pipe, &field);
    assert!(
        pipe.accept_suggestion(7, 30).is_none(),
        "out-of-range pick does nothing"
    );
    let (prod, mut pipe, _f, field) = harness(true);
    first_suggestion(&prod, &mut pipe, &field);
    assert!(pipe.accept_suggestion(0, 30).is_some());
    assert!(pipe.accept_suggestion(0, 31).is_none(), "only once");
}

#[test]
fn no_suggestion_is_offered_when_suggestions_are_off() {
    let (prod, mut pipe, _f, field) = harness(false);
    for w in ["helo", "wrold", "thnk", "plase"] {
        type_word(&prod, &field, w, 10);
        pipe.drain_pending(20);
        assert!(pipe.pending_suggestion().is_none());
    }
}

#[test]
fn undo_shortcut_waits_until_its_modifier_keys_are_released() {
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    assert_eq!(field.contents(), "the ");
    // Ctrl+Alt+Shift still down for a few checks: undo must wait, not send Ctrl+Backspace.
    field.hold_modifiers_for(5);
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 1_000);
    assert!(undone(&out), "{out:?}");
    assert_eq!(field.contents(), "teh ");
}

#[test]
fn undo_shortcut_gives_up_if_modifiers_stay_held() {
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    field.hold_modifiers_for(usize::MAX);
    let out = pipe.trigger_manual_undo(ManualUndoSource::Shortcut, 1_000);
    assert!(
        matches!(out, Some(PipelineEventOutcome::ReplacementAborted(_))),
        "{out:?}"
    );
    assert_eq!(field.contents(), "the ", "text untouched");
}

/// Enter/Tab held back by the hook: the fix edits only the word (the key is not on screen yet)
/// and nothing can undo it afterwards, because the key may have sent the line or moved focus.
#[test]
fn held_enter_or_tab_fixes_only_the_word_and_leaves_no_undo() {
    for key in ['\n', '\t'] {
        let (prod, mut pipe, _f, field) = harness(false);
        for ch in "teh".chars() {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        // Held: the app has not received the key yet.
        prod.push_from_hook(KeyEventKind::HeldDelimiter(key), 10);
        let out = pipe.drain_pending(20);
        assert!(
            out.iter().any(|o| matches!(o, PipelineEventOutcome::AutoCorrected { replacement, .. } if replacement == "the")),
            "{out:?}"
        );
        assert_eq!(field.contents(), "the", "only the word is retyped");
        // The hook now replays the key; it reaches the pipeline as an ordinary delimiter.
        field.type_char(key);
        prod.push_from_hook(KeyEventKind::Delimiter(key), 30);
        pipe.drain_pending(40);
        assert_eq!(field.contents(), format!("the{key}"));
        assert!(pipe
            .trigger_manual_undo(ManualUndoSource::Shortcut, 100)
            .is_none());
        field.press_backspace();
        prod.push_from_hook(KeyEventKind::Backspace, 120);
        let out = pipe.drain_pending(130);
        assert!(
            !out.iter()
                .any(|o| matches!(o, PipelineEventOutcome::Undone { .. })),
            "{out:?}"
        );
    }
}

/// Enter/Tab that already reached the app (holding off, or Shift held): no fix, because the
/// Backspaces would hit a new line or another field.
#[test]
fn enter_or_tab_that_already_passed_never_triggers_a_fix() {
    for key in ['\n', '\t'] {
        let (prod, mut pipe, _f, field) = harness(false);
        for ch in "teh".chars() {
            field.type_char(ch);
            prod.push_from_hook(KeyEventKind::Char(ch), 10);
        }
        field.type_char(key);
        prod.push_from_hook(KeyEventKind::Delimiter(key), 10);
        let out = pipe.drain_pending(20);
        assert!(
            !out.iter()
                .any(|o| matches!(o, PipelineEventOutcome::AutoCorrected { .. })),
            "{out:?}"
        );
        assert_eq!(field.contents(), format!("teh{key}"));
    }
    // Space still fixes as before.
    let (prod, mut pipe, _f, field) = harness(false);
    type_word(&prod, &field, "teh", 10);
    pipe.drain_pending(20);
    assert_eq!(field.contents(), "the ");
}
