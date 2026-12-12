//! Native Windows 10/11 Win32 implementations behind `#[cfg(windows)]`.
//!
//! Every `unsafe` block in this module is narrowly scoped and carries an
//! explicit `// SAFETY:` comment documenting the Win32 FFI invariants.
//! Zero external runtimes required; links statically against standard Windows DLLs.
//!
//! STATUS: compiled and clippy-checked for `x86_64-pc-windows-gnu` only. Runtime behaviour
//! has NOT been verified on a real Windows 10/11 desktop; see `docs/WINDOWS_TEST_CHECKLIST.md`.

#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{
    CloseHandle, GlobalFree, HWND, LPARAM, LRESULT, MAX_PATH, RECT, WPARAM,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, CountClipboardFormats, EmptyClipboard, GetClipboardData,
    GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardLayout, GetLastInputInfo, SendInput, ToUnicodeEx,
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, LASTINPUTINFO, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_LWIN, VK_MENU, VK_PACKET,
    VK_RETURN, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_V,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, KillTimer, PostMessageW, SetTimer,
    SetWindowsHookExW, UnhookWindowsHookEx, GUITHREADINFO, GWL_STYLE, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, SM_CXSCREEN,
    SM_CYSCREEN, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_XBUTTONDOWN,
};

use crate::input_hold::{AfterReplay, HeldKey, HoldVerdict, InputHold};
use crate::keymap::{classify_key, KeyFacts, Translation};
use crate::pipeline::InputQueueProducer;
use crate::traits::{
    ActiveWindowInfo, ClipboardGuard, ClipboardSnapshot, KeyEventKind, OsError, OsResult,
    StartupRegistrar, StartupStatus, TextInjector, WindowFocusProvider, REPLAY_EVENT_TAG,
    REPLAY_FOREIGN_EVENT_TAG, SYNTHETIC_EVENT_TAG,
};

const CF_UNICODETEXT: u32 = 13;
const ES_PASSWORD_STYLE: i32 = 0x0020;
const RUN_KEY_PATH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "WinAutoCorrect";
/// `ToUnicodeEx` flag bit 2: do not change the keyboard (dead-key) state. Windows 10 1607+.
const TOUNICODE_NO_STATE_CHANGE: u32 = 0x4;
/// How long cheap `active_window()` results (process name, elevation, UIA) may be reused.
const FOCUS_CACHE_TTL: Duration = Duration::from_millis(400);

static HOOK_PRODUCER: OnceLock<InputQueueProducer> = OnceLock::new();
static KEYBOARD_HOOK: AtomicIsize = AtomicIsize::new(0);
static MOUSE_HOOK: AtomicIsize = AtomicIsize::new(0);
/// Tick (ms) of the most recent hook callback; used by the watchdog in `windows_runtime`.
static LAST_HOOK_TICK: AtomicU64 = AtomicU64::new(0);

/// Monotonic millisecond clock shared by the hook (event stamps) and the pipeline worker.
pub fn tick_ms() -> u64 {
    // SAFETY: `GetTickCount64` has no preconditions.
    unsafe { GetTickCount64() }
}

/// Milliseconds since the last hook callback ran (large if the hook never fired).
pub fn ms_since_last_hook_event() -> u64 {
    let last = LAST_HOOK_TICK.load(Ordering::Relaxed);
    if last == 0 {
        return u64::MAX;
    }
    tick_ms().saturating_sub(last)
}

/// Milliseconds since the user's last physical keyboard/mouse input (system-wide).
pub fn ms_since_last_user_input() -> Option<u64> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid, correctly sized `LASTINPUTINFO` on the stack.
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return None;
    }
    // `dwTime` is a 32-bit tick count; compare against the low 32 bits of the 64-bit clock.
    let now32 = tick_ms() as u32;
    Some(u64::from(now32.wrapping_sub(info.dwTime)))
}

/// Encodes a Rust `&str` as a NUL-terminated UTF-16 `Vec<u16>` for Win32 `*W` APIs.
pub(crate) fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

/// Installs the low-level keyboard and mouse hooks. Must be called on a thread that then
/// runs a standard Win32 message loop (see `windows_runtime`). The producer is stored once
/// per process; later calls reuse the first producer.
pub fn install_hooks(producer: InputQueueProducer) -> OsResult<()> {
    let _ = HOOK_PRODUCER.set(producer);
    install_hooks_inner()
}

fn install_hooks_inner() -> OsResult<()> {
    uninstall_hooks();
    // SAFETY: `ll_keyboard_proc` has the exact `HOOKPROC` ABI, never blocks, never unwinds
    // (panics are caught) and always chains to `CallNextHookEx`. A null `hmod` with thread id 0
    // is the documented form for global `WH_KEYBOARD_LL` hooks.
    let kb: HHOOK =
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), ptr::null_mut(), 0) };
    if kb.is_null() {
        return Err(OsError::HookInit(
            "SetWindowsHookExW(WH_KEYBOARD_LL) returned null".into(),
        ));
    }
    KEYBOARD_HOOK.store(kb as isize, Ordering::Release);
    // SAFETY: same contract as above for `WH_MOUSE_LL` / `ll_mouse_proc`.
    let ms: HHOOK =
        unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), ptr::null_mut(), 0) };
    if ms.is_null() {
        uninstall_hooks();
        return Err(OsError::HookInit(
            "SetWindowsHookExW(WH_MOUSE_LL) returned null".into(),
        ));
    }
    MOUSE_HOOK.store(ms as isize, Ordering::Release);
    LAST_HOOK_TICK.store(tick_ms(), Ordering::Relaxed);
    Ok(())
}

/// Removes and re-installs both hooks (used by the watchdog if Windows silently dropped them).
pub fn reinstall_hooks() -> OsResult<()> {
    install_hooks_inner()
}

/// Cleanly uninstalls both low-level hooks. Safe to call repeatedly.
pub fn uninstall_hooks() {
    for slot in [&KEYBOARD_HOOK, &MOUSE_HOOK] {
        let raw = slot.swap(0, Ordering::AcqRel);
        if raw != 0 {
            // SAFETY: `raw` came from `SetWindowsHookExW` and was swapped out atomically, so it
            // is unhooked at most once.
            unsafe {
                let _ = UnhookWindowsHookEx(raw as HHOOK);
            }
        }
    }
}

