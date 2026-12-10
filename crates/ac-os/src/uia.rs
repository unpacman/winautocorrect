//! UI Automation probe for password fields that have no `ES_PASSWORD` style
//! (Chromium/Electron/Firefox/UWP/WPF render their own controls).
//!
//! STATUS: compiled for the Windows target only; behaviour not yet verified on Windows.
//! The probe runs on the pipeline worker thread (COM is initialised in the multithreaded
//! apartment once per thread) and never on the keyboard-hook thread.

#![cfg(windows)]

use std::cell::RefCell;

use windows::core::Interface;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomation6};

/// Upper bound for a single cross-process UIA call, so a hung target cannot stall typing.
const UIA_TIMEOUT_MS: u32 = 400;

thread_local! {
    static AUTOMATION: RefCell<Option<Option<IUIAutomation>>> = const { RefCell::new(None) };
}

fn create_automation() -> Option<IUIAutomation> {
    // SAFETY: standard COM initialisation for the calling thread. `S_FALSE` (already
    // initialised) and `RPC_E_CHANGED_MODE` (thread already in another apartment) are both
    // fine for our use, so the result is intentionally ignored.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // SAFETY: `CUIAutomation` is the documented coclass for `IUIAutomation`.
    let automation: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
    if let Ok(v6) = automation.cast::<IUIAutomation6>() {
        // SAFETY: plain COM method calls on a live interface; failures are non-fatal.
        unsafe {
            let _ = v6.SetConnectionTimeout(UIA_TIMEOUT_MS);
            let _ = v6.SetTransactionTimeout(UIA_TIMEOUT_MS);
        }
    }
    Some(automation)
}

/// `Some(true/false)` when UIA reports whether the focused element is a password field,
/// `None` if UIA is unavailable or the query failed/timed out.
pub fn focused_element_is_password() -> Option<bool> {
    AUTOMATION.with(|cell| {
        let mut slot = cell.borrow_mut();
        let automation = slot.get_or_insert_with(create_automation).as_ref()?;
        // SAFETY: COM calls on a live interface owned by this thread's thread-local.
        let element = unsafe { automation.GetFocusedElement() }.ok()?;
        // SAFETY: as above.
        let is_password = unsafe { element.CurrentIsPassword() }.ok()?;
        Some(is_password.as_bool())
    })
}