fn key_is_down(vk: u16) -> bool {
    // SAFETY: `GetAsyncKeyState` is read-only with no pointer preconditions.
    unsafe { (GetAsyncKeyState(i32::from(vk)) as u16 & 0x8000) != 0 }
}

/// Translates a key press to text with the foreground window's keyboard layout without
/// disturbing dead-key state.
fn translate_key(vk: u32, scan: u32, ctrl_alt_altgr: bool) -> Translation {
    let mut state = [0u8; 256];
    if key_is_down(VK_SHIFT) {
        state[usize::from(VK_SHIFT)] = 0x80;
    }
    // SAFETY: `GetKeyState` is read-only with no pointer preconditions.
    if unsafe { GetKeyState(i32::from(VK_CAPITAL)) } & 1 != 0 {
        state[usize::from(VK_CAPITAL)] = 0x01;
    }
    if ctrl_alt_altgr {
        state[usize::from(VK_CONTROL)] = 0x80;
        state[usize::from(VK_MENU)] = 0x80;
    }
    // The layout of the thread that owns the focused control, not just the foreground window:
    // in UWP apps the frame window and the text field belong to different threads, and each
    // window can have its own input language (AutoHotkey v1.1.27 made the same change).
    // SAFETY: FFI calls with no pointer preconditions beyond the valid out-pointers; the
    // `GUITHREADINFO` is zero-initialised with its exact `cbSize` and only read.
    let hkl = unsafe {
        let fg_tid = GetWindowThreadProcessId(GetForegroundWindow(), ptr::null_mut());
        let mut gui_info: GUITHREADINFO = std::mem::zeroed();
        gui_info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let tid = if fg_tid != 0
            && GetGUIThreadInfo(fg_tid, &mut gui_info) != 0
            && !gui_info.hwndFocus.is_null()
        {
            match GetWindowThreadProcessId(gui_info.hwndFocus, ptr::null_mut()) {
                0 => fg_tid,
                focus_tid => focus_tid,
            }
        } else {
            fg_tid
        };
        GetKeyboardLayout(tid)
    };
    let mut buf = [0u16; 8];
    // SAFETY: `state` is a 256-byte key-state array and `buf` has `buf.len()` u16 slots, exactly
    // as `ToUnicodeEx` requires; the no-state-change flag prevents it from mutating global state.
    let n = unsafe {
        ToUnicodeEx(
            vk,
            scan,
            state.as_ptr(),
            buf.as_mut_ptr(),
            buf.len() as i32,
            TOUNICODE_NO_STATE_CHANGE,
            hkl,
        )
    };
    match n {
        1 => char::from_u32(u32::from(buf[0])).map_or(Translation::Multi, Translation::Char),
        0 => Translation::NoText,
        n if n < 0 => Translation::Dead,
        _ => Translation::Multi,
    }
}

fn classify_hook_key(kb: &KBDLLHOOKSTRUCT, foreign_injected: bool) -> Option<KeyEventKind> {
    let ctrl = key_is_down(VK_CONTROL);
    let alt = key_is_down(VK_MENU);
    let win = key_is_down(VK_LWIN) || key_is_down(VK_RWIN);
    let facts = KeyFacts {
        vk: kb.vkCode,
        ctrl,
        alt,
        win,
        foreign_injected,
    };
    classify_key(facts, || translate_key(kb.vkCode, kb.scanCode, ctrl && alt))
}

/// Global shortcuts currently registered by the platform host, packed as
/// `(modifiers << 16) | vk` (0 = free slot). Their key presses are commands for this app,
/// not typing, so the hook does not report them (otherwise the undo / suggestion freshness
/// checks would see "new input" and refuse).
static HOOK_SHORTCUTS: [AtomicU32; 8] = [const { AtomicU32::new(0) }; 8];

/// Replaces the shortcut set the hook ignores. Pairs are `(MOD_* bits, virtual key)`.
pub fn set_hook_shortcuts(list: &[(u32, u32)]) {
    for (i, slot) in HOOK_SHORTCUTS.iter().enumerate() {
        let v = list.get(i).map_or(0, |&(m, vk)| (m << 16) | (vk & 0xFFFF));
        slot.store(v, Ordering::Release);
    }
}

fn is_registered_shortcut(vk: u32) -> bool {
    if HOOK_SHORTCUTS
        .iter()
        .all(|s| s.load(Ordering::Relaxed) == 0)
    {
        return false;
    }
    let mut mods = 0u32;
    if key_is_down(VK_MENU) {
        mods |= ac_storage::shortcuts::MOD_ALT;
    }
    if key_is_down(VK_CONTROL) {
        mods |= ac_storage::shortcuts::MOD_CONTROL;
    }
    if key_is_down(VK_SHIFT) {
        mods |= ac_storage::shortcuts::MOD_SHIFT;
    }
    if key_is_down(VK_LWIN) || key_is_down(VK_RWIN) {
        mods |= ac_storage::shortcuts::MOD_WIN;
    }
    if mods == 0 {
        return false;
    }
    let packed = (mods << 16) | (vk & 0xFFFF);
    HOOK_SHORTCUTS
        .iter()
        .any(|s| s.load(Ordering::Acquire) == packed)
}

/// Message posted to the host window to send held keys: `wparam` = sequence number the worker
/// finished (0 with `lparam` = [`HOLD_CONTINUE`] to send the next batch).
pub const WM_HOLD_RELEASE: u32 = WM_APP + 6;
/// `lparam` of [`WM_HOLD_RELEASE`]: a replay batch is done, send the next one.
pub const HOLD_CONTINUE: isize = 1;
/// Host timer that enforces the hold deadline.
pub const HOLD_TIMER_ID: usize = 0xAC07;
const HOLD_TIMER_MS: u32 = 25;

thread_local! {
    /// Keys held while a word is being fixed. Only the hook thread touches it (the keyboard and
    /// mouse hook callbacks and the host window procedure all run there).
    static HOLD: RefCell<InputHold> = const { RefCell::new(InputHold::new()) };
}
/// Host window that receives [`WM_HOLD_RELEASE`] and owns the hold timer (0 = holding off).
static HOLD_HWND: AtomicIsize = AtomicIsize::new(0);
/// Sequence number the hook waits for (0 = none); read by the worker's notifier.
static HOLD_WAIT_SEQ: AtomicU64 = AtomicU64::new(0);
/// Highest sequence number the worker has fully processed.
static HOLD_DONE_SEQ: AtomicU64 = AtomicU64::new(0);
/// Whether the last processed event says holding is worth it (autocorrect active in an allowed
/// window, setting on). Off until the first event is processed.
static HOLD_USEFUL: AtomicBool = AtomicBool::new(false);

/// Connects holding to the host window (call on the hook thread; `0` switches holding off).
pub fn set_hold_window(hwnd: isize) {
    HOLD_HWND.store(hwnd, Ordering::Release);
}

/// Callback for [`crate::pipeline::InputPipeline::set_processed_notifier`]: runs on the worker
/// after each event and asks the hook thread to release held keys once the word is done.
pub fn hold_processed_notifier() -> crate::pipeline::ProcessedNotifier {
    Box::new(|seq, useful| {
        HOLD_USEFUL.store(useful, Ordering::Release);
        HOLD_DONE_SEQ.fetch_max(seq, Ordering::SeqCst);
        let wait = HOLD_WAIT_SEQ.load(Ordering::SeqCst);
        if wait != 0
            && seq >= wait
            && HOLD_WAIT_SEQ
                .compare_exchange(wait, 0, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
        {
            post_hold_release(seq as usize, 0);
        }
    })
}

fn post_hold_release(wparam: usize, lparam: isize) {
    let hwnd = HOLD_HWND.load(Ordering::Acquire);
    if hwnd != 0 {
        // SAFETY: posting to a window handle is safe even if it was destroyed meanwhile (the call
        // then fails harmlessly).
        unsafe {
            PostMessageW(hwnd as HWND, WM_HOLD_RELEASE, wparam, lparam);
        }
    }
}

/// Starts holding keys until the worker has finished event `seq` (hook thread only).
fn hold_begin_wait(seq: u64) {
    let hwnd = HOLD_HWND.load(Ordering::Acquire);
    if hwnd == 0 || !HOLD_USEFUL.load(Ordering::Acquire) {
        return;
    }
    HOLD_WAIT_SEQ.store(seq, Ordering::SeqCst);
    if HOLD_DONE_SEQ.load(Ordering::SeqCst) >= seq {
        // The worker already finished it (it is fast); nothing to wait for.
        let _ = HOLD_WAIT_SEQ.compare_exchange(seq, 0, Ordering::SeqCst, Ordering::SeqCst);
        return;
    }
    let started = HOLD.with(|h| {
        h.try_borrow_mut()
            .map(|mut h| h.wait_for(seq, tick_ms()))
            .unwrap_or(false)
    });
    if started {
        // SAFETY: `hwnd` is the host window owned by this (hook) thread.
        unsafe {
            SetTimer(hwnd as HWND, HOLD_TIMER_ID, HOLD_TIMER_MS, None);
        }
    }
}

/// Holds an Enter or Tab press back (hook thread only). Only when holding is on and useful in
/// this window, and Shift is up: Shift+Enter is often "new line" rather than "send", and a held
/// key replayed after Shift was let go would become a plain Enter.
fn hold_enter_tab(key: HeldKey) -> bool {
    if HOLD_HWND.load(Ordering::Acquire) == 0
        || !HOLD_USEFUL.load(Ordering::Acquire)
        || key_is_down(VK_SHIFT)
    {
        return false;
    }
    HOLD.with(|h| h.try_borrow_mut().is_ok_and(|mut h| h.hold_now(key)))
}

/// Starts the wait for a held Enter/Tab (see [`hold_enter_tab`]). Unlike [`hold_begin_wait`]
/// the key is already held, so whatever happens it must be released.
fn hold_begin_wait_for_held_key(seq: u64) {
    let hwnd = HOLD_HWND.load(Ordering::Acquire);
    HOLD_WAIT_SEQ.store(seq, Ordering::SeqCst);
    let started = hwnd != 0
        && HOLD_DONE_SEQ.load(Ordering::SeqCst) < seq
        && HOLD.with(|h| {
            h.try_borrow_mut()
                .map(|mut h| h.wait_for(seq, tick_ms()))
                .unwrap_or(false)
        });
    if started {
        // SAFETY: `hwnd` is the host window owned by this (hook) thread.
        unsafe {
            SetTimer(hwnd as HWND, HOLD_TIMER_ID, HOLD_TIMER_MS, None);
        }
        // The worker may have finished between the check above and the wait starting.
        if HOLD_DONE_SEQ.load(Ordering::SeqCst) >= seq {
            post_hold_release(seq as usize, 0);
        }
    } else {
        let _ = HOLD_WAIT_SEQ.compare_exchange(seq, 0, Ordering::SeqCst, Ordering::SeqCst);
        post_hold_release(0, HOLD_CONTINUE);
    }
}

/// Handles [`WM_HOLD_RELEASE`] on the host window.
pub fn hold_on_release_message(wparam: usize, lparam: isize) {
    let release = HOLD.with(|h| {
        h.try_borrow_mut().is_ok_and(|mut h| {
            if lparam == HOLD_CONTINUE {
                h.waiting_for().is_none()
            } else {
                h.on_processed(wparam as u64)
            }
        })
    });
    if release {
        hold_send_next_batch();
    }
}

/// Handles the hold timer: enforces the deadline and stops the timer once idle.
pub fn hold_on_timer(hwnd: isize) {
    let (expired, active) = HOLD.with(|h| {
        h.try_borrow_mut()
            .map(|mut h| (h.on_tick(tick_ms()), h.is_active()))
            .unwrap_or((false, true))
    });
    if expired {
        HOLD_WAIT_SEQ.store(0, Ordering::SeqCst);
        hold_send_next_batch();
    } else if !active {
        // SAFETY: `hwnd` is the host window owned by this thread.
        unsafe {
            KillTimer(hwnd as HWND, HOLD_TIMER_ID);
        }
    }
}

/// Sends every held key now, in order (shutting down or holding switched off).
pub fn hold_flush_all() {
    HOLD_WAIT_SEQ.store(0, Ordering::SeqCst);
    for _ in 0..crate::input_hold::HOLD_CAPACITY {
        let more = HOLD.with(|h| {
            h.try_borrow_mut().is_ok_and(|mut h| {
                h.cancel_wait();
                h.mark_sent(0, 0);
                h.held() > 0
            })
        });
        if !more {
            break;
        }
        hold_send_next_batch();
    }
    HOLD.with(|h| {
        if let Ok(mut h) = h.try_borrow_mut() {
            h.mark_sent(0, 0);
            h.set_enabled(false);
        }
    });
}

fn hold_send_next_batch() {
    let mut batch = Vec::new();
    HOLD.with(|h| {
        if let Ok(mut h) = h.try_borrow_mut() {
            h.take_batch(&mut batch);
            h.mark_sent(batch.len(), tick_ms());
        }
    });
    if batch.is_empty() {
        return;
    }
    let inputs: Vec<INPUT> = batch.iter().map(replay_input).collect();
    // SAFETY: `inputs` is a valid slice of INPUT structs of the declared size.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    } as usize;
    if sent < inputs.len() {
        // The rest never reaches the hook; do not wait for it.
        HOLD.with(|h| {
            if let Ok(mut h) = h.try_borrow_mut() {
                h.mark_sent(sent, tick_ms());
            }
        });
    }
}

fn replay_input(k: &HeldKey) -> INPUT {
    let mut flags = if k.key_up { KEYEVENTF_KEYUP } else { 0 };
    let (vk, scan) = if k.vk == VK_PACKET {
        flags |= KEYEVENTF_UNICODE;
        (0, k.scan)
    } else {
        if k.extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        (k.vk, k.scan)
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: if k.foreign_injected {
                    REPLAY_FOREIGN_EVENT_TAG
                } else {
                    REPLAY_EVENT_TAG
                },
            },
        },
    }
}

/// Keys that usually end a word; only decides where a replay batch stops.
fn delimiter_hint(vk: u16, scan: u16) -> bool {
    if vk == VK_PACKET {
        return char::from_u32(u32::from(scan))
            .is_some_and(|c| c.is_whitespace() || c.is_ascii_punctuation());
    }
    matches!(vk, VK_SPACE | VK_RETURN | VK_TAB | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
}

/// Strictly non-blocking `WH_KEYBOARD_LL` callback: no dictionary lookups, no disk I/O,
/// no allocation, no GUI calls, no logging. Panics are caught so they can never unwind
/// across the FFI boundary.
///
/// While a word is being fixed, keys are held and replayed afterwards (see
/// [`crate::input_hold`]); those are the only events it swallows.
unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && lparam != 0 {
        let msg = wparam as u32;
        let key_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let key_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        if key_down || key_up {
            let swallow = catch_unwind(AssertUnwindSafe(|| -> bool {
                // SAFETY: for `code == HC_ACTION` Windows passes a valid `KBDLLHOOKSTRUCT` in `lparam`.
                let kb = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
                let injected = kb.flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) != 0;
                // Our own SendInput keystrokes are dropped; everything else is processed.
                if injected && kb.dwExtraInfo == SYNTHETIC_EVENT_TAG {
                    return false;
                }
                let replayed = injected
                    && (kb.dwExtraInfo == REPLAY_EVENT_TAG
                        || kb.dwExtraInfo == REPLAY_FOREIGN_EVENT_TAG);
                #[cfg(feature = "ci-inject")]
                let ci_key = injected && kb.dwExtraInfo == crate::traits::CI_INJECT_TAG;
                #[cfg(not(feature = "ci-inject"))]
                let ci_key = false;
                let foreign = if replayed {
                    kb.dwExtraInfo == REPLAY_FOREIGN_EVENT_TAG
                } else {
                    injected && !ci_key
                };
                let held = HeldKey {
                    vk: kb.vkCode as u16,
                    scan: kb.scanCode as u16,
                    extended: kb.flags & LLKHF_EXTENDED != 0,
                    key_up,
                    foreign_injected: foreign,
                    delimiter_hint: key_down
                        && delimiter_hint(kb.vkCode as u16, kb.scanCode as u16),
                };
                if !replayed {
                    let verdict = HOLD.with(|h| {
                        h.try_borrow_mut()
                            .map_or(HoldVerdict::Pass, |mut h| h.on_live_key(held))
                    });
                    if verdict == HoldVerdict::Hold {
                        return true;
                    }
                }
                if key_down {
                    LAST_HOOK_TICK.store(tick_ms(), Ordering::Relaxed);
                    if !is_registered_shortcut(kb.vkCode) {
                        if let Some(producer) = HOOK_PRODUCER.get() {
                            if let Some(kind) = classify_hook_key(kb, foreign) {
                                // Enter and Tab are held back until the word before them is
                                // handled, so a fix never lands in a sent line or another field.
                                let kind = match kind {
                                    KeyEventKind::Delimiter(c @ ('\n' | '\t'))
                                        if !replayed && !foreign && hold_enter_tab(held) =>
                                    {
                                        KeyEventKind::HeldDelimiter(c)
                                    }
                                    k => k,
                                };
                                let held_delim = matches!(kind, KeyEventKind::HeldDelimiter(_));
                                let ends_word = matches!(
                                    kind,
                                    KeyEventKind::Delimiter(_) | KeyEventKind::HeldDelimiter(_)
                                );
                                let seq = producer.push_from_hook(kind, tick_ms());
                                if held_delim {
                                    match seq {
                                        Some(seq) => hold_begin_wait_for_held_key(seq),
                                        // Queue full: the word is dropped; let the key go now.
                                        None => post_hold_release(0, HOLD_CONTINUE),
                                    }
                                    return true;
                                }
                                if let (Some(seq), true) = (seq, ends_word) {
                                    hold_begin_wait(seq);
                                }
                            }
                        }
                    }
                }
                if replayed {
                    let next = HOLD.with(|h| {
                        h.try_borrow_mut()
                            .map_or(AfterReplay::Nothing, |mut h| h.on_replayed())
                    });
                    if next == AfterReplay::SendNext {
                        post_hold_release(0, HOLD_CONTINUE);
                    }
                }
                false
            }));
            if swallow.unwrap_or(false) {
                return 1;
            }
        }
    }
    // SAFETY: always chain to the next hook in the OS hook chain.
    unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}

/// `WH_MOUSE_LL` callback: any button press may move the caret, so the word in progress and
/// undo state must be forgotten (otherwise Backspace counts would hit the wrong text).
unsafe extern "system" fn ll_mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let msg = wparam as u32;
        if matches!(
            msg,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        ) {
            let _ = catch_unwind(AssertUnwindSafe(|| {
                LAST_HOOK_TICK.store(tick_ms(), Ordering::Relaxed);
                if let Some(producer) = HOOK_PRODUCER.get() {
                    let _ = producer.push_from_hook(KeyEventKind::FocusOrMouseReset, tick_ms());
                }
                // The caret may move: send held keys now rather than after the click.
                let cancelled =
                    HOLD.with(|h| h.try_borrow_mut().is_ok_and(|mut h| h.cancel_wait()));
                if cancelled {
                    HOLD_WAIT_SEQ.store(0, Ordering::SeqCst);
                    post_hold_release(0, HOLD_CONTINUE);
                }
            }));
        }
    }
    // SAFETY: always chain to the next hook in the OS hook chain.
    unsafe { CallNextHookEx(ptr::null_mut(), code, wparam, lparam) }
}

/// Window classes whose focused control is a classic Win32 edit control, where
/// `ES_PASSWORD` is authoritative and UI Automation is unnecessary.
fn is_classic_edit_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c == "edit" || c.starts_with("richedit") || c == "scintilla"
}

/// Browsers and Electron render their own controls (no `ES_PASSWORD`); for these a failed
/// UIA probe is treated as "might be a password field" (fail closed).
fn is_self_rendered_class(class: &str) -> bool {
    let c = class.to_ascii_lowercase();
    c.starts_with("chrome_")
        || c.starts_with("mozillawindowclass")
        || c.starts_with("windows.ui.core")
        || c == "applicationframewindow"
        || c.starts_with("intermediate d3d window")
}

/// Whether this process itself runs elevated (cached). When it does, elevated target windows are
/// at the same integrity level, so UIPI does not block injection and they must not be skipped:
/// previously every window was treated as off-limits whenever the app was started as administrator.
fn self_is_elevated() -> bool {
    static SELF_ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SELF_ELEVATED.get_or_init(|| query_elevation(std::process::id()).unwrap_or(false))
}

/// Target is off-limits when it is elevated and we are not, or when it cannot be inspected.
fn target_blocked_by_uac(pid: u32) -> bool {
    match query_elevation(pid) {
        None => true,
        Some(elevated) => elevated && !self_is_elevated(),
    }
}

/// `Some(true/false)` = token elevation of `pid`; `None` = could not be inspected (typically a higher
/// integrity level). Callers FAIL CLOSED on `None` so the pipeline never injects into a window UIPI
/// would block or that may be privileged.
fn query_elevation(pid: u32) -> Option<bool> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` is read-only.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut token: *mut c_void = ptr::null_mut();
    // SAFETY: `process` is a valid handle; `token` is a valid out-pointer.
    let opened = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
    // SAFETY: `process` was opened above and is closed exactly once here.
    unsafe {
        CloseHandle(process);
    }
    if opened == 0 || token.is_null() {
        return None;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut returned = 0u32;
    // SAFETY: `elevation` is a valid `TOKEN_ELEVATION` of exactly the size passed; `token`
    // has `TOKEN_QUERY` access.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast::<c_void>(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
    };
    // SAFETY: `token` was opened above and is closed exactly once here.
    unsafe {
        CloseHandle(token);
    }
    if ok == 0 {
        None
    } else {
        Some(elevation.TokenIsElevated != 0)
    }
}

#[derive(Clone)]
struct CachedFocus {
    at: Instant,
    foreground: usize,
    focus: usize,
    info: ActiveWindowInfo,
}

/// Native Windows foreground window & control inspector.
#[derive(Default)]
pub struct Win32FocusProvider {
    cache: Mutex<Option<CachedFocus>>,
}

impl std::fmt::Debug for Win32FocusProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Win32FocusProvider").finish()
    }
}

impl Win32FocusProvider {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cheap handles used as the cache key.
    fn foreground_and_focus() -> OsResult<(HWND, HWND, u32, u32)> {
        // SAFETY: `GetForegroundWindow` is safe from any thread; returns null if none.
        let hwnd: HWND = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return Err(OsError::FocusQuery("No foreground window".into()));
        }
        let mut pid: u32 = 0;
        // SAFETY: `hwnd` is non-null; `pid` is a valid stack pointer.
        let tid = unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let mut focus_hwnd = hwnd;
        // SAFETY: `GUITHREADINFO` is a plain C POD struct where all-zero is a valid initial state.
        let mut gui_info: GUITHREADINFO = unsafe { std::mem::zeroed() };
        gui_info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        // SAFETY: `gui_info` is zero-initialized with the exact `cbSize`; the call is read-only.
        if tid != 0
            && unsafe { GetGUIThreadInfo(tid, &mut gui_info) } != 0
            && !gui_info.hwndFocus.is_null()
        {
            focus_hwnd = gui_info.hwndFocus;
        }
        Ok((hwnd, focus_hwnd, pid, tid))
    }

    fn build_info(hwnd: HWND, focus_hwnd: HWND, pid: u32) -> ActiveWindowInfo {
        let process_name = query_process_exe_name(pid).unwrap_or_else(|| "unknown.exe".into());
        let window_class = query_window_class(focus_hwnd)
            .or_else(|| query_window_class(hwnd))
            .unwrap_or_default();

        // SAFETY: `GetWindowLongW` on a window handle reads the style bitmask without side effects.
        let focus_style = unsafe { GetWindowLongW(focus_hwnd, GWL_STYLE) };
        // SAFETY: as above.
        let top_style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) };
        let mut is_password_field = (focus_style & ES_PASSWORD_STYLE) != 0
            || (top_style & ES_PASSWORD_STYLE) != 0
            || window_class.to_ascii_lowercase().contains("password");

        if !is_classic_edit_class(&window_class) {
            match crate::uia::focused_element_is_password() {
                Some(true) => is_password_field = true,
                Some(false) => {}
                None if is_self_rendered_class(&window_class) => is_password_field = true,
                None => {}
            }
        }

        ActiveWindowInfo {
            window_id: window_identity(hwnd, focus_hwnd),
            process_name,
            window_class,
            is_password_field,
            is_elevated: target_blocked_by_uac(pid),
            is_fullscreen: check_is_fullscreen(hwnd),
        }
    }
}

impl WindowFocusProvider for Win32FocusProvider {
    fn active_window(&self) -> OsResult<ActiveWindowInfo> {
        let (hwnd, focus_hwnd, pid, _tid) = Self::foreground_and_focus()?;
        let key = (hwnd as usize, focus_hwnd as usize);
        if let Some(c) = self.cache.lock().as_ref() {
            if (c.foreground, c.focus) == key && c.at.elapsed() < FOCUS_CACHE_TTL {
                return Ok(c.info.clone());
            }
        }
        let info = Self::build_info(hwnd, focus_hwnd, pid);
        *self.cache.lock() = Some(CachedFocus {
            at: Instant::now(),
            foreground: key.0,
            focus: key.1,
            info: info.clone(),
        });
        Ok(info)
    }

    fn active_window_verified(&self) -> OsResult<ActiveWindowInfo> {
        let (hwnd, focus_hwnd, pid, _tid) = Self::foreground_and_focus()?;
        let info = Self::build_info(hwnd, focus_hwnd, pid);
        *self.cache.lock() = Some(CachedFocus {
            at: Instant::now(),
            foreground: hwnd as usize,
            focus: focus_hwnd as usize,
            info: info.clone(),
        });
        Ok(info)
    }
}

/// Identity of the place being typed into: the foreground window and its focused control.
/// A focus move to another control in the same window (a chat app focusing its search box, a
/// form moving to the next field on its own) starts a new word and blocks a pending fix, as
/// AutoHotkey's hotstring recognizer does since v1.1.28.
fn window_identity(hwnd: HWND, focus_hwnd: HWND) -> u64 {
    (hwnd as usize as u64).rotate_left(32) ^ (focus_hwnd as usize as u64)
}

/// Lower-case exe name of the foreground window's process. Cheap: no UI Automation and no COM,
/// so it adds no threads to the caller (used by the optional AutoHotkey channel).
pub fn foreground_process_name() -> Option<String> {
    // SAFETY: `GetForegroundWindow` is safe from any thread; returns null if none.
    let hwnd: HWND = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    // SAFETY: `hwnd` is non-null; `pid` is a valid stack pointer.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    query_process_exe_name(pid)
}

fn query_process_exe_name(pid: u32) -> Option<String> {
    let full = query_process_image_path(pid)?;
    full.rsplit('\\').next().map(|s| s.to_ascii_lowercase())
}

/// Full path of the process image, or `None` if it cannot be opened.
fn query_process_image_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    // SAFETY: `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` is read-only and closed below.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let mut buf = [0u16; MAX_PATH as usize];
    let mut size = buf.len() as u32;
    // SAFETY: `handle` is valid; `buf` and `size` match allocated capacity.
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
    // SAFETY: Always close the opened process handle.
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || size == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

/// The program's own display name ("Windows Terminal", "Notepad") from its version resource,
/// for menus. `None` if the program has no description.
fn query_file_description(path: &str) -> Option<String> {
    let wide = to_wide_null(path);
    let mut ignored = 0u32;
    // SAFETY: `wide` is NUL-terminated; out-parameter is valid.
    let len = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut ignored) };
    if len == 0 || len > 1 << 20 {
        return None;
    }
    let mut data = vec![0u8; len as usize];
    // SAFETY: `data` has exactly `len` bytes.
    if unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, len, data.as_mut_ptr().cast()) } == 0 {
        return None;
    }
    let query = |sub: &str| -> Option<(*const u8, u32)> {
        let sub = to_wide_null(sub);
        let mut ptr: *mut c_void = ptr::null_mut();
        let mut n = 0u32;
        // SAFETY: `data` holds the version block read above and outlives the returned pointer's
        // use below; VerQueryValueW returns a pointer into that block.
        let ok = unsafe { VerQueryValueW(data.as_ptr().cast(), sub.as_ptr(), &mut ptr, &mut n) };
        (ok != 0 && !ptr.is_null() && n > 0).then_some((ptr as *const u8, n))
    };
    let (tp, tn) = query("\\VarFileInfo\\Translation")?;
    if tn < 4 {
        return None;
    }
    // SAFETY: the translation entry is at least 4 bytes (checked) inside `data`.
    let (lang, cp) = unsafe {
        (
            u16::from_le_bytes([*tp, *tp.add(1)]),
            u16::from_le_bytes([*tp.add(2), *tp.add(3)]),
        )
    };
    let (dp, dn) = query(&format!(
        "\\StringFileInfo\\{lang:04x}{cp:04x}\\FileDescription"
    ))?;
    // SAFETY: `dn` UTF-16 units (including the NUL) inside `data`; read unaligned-safe.
    let units: Vec<u16> = (0..dn as usize)
        .map(|i| unsafe { u16::from_le_bytes([*dp.add(2 * i), *dp.add(2 * i + 1)]) })
        .take_while(|&u| u != 0)
        .collect();
    let text = String::from_utf16_lossy(&units).trim().to_string();
    (!text.is_empty() && text.chars().count() <= 60).then_some(text)
}

/// Display name of the program that owns `hwnd`: its description if it has one.
pub(crate) fn window_app_display_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out-parameter; any window handle value is accepted.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    query_process_image_path(pid).and_then(|p| query_file_description(&p))
}

/// Window class name of `hwnd` (used by the tray to skip taskbar windows).
pub(crate) fn window_class_name(hwnd: HWND) -> Option<String> {
    query_window_class(hwnd)
}

/// Lower-case executable name of the process that owns `hwnd`.
pub(crate) fn window_process_name(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    // SAFETY: `pid` is a valid out-parameter; any window handle value is accepted.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    query_process_exe_name(pid)
}

fn query_window_class(hwnd: HWND) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: `buf` is 256 `u16` elements; `GetClassNameW` writes at most `buf.len()` including NUL.
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

fn check_is_fullscreen(hwnd: HWND) -> bool {
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: `rect` is a valid mutable stack struct pointer.
    let ok = unsafe { GetWindowRect(hwnd, &mut rect) };
    if ok == 0 {
        return false;
    }
    // SAFETY: `GetSystemMetrics` has no pointer preconditions and is read-only.
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    sw > 0 && sh > 0 && rect.left <= 0 && rect.top <= 0 && rect.right >= sw && rect.bottom >= sh
}

/// Native Windows `SendInput` Unicode text injector (primary, non-clipboard).
#[derive(Debug, Default)]
pub struct Win32SendInputInjector;

impl Win32SendInputInjector {
    fn dispatch_inputs(inputs: &[INPUT]) -> OsResult<()> {
        if inputs.is_empty() {
            return Ok(());
        }
        // SAFETY: `inputs` is a contiguous slice of initialized `INPUT` structs with exact size.
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent as usize != inputs.len() {
            return Err(OsError::ReplacementAborted(format!(
                "SendInput delivered {}/{} events (possible UIPI/elevated target).",
                sent,
                inputs.len()
            )));
        }
        Ok(())
    }

    fn key_event(vk: u16, scan: u16, flags: u32) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: SYNTHETIC_EVENT_TAG,
                },
            },
        }
    }
}

impl Win32SendInputInjector {
    fn push_backspaces(inputs: &mut Vec<INPUT>, count: usize) {
        for _ in 0..count {
            inputs.push(Self::key_event(VK_BACK, 0, 0));
            inputs.push(Self::key_event(VK_BACK, 0, KEYEVENTF_KEYUP));
        }
    }

    fn push_text(inputs: &mut Vec<INPUT>, text: &str) {
        for code_unit in text.encode_utf16() {
            inputs.push(Self::key_event(0, code_unit, KEYEVENTF_UNICODE));
            inputs.push(Self::key_event(
                0,
                code_unit,
                KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
            ));
        }
    }
}

impl TextInjector for Win32SendInputInjector {
    fn send_backspaces(&self, count: usize) -> OsResult<()> {
        let mut inputs = Vec::with_capacity(count * 2);
        Self::push_backspaces(&mut inputs, count);
        Self::dispatch_inputs(&inputs)
    }

    fn send_unicode_text(&self, text: &str) -> OsResult<()> {
        let mut inputs = Vec::with_capacity(text.len() * 2);
        Self::push_text(&mut inputs, text);
        Self::dispatch_inputs(&inputs)
    }

    fn command_modifier_held(&self) -> bool {
        key_is_down(VK_CONTROL)
            || key_is_down(VK_MENU)
            || key_is_down(VK_LWIN)
            || key_is_down(VK_RWIN)
    }

    /// One `SendInput` call: Windows inserts the whole batch into the input stream without
    /// interleaving any other keyboard or mouse input.
    fn send_replacement(&self, backspaces: usize, text: &str) -> OsResult<()> {
        let mut inputs = Vec::with_capacity((backspaces + text.len()) * 2);
        Self::push_backspaces(&mut inputs, backspaces);
        Self::push_text(&mut inputs, text);
        Self::dispatch_inputs(&inputs)
    }

    fn send_paste_shortcut(&self) -> OsResult<()> {
        let inputs = [
            Self::key_event(VK_CONTROL, 0, 0),
            Self::key_event(VK_V, 0, 0),
            Self::key_event(VK_V, 0, KEYEVENTF_KEYUP),
            Self::key_event(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ];
        Self::dispatch_inputs(&inputs)
    }
}

/// Guarded Win32 clipboard helper (used ONLY if clipboard fallback is enabled).
#[derive(Debug, Default)]
pub struct Win32ClipboardGuard;

impl ClipboardGuard for Win32ClipboardGuard {
    fn sequence_number(&self) -> u32 {
        // SAFETY: `GetClipboardSequenceNumber` is thread-safe and requires no open clipboard.
        unsafe { GetClipboardSequenceNumber() }
    }

    fn capture_snapshot(&self, max_bytes: usize) -> OsResult<ClipboardSnapshot> {
        let seq = self.sequence_number();
        // SAFETY: `OpenClipboard(null)` opens clipboard for current task; paired with `CloseClipboard`.
        if unsafe { OpenClipboard(ptr::null_mut()) } == 0 {
            return Err(OsError::ClipboardUnsafe(
                "Failed to open Windows clipboard".into(),
            ));
        }

        // SAFETY: Clipboard is open; querying available format count and CF_UNICODETEXT is read-only.
        let format_count = unsafe { CountClipboardFormats() };
        // SAFETY: Clipboard is open; `IsClipboardFormatAvailable` has no pointer preconditions.
        let has_unicode = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } != 0;
        let has_non_text_formats = format_count > 0 && (!has_unicode || format_count > 4);

        let mut text = None;
        let mut approx_bytes = 0usize;

        if has_unicode && !has_non_text_formats {
            // SAFETY: Clipboard is open; `GetClipboardData` handle is owned by the system.
            let hdata = unsafe { GetClipboardData(CF_UNICODETEXT) };
            if !hdata.is_null() {
                // SAFETY: `hdata` is a non-null global handle returned by `GetClipboardData`.
                let sz = unsafe { GlobalSize(hdata) };
                approx_bytes = sz;
                if sz <= max_bytes && sz >= 2 {
                    // SAFETY: Locking `hdata` while clipboard is open; paired with `GlobalUnlock`.
                    let ptr = unsafe { GlobalLock(hdata) } as *const u16;
                    if !ptr.is_null() {
                        let u16_len = sz / 2;
                        // SAFETY: `ptr` is locked for `u16_len` u16 elements.
                        let slice = unsafe { std::slice::from_raw_parts(ptr, u16_len) };
                        let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                        text = Some(String::from_utf16_lossy(&slice[..nul_pos]));
                        // SAFETY: Matches `GlobalLock` above.
                        unsafe {
                            GlobalUnlock(hdata);
                        }
                    }
                }
            }
        }

        // SAFETY: Matches `OpenClipboard` above.
        unsafe {
            CloseClipboard();
        }

        Ok(ClipboardSnapshot {
            sequence_number: seq,
            text,
            has_non_text_formats,
            approx_bytes,
        })
    }

    fn set_text(&self, text: &str) -> OsResult<u32> {
        let wide = to_wide_null(text);
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        // SAFETY: Open/Empty/Set/Close clipboard sequence with GMEM_MOVEABLE buffer.
        // On any failure before `SetClipboardData` succeeds, `hmem` is explicitly freed via `GlobalFree`.
        unsafe {
            if OpenClipboard(ptr::null_mut()) == 0 {
                return Err(OsError::ClipboardUnsafe(
                    "Failed to open clipboard for write".into(),
                ));
            }
            if EmptyClipboard() == 0 {
                CloseClipboard();
                return Err(OsError::ClipboardUnsafe("EmptyClipboard failed".into()));
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem.is_null() {
                CloseClipboard();
                return Err(OsError::ClipboardUnsafe("GlobalAlloc failed".into()));
            }
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                let _ = GlobalFree(hmem);
                CloseClipboard();
                return Err(OsError::ClipboardUnsafe("GlobalLock failed".into()));
            }
            ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                let _ = GlobalFree(hmem);
                CloseClipboard();
                return Err(OsError::ClipboardUnsafe("SetClipboardData failed".into()));
            }
            CloseClipboard();
        }
        Ok(self.sequence_number())
    }

    fn restore_snapshot(&self, snapshot: &ClipboardSnapshot, expected_seq: u32) -> OsResult<()> {
        if self.sequence_number() != expected_seq {
            return Err(OsError::ClipboardUnsafe(
                "Clipboard was modified concurrently; skipping restore to preserve user data."
                    .into(),
            ));
        }
        if let Some(ref original) = snapshot.text {
            let _ = self.set_text(original)?;
        } else {
            // Original clipboard was empty: clear it so injected replacement text never leaks!
            // SAFETY: Open/Empty/Close clipboard sequence with no memory allocations.
            unsafe {
                if OpenClipboard(ptr::null_mut()) != 0 {
                    let _ = EmptyClipboard();
                    CloseClipboard();
                }
            }
        }
        Ok(())
    }
}

/// HKCU `Run` key startup registrar (zero admin elevation, relocation-aware).
#[derive(Debug, Default)]
pub struct Win32StartupRegistrar;

impl StartupRegistrar for Win32StartupRegistrar {
    fn inspect(&self, current_exe: &Path) -> OsResult<StartupStatus> {
        let subkey = to_wide_null(RUN_KEY_PATH);
        let val_name = to_wide_null(RUN_VALUE_NAME);
        let mut hkey: HKEY = ptr::null_mut();

        // SAFETY: Read-only registry open on HKCU; closed before returning.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != 0 {
            return Ok(StartupStatus::Disabled);
        }

        let mut buf = [0u16; 1024];
        let mut byte_len = (buf.len() * 2) as u32;
        let mut reg_type: u32 = 0;
        // SAFETY: `hkey` is valid; `buf` holds `byte_len` bytes.
        let q = unsafe {
            RegQueryValueExW(
                hkey,
                val_name.as_ptr(),
                ptr::null_mut(),
                &mut reg_type,
                buf.as_mut_ptr() as *mut u8,
                &mut byte_len,
            )
        };
        // SAFETY: Matches `RegOpenKeyExW` above.
        unsafe {
            RegCloseKey(hkey);
        }

        if q != 0 {
            return Ok(StartupStatus::Disabled);
        }

        let u16_count = (byte_len as usize) / 2;
        let nul_pos = buf[..u16_count]
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(u16_count);
        let registered = String::from_utf16_lossy(&buf[..nul_pos]);
        let expected = format!("\"{}\"", current_exe.display());

        if registered == expected {
            Ok(StartupStatus::EnabledCurrentPath(registered))
        } else {
            Ok(StartupStatus::EnabledStalePath {
                registered,
                current: expected,
            })
        }
    }

    fn enable(&self, current_exe: &Path) -> OsResult<()> {
        let subkey = to_wide_null(RUN_KEY_PATH);
        let val_name = to_wide_null(RUN_VALUE_NAME);
        let quoted = format!("\"{}\"", current_exe.display());
        let data = to_wide_null(&quoted);

        let mut hkey: HKEY = ptr::null_mut();
        // SAFETY: Opens HKCU Run key with write permission; closed below.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status != 0 {
            return Err(OsError::Startup(format!(
                "RegOpenKeyExW failed with code {}",
                status
            )));
        }

        // SAFETY: `data` is NUL-terminated UTF-16 matching `REG_SZ`.
        let set_status = unsafe {
            RegSetValueExW(
                hkey,
                val_name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr() as *const u8,
                (data.len() * 2) as u32,
            )
        };
        // SAFETY: Matches `RegOpenKeyExW` above.
        unsafe {
            RegCloseKey(hkey);
        }

        if set_status != 0 {
            return Err(OsError::Startup(format!(
                "RegSetValueExW failed with code {}",
                set_status
            )));
        }
        Ok(())
    }

    fn disable(&self) -> OsResult<()> {
        let subkey = to_wide_null(RUN_KEY_PATH);
        let val_name = to_wide_null(RUN_VALUE_NAME);
        let mut hkey: HKEY = ptr::null_mut();

        // SAFETY: Opens HKCU Run key with write permission; closed below.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status != 0 {
            return Ok(());
        }
        // SAFETY: Deletes only our own `WinAutoCorrect` startup entry and closes `hkey`.
        unsafe {
            let _ = RegDeleteValueW(hkey, val_name.as_ptr());
            RegCloseKey(hkey);
        }
        Ok(())
    }
}
