//! Windows platform host: one dedicated thread that owns the hidden message window, the
//! system-tray icon + menu, both low-level hooks, and the Win32 message loop.
//!
//! STATUS: compiled and clippy-checked for `x86_64-pc-windows-gnu` only. Runtime behaviour
//! has NOT been verified on a real Windows 10/11 desktop; follow
//! `docs/WINDOWS_TEST_CHECKLIST.md` before trusting it.
//!
//! Lifecycle: [`PlatformHost::start`] -> hooks + tray live until [`PlatformHost::stop`],
//! which removes the tray icon, unhooks, destroys the window, ends the loop and joins.

#![cfg(windows)]

use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::Sender;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, ClientToScreen, CreateFontIndirectW, CreateSolidBrush, DeleteObject, DrawTextW,
    EndPaint, FillRect, GetDC, GetMonitorInfoW, GetStockObject, GetSysColor, InvalidateRect,
    MonitorFromPoint, ReleaseDC, SelectObject, SetBkMode, SetTextColor, COLOR_INFOBK,
    COLOR_INFOTEXT, DEFAULT_GUI_FONT, DT_CALCRECT, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    MONITORINFO, MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NIM_SETVERSION, NIN_SELECT, NOTIFYICONDATAW, NOTIFYICON_VERSION_4,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetForegroundWindow,
    GetGUIThreadInfo, GetMessageW, GetSystemMetrics, GetWindowThreadProcessId, IsWindow, KillTimer,
    LoadIconW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW,
    SetForegroundWindow, SetMenuDefaultItem, SetTimer, SetWindowPos, ShowWindow,
    SystemParametersInfoW, TrackPopupMenu, TranslateMessage, EVENT_SYSTEM_FOREGROUND,
    GUITHREADINFO, HICON, HWND_TOPMOST, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, MF_CHECKED,
    MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, NONCLIENTMETRICSW, SM_CXSMICON,
    SPI_GETNONCLIENTMETRICS, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_APP,
    WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_HOTKEY, WM_LBUTTONUP, WM_NULL,
    WM_PAINT, WM_RBUTTONUP, WM_TIMER, WNDCLASSW, WS_BORDER, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

use crate::pipeline::InputQueueProducer;
use crate::traits::WindowFocusProvider;
use crate::traits::{OsError, OsResult, TrayMenuAction};
use crate::windows_impl::{
    hold_flush_all, hold_on_release_message, hold_on_timer, install_hooks,
    ms_since_last_hook_event, ms_since_last_user_input, reinstall_hooks, set_hold_window,
    to_wide_null, uninstall_hooks, HOLD_TIMER_ID, WM_HOLD_RELEASE,
};

const WM_TRAY: u32 = WM_APP + 1;
const WM_HOST_STOP: u32 = WM_APP + 2;
const WM_HOST_REFRESH: u32 = WM_APP + 3;
const WM_SUGGEST_SHOW: u32 = WM_APP + 4;
const WM_SUGGEST_HIDE: u32 = WM_APP + 5;
const SUGGEST_TIMER_ID: usize = 2;

/// `RegisterHotKey` ids for the four configurable shortcuts and the three suggestion picks.
const HK_TOGGLE: i32 = 1;
const HK_PAUSE: i32 = 2;
const HK_UNDO: i32 = 3;
const HK_SETTINGS: i32 = 4;
const HK_PICK_BASE: i32 = 11;

const TRAY_ICON_ID: u32 = 1;
/// Retries adding the tray icon while the taskbar is not ready yet (e.g. right after sign-in
/// when started with Windows), so the icon is never silently missing.
const TRAY_RETRY_TIMER_ID: usize = 3;
const TRAY_RETRY_INTERVAL_MS: u32 = 2_000;
/// Icon resource ids embedded by `crates/ac-app/build.rs` (1 is the program icon).
const IDI_APP: u16 = 1;
const IDI_TRAY_ON: u16 = 2;
const IDI_TRAY_OFF: u16 = 3;
/// `NIN_KEYSELECT` = `NIN_SELECT | NINF_KEY` (Enter/Space on the focused tray icon).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
/// Ignore a second select notification this soon after the first (the shell can send two).
const TRAY_SELECT_DEBOUNCE_MS: u64 = 400;
const WATCHDOG_TIMER_ID: usize = 1;
const WATCHDOG_INTERVAL_MS: u32 = 3_000;
/// The hook is considered dead if the user is actively typing but no callback ran this long.
const HOOK_SILENCE_LIMIT_MS: u64 = 6_000;
/// Minimum spacing between watchdog re-installs.
const MIN_REINSTALL_SPACING_MS: u64 = 10_000;

const ID_TOGGLE: usize = 1001;
const ID_PAUSE_APP: usize = 1002;
const ID_UNDO: usize = 1003;
const ID_SETTINGS: usize = 1004;
const ID_LAB: usize = 1005;
const ID_EXPORT: usize = 1006;
const ID_STARTUP: usize = 1007;
const ID_DIAG: usize = 1008;
const ID_EXIT: usize = 1009;
const ID_SUGGEST: usize = 1010;
const ID_ABOUT: usize = 1011;

/// Live state mirrored into the tray menu (checkmarks / tooltip). The app updates these and
/// calls [`PlatformHost::refresh`].
#[derive(Clone)]
pub struct TrayState {
    pub enabled: Arc<AtomicBool>,
    pub start_with_windows: Arc<AtomicBool>,
    pub suggestions_enabled: Arc<AtomicBool>,
    /// What a single left click on the tray icon does: 0 = open Settings,
    /// 1 = toggle autocorrect, 2 = open the Correction Laboratory.
    pub left_click: Arc<std::sync::atomic::AtomicU8>,
    /// Global shortcuts from settings; re-registered on every [`PlatformHost::refresh`].
    pub shortcuts: Arc<parking_lot::Mutex<ac_storage::config::ShortcutsConfig>>,
    /// Per-app pauses, so the menu can say "Pause in X" or "Resume in X" with a checkmark.
    pub compat: Option<Arc<crate::compat::CompatManager>>,
}

struct HostShared {
    commands: Sender<TrayMenuAction>,
    state: TrayState,
}

/// Process name of the app that was in the foreground when the tray menu was opened
/// (while the menu is open the foreground window is the taskbar, not the user's app).
static LAST_FOREGROUND_APP: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);

/// The foreground application captured when the tray menu was last opened.
pub fn last_foreground_app() -> Option<String> {
    LAST_FOREGROUND_APP.lock().clone()
}

static SHARED: OnceLock<HostShared> = OnceLock::new();
/// The user's window that was in front when the tray menu opened (restored for "Undo").
static LAST_FOREGROUND_HWND: AtomicU64 = AtomicU64::new(0);
static HOST_HWND: AtomicU64 = AtomicU64::new(0);
static POPUP_HWND: AtomicU64 = AtomicU64::new(0);
static POPUP_VISIBLE: AtomicBool = AtomicBool::new(false);
/// Words to show in the suggestions popup (set before `WM_SUGGEST_SHOW` is posted).
static POPUP_WORDS: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());
/// Shortcuts that could not be registered (taken by another program), as setting names.
static SHORTCUT_PROBLEMS: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());

/// Names of shortcuts that Windows refused to register (usually: another program owns them).
pub fn shortcut_problems() -> Vec<String> {
    SHORTCUT_PROBLEMS.lock().clone()
}

/// Shows the suggestions popup near the text caret of the foreground window. Callable from
/// any thread; does nothing if the host is not running or the caret position is unknown.
pub fn show_suggestions(words: &[String]) {
    let host = HOST_HWND.load(Ordering::Acquire);
    if host == 0 || words.is_empty() {
        return;
    }
    *POPUP_WORDS.lock() = words.iter().take(3).cloned().collect();
    // SAFETY: posting to a window owned by the host thread; fails harmlessly if it is gone.
    unsafe {
        PostMessageW(host as HWND, WM_SUGGEST_SHOW, 0, 0);
    }
}

/// Hides the suggestions popup (cheap no-op when it is not visible).
pub fn hide_suggestions() {
    if !POPUP_VISIBLE.load(Ordering::Acquire) {
        return;
    }
    let host = HOST_HWND.load(Ordering::Acquire);
    if host != 0 {
        // SAFETY: see `show_suggestions`.
        unsafe {
            PostMessageW(host as HWND, WM_SUGGEST_HIDE, 0, 0);
        }
    }
}
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// True once the shell accepted `NOTIFYICON_VERSION_4` (select / context-menu notifications).
static TRAY_V4: AtomicBool = AtomicBool::new(false);
/// True while the tray icon is known to be shown.
static TRAY_SHOWN: AtomicBool = AtomicBool::new(false);
static LAST_TRAY_SELECT_TICK: AtomicU64 = AtomicU64::new(0);
/// Last foreground window that belongs to a real application (not the taskbar or our own
/// windows), kept by a foreground WinEvent hook. Used for "Pause in <app>" and tray "Undo".
static LAST_USER_HWND: AtomicU64 = AtomicU64::new(0);
static FOREGROUND_HOOK: AtomicU64 = AtomicU64::new(0);
/// Font for the suggestions popup (the system message font, scaled for the display).
static POPUP_FONT: AtomicU64 = AtomicU64::new(0);
static LAST_REINSTALL_TICK: AtomicU64 = AtomicU64::new(0);
static HOOK_REINSTALLS: AtomicU64 = AtomicU64::new(0);

/// Number of times the watchdog had to re-install the hooks (diagnostics).
pub fn hook_reinstall_count() -> u64 {
    HOOK_REINSTALLS.load(Ordering::Relaxed)
}

/// Handle to the running platform thread.
pub struct PlatformHost {
    hwnd: usize,
    thread: Option<JoinHandle<()>>,
}

impl PlatformHost {
    /// Starts the host thread and waits (up to 5 s) until hooks and tray are installed.
    /// Only one host per process is supported.
    pub fn start(
        producer: InputQueueProducer,
        commands: Sender<TrayMenuAction>,
        state: TrayState,
    ) -> OsResult<Self> {
        SHARED
            .set(HostShared { commands, state })
            .map_err(|_| OsError::HookInit("platform host already started".into()))?;
        let (ready_tx, ready_rx) = mpsc::channel::<Result<usize, String>>();
        let thread = std::thread::Builder::new()
            .name("ac-platform-host".into())
            .spawn(move || host_thread_main(producer, ready_tx))
            .map_err(|e| OsError::HookInit(format!("cannot spawn platform thread: {e}")))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(hwnd)) => Ok(Self {
                hwnd,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(OsError::HookInit(e))
            }
            Err(_) => Err(OsError::HookInit(
                "platform thread did not become ready in time".into(),
            )),
        }
    }

    /// Asks the host to refresh the tray tooltip/icon after `enabled` changed.
    pub fn refresh(&self) {
        // SAFETY: posting a plain message to a window owned by the host thread is thread-safe;
        // if the window is already gone the call just fails.
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_HOST_REFRESH, 0, 0);
        }
    }

    /// Removes the tray icon, uninstalls the hooks, ends the message loop and joins the thread.
    pub fn stop(mut self) {
        // SAFETY: see `refresh`.
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_HOST_STOP, 0, 0);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn host_thread_main(producer: InputQueueProducer, ready: mpsc::Sender<Result<usize, String>>) {
    let class_name = to_wide_null("WinAutoCorrectHostWindow");
    // SAFETY: a null module name returns the handle of the current executable.
    let hinstance = unsafe { GetModuleHandleW(ptr::null()) };
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(host_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: ptr::null_mut(),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    // SAFETY: `wc` is fully initialised and `class_name` outlives the call.
    if unsafe { RegisterClassW(&wc) } == 0 {
        let _ = ready.send(Err("RegisterClassW failed".into()));
        return;
    }
    let title = to_wide_null("WinAutoCorrect");
    // SAFETY: valid class/title pointers; a never-shown, zero-size top-level window is the
    // documented way to own a tray icon and receive `TaskbarCreated`.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        let _ = ready.send(Err("CreateWindowExW failed".into()));
        return;
    }
    let taskbar_msg = to_wide_null("TaskbarCreated");
    // SAFETY: valid NUL-terminated UTF-16 string.
    TASKBAR_CREATED.store(
        unsafe { RegisterWindowMessageW(taskbar_msg.as_ptr()) },
        Ordering::Relaxed,
    );

    if let Err(e) = install_hooks(producer) {
        // SAFETY: `hwnd` was created above on this thread.
        unsafe {
            DestroyWindow(hwnd);
        }
        let _ = ready.send(Err(e.to_string()));
        return;
    }
    HOST_HWND.store(hwnd as u64, Ordering::Release);
    set_hold_window(hwnd as isize);
    ensure_tray(hwnd);
    // SAFETY: out-of-context WinEvent hook; the callback runs on this thread's message loop.
    let fg_hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            ptr::null_mut(),
            Some(foreground_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    FOREGROUND_HOOK.store(fg_hook as u64, Ordering::Release);
    // SAFETY: plain query.
    remember_user_window(unsafe { GetForegroundWindow() });
    register_shortcuts(hwnd);
    create_popup_window(hinstance);
    // SAFETY: `hwnd` is valid; a NULL timer proc posts WM_TIMER to the window.
    unsafe {
        SetTimer(hwnd, WATCHDOG_TIMER_ID, WATCHDOG_INTERVAL_MS, None);
    }
    let _ = ready.send(Ok(hwnd as usize));

    // Standard message loop; `PostQuitMessage` (from WM_DESTROY) ends it.
    // SAFETY: `msg` is a valid out-parameter; the loop runs on the thread that owns `hwnd`.
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    uninstall_hooks();
}

fn register_shortcuts(hwnd: HWND) {
    let sc = SHARED
        .get()
        .map(|s| s.state.shortcuts.lock().clone())
        .unwrap_or_else(|| ac_storage::config::AppConfig::default().shortcuts);
    let mut hook_list: Vec<(u32, u32)> = Vec::new();
    let mut problems = Vec::new();
    for (id, name, text) in [
        (HK_TOGGLE, "toggle_enabled", &sc.toggle_enabled),
        (HK_PAUSE, "pause_current_app", &sc.pause_current_app),
        (HK_UNDO, "undo_last_correction", &sc.undo_last_correction),
        (HK_SETTINGS, "open_settings", &sc.open_settings),
    ] {
        // SAFETY: unregistering an id that is not registered simply fails.
        unsafe {
            UnregisterHotKey(hwnd, id);
        }
        let Ok(Some(hk)) = ac_storage::shortcuts::parse_hotkey(text) else {
            continue;
        };
        // SAFETY: `hwnd` is this thread's window; the id is unique within it.
        if unsafe { RegisterHotKey(hwnd, id, hk.modifiers | MOD_NOREPEAT, hk.vk) } != 0 {
            hook_list.push((hk.modifiers, hk.vk));
        } else {
            problems.push(name.to_string());
        }
    }
    if POPUP_VISIBLE.load(Ordering::Acquire) {
        for hk in ac_storage::shortcuts::suggestion_pick_hotkeys()
            .iter()
            .take(POPUP_WORDS.lock().len())
        {
            hook_list.push((hk.modifiers, hk.vk));
        }
    }
    *SHORTCUT_PROBLEMS.lock() = problems;
    *REGISTERED_SHORTCUTS.lock() = hook_list.clone();
    crate::windows_impl::set_hook_shortcuts(&hook_list);
}

/// The configurable shortcuts currently registered (the pick keys are added while the popup shows).
static REGISTERED_SHORTCUTS: parking_lot::Mutex<Vec<(u32, u32)>> =
    parking_lot::Mutex::new(Vec::new());

fn set_pick_hotkeys(hwnd: HWND, count: usize) {
    let mut list = REGISTERED_SHORTCUTS.lock().clone();
    for (i, hk) in ac_storage::shortcuts::suggestion_pick_hotkeys()
        .iter()
        .enumerate()
    {
        let id = HK_PICK_BASE + i as i32;
        // SAFETY: as in `register_shortcuts`.
        unsafe {
            UnregisterHotKey(hwnd, id);
        }
        if i < count
            // SAFETY: as in `register_shortcuts`.
            && unsafe { RegisterHotKey(hwnd, id, hk.modifiers | MOD_NOREPEAT, hk.vk) } != 0
        {
            list.push((hk.modifiers, hk.vk));
        }
    }
    crate::windows_impl::set_hook_shortcuts(&list);
}

fn create_popup_window(hinstance: windows_sys::Win32::Foundation::HINSTANCE) {
    let class_name = to_wide_null("WinAutoCorrectSuggestions");
    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(popup_wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinstance,
        hIcon: ptr::null_mut(),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    // SAFETY: `wc` is fully initialised and `class_name` outlives the call.
    if unsafe { RegisterClassW(&wc) } == 0 {
        return;
    }
    // SAFETY: valid class pointer; a hidden, never-activated tool window owned by this thread.
    let popup = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class_name.as_ptr(),
            ptr::null(),
            WS_POPUP | WS_BORDER,
            0,
            0,
            10,
            10,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        )
    };
    if !popup.is_null() {
        POPUP_HWND.store(popup as u64, Ordering::Release);
    }
}

/// The system message font (what Windows uses for message boxes and menus), created once.
fn popup_font() -> windows_sys::Win32::Graphics::Gdi::HGDIOBJ {
    let cur = POPUP_FONT.load(Ordering::Acquire);
    if cur != 0 {
        return cur as _;
    }
    // SAFETY: `ncm` is a correctly sized out-parameter; the created font is stored and
    // deleted when the host stops.
    unsafe {
        let mut ncm: NONCLIENTMETRICSW = std::mem::zeroed();
        ncm.cbSize = std::mem::size_of::<NONCLIENTMETRICSW>() as u32;
        if SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            ncm.cbSize,
            (&mut ncm as *mut NONCLIENTMETRICSW).cast(),
            0,
        ) != 0
        {
            let font = CreateFontIndirectW(&ncm.lfMessageFont);
            if !font.is_null() {
                POPUP_FONT.store(font as u64, Ordering::Release);
                return font as _;
            }
        }
        GetStockObject(DEFAULT_GUI_FONT)
    }
}

fn popup_text() -> String {
    let words = POPUP_WORDS.lock().clone();
    let mut t = String::new();
    for (i, w) in words.iter().enumerate() {
        if i > 0 {
            t.push_str("     ");
        }
        t.push_str(&format!("Ctrl+{}: {}", i + 1, w));
    }
    t
}

/// Screen position just below the text caret of the foreground window, if Windows knows it.
fn caret_screen_point() -> Option<(i32, i32, i32)> {
    // SAFETY: plain queries; `gti` is a correctly sized out-parameter.
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_null() {
            return None;
        }
        let tid = GetWindowThreadProcessId(fg, ptr::null_mut());
        let mut gti: GUITHREADINFO = std::mem::zeroed();
        gti.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(tid, &mut gti) == 0 || gti.hwndCaret.is_null() {
            return None;
        }
        let r = gti.rcCaret;
        if r.bottom <= r.top {
            return None;
        }
        let mut pt = POINT {
            x: r.left,
            y: r.bottom,
        };
        if ClientToScreen(gti.hwndCaret, &mut pt) == 0 {
            return None;
        }
        Some((pt.x, pt.y, r.bottom - r.top))
    }
}

fn show_popup_now(host: HWND) {
    let popup = POPUP_HWND.load(Ordering::Acquire) as HWND;
    // SAFETY: `popup` was created on this thread (or is null, checked by IsWindow).
    if popup.is_null() || unsafe { IsWindow(popup) } == 0 {
        return;
    }
    // Safe fallback per spec: without a reliable caret position, show nothing.
    let Some((x, y, caret_h)) = caret_screen_point() else {
        hide_popup_now(host);
        return;
    };
    let text = to_wide_null(&popup_text());
    // Measure the text with the standard GUI font.
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    // SAFETY: DC acquired and released on this thread; the stock font needs no cleanup.
    unsafe {
        let dc = GetDC(popup);
        let old = SelectObject(dc, popup_font());
        DrawTextW(
            dc,
            text.as_ptr(),
            -1,
            &mut rc,
            DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(popup, dc);
    }
    let w = rc.right - rc.left + 16;
    let h = rc.bottom - rc.top + 8;
    let (mut px, mut py) = (x, y + 2);
    // Keep the popup on the caret's monitor; flip above the caret near the bottom edge.
    // SAFETY: `mi` is a correctly sized out-parameter.
    unsafe {
        let mon = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let wa = mi.rcWork;
            if py + h > wa.bottom {
                py = y - caret_h - h - 2;
            }
            px = px.min(wa.right - w).max(wa.left);
        }
    }
    // SAFETY: repositions and shows our own tool window without activating it.
    unsafe {
        SetWindowPos(
            popup,
            HWND_TOPMOST,
            px,
            py,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(popup, ptr::null(), 1);
        SetTimer(
            host,
            SUGGEST_TIMER_ID,
            crate::pipeline::SUGGESTION_LIFETIME_MS as u32,
            None,
        );
    }
    POPUP_VISIBLE.store(true, Ordering::Release);
    set_pick_hotkeys(host, POPUP_WORDS.lock().len());
}

fn hide_popup_now(host: HWND) {
    let was = POPUP_VISIBLE.swap(false, Ordering::AcqRel);
    let popup = POPUP_HWND.load(Ordering::Acquire) as HWND;
    // SAFETY: hiding our own window and killing our own timer.
    unsafe {
        if !popup.is_null() {
            ShowWindow(popup, SW_HIDE);
        }
        KillTimer(host, SUGGEST_TIMER_ID);
    }
    if was {
        set_pick_hotkeys(host, 0);
    }
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_PAINT {
        let text = to_wide_null(&popup_text());
        // SAFETY: standard paint sequence on the window's own thread.
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let brush = CreateSolidBrush(GetSysColor(COLOR_INFOBK));
            FillRect(dc, &ps.rcPaint, brush);
            DeleteObject(brush);
            let old = SelectObject(dc, popup_font());
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, GetSysColor(COLOR_INFOTEXT));
            let mut rc = ps.rcPaint;
            rc.left += 8;
            DrawTextW(
                dc,
                text.as_ptr(),
                -1,
                &mut rc,
                DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            EndPaint(hwnd, &ps);
        }
        return 0;
    }
    // SAFETY: default handling for all other messages.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn handle_hotkey(id: i32) {
    match id {
        HK_TOGGLE => send_command(TrayMenuAction::ToggleEnabled),
        HK_PAUSE => {
            if let Ok(info) =
                crate::windows_impl::Win32FocusProvider::new().active_window_verified()
            {
                *LAST_FOREGROUND_APP.lock() = Some(info.process_name);
            }
            send_command(TrayMenuAction::PauseInCurrentApp);
        }
        HK_UNDO => send_command(TrayMenuAction::UndoLastCorrectionShortcut),
        HK_SETTINGS => send_command(TrayMenuAction::OpenSettings),
        id if (HK_PICK_BASE..HK_PICK_BASE + 3).contains(&id)
            && POPUP_VISIBLE.load(Ordering::Acquire) =>
        {
            send_command(TrayMenuAction::AcceptSuggestion((id - HK_PICK_BASE) as u8));
        }
        _ => {}
    }
}

fn tray_tooltip(enabled: bool) -> &'static str {
    if enabled {
        "WinAutoCorrect: on"
    } else {
        "WinAutoCorrect: off (paused)"
    }
}

/// Loads the designed tray icon (blue tile with a check = on, grey tile with a pause mark =
/// off) from the executable's resources at the notification-area size for this display.
/// Returns `None` when the resources are missing (e.g. a test binary).
fn load_tray_icon(enabled: bool) -> Option<HICON> {
    let id = if enabled { IDI_TRAY_ON } else { IDI_TRAY_OFF };
    // SAFETY: plain metric query.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    // SAFETY: the module handle of our own exe; MAKEINTRESOURCE-style id (integer in the
    // pointer); the returned icon is owned by us and destroyed after the shell copied it.
    let icon = unsafe {
        LoadImageW(
            GetModuleHandleW(ptr::null()),
            id as usize as *const u16,
            IMAGE_ICON,
            size,
            size,
            LR_DEFAULTCOLOR,
        )
    };
    (!icon.is_null()).then_some(icon as HICON)
}

/// Fallback used only when the embedded icons are missing: a plain blue (on) or grey (off)
/// rounded square, built without any resource file.
fn make_icon(enabled: bool) -> HICON {
    const W: usize = 16;
    let (b, g, r) = if enabled {
        (0xD8u8, 0x6Cu8, 0x1Eu8)
    } else {
        (0x8Au8, 0x8Au8, 0x8Au8)
    };
    let mut xor = vec![0u8; W * W * 4];
    for y in 0..W {
        for x in 0..W {
            let (dx, dy) = ((x as f32 - 7.5).abs(), (y as f32 - 7.5).abs());
            let (cx, cy) = ((dx - 4.5).max(0.0), (dy - 4.5).max(0.0));
            if cx * cx + cy * cy <= 9.0 {
                let i = (y * W + x) * 4;
                xor[i..i + 4].copy_from_slice(&[b, g, r, 0xFF]);
            }
        }
    }
    let and_mask = [0u8; W * W / 8];
    // SAFETY: `and_mask` is a 16x16 1-bpp mask (32 bytes) and `xor` is a 16x16 32-bpp bitmap
    // (1024 bytes), exactly as `CreateIcon` requires for the given dimensions.
    let icon = unsafe {
        CreateIcon(
            ptr::null_mut(),
            W as i32,
            W as i32,
            1,
            32,
            and_mask.as_ptr(),
            xor.as_ptr(),
        )
    };
    if icon.is_null() {
        // SAFETY: loading a stock system icon needs no instance handle.
        unsafe { LoadIconW(ptr::null_mut(), IDI_APPLICATION) }
    } else {
        icon
    }
}

/// True while the notification-area icon is shown (false only while the taskbar is not
/// ready yet; the host keeps retrying every 2 s).
pub fn tray_icon_shown() -> bool {
    TRAY_SHOWN.load(Ordering::Acquire)
}

/// Resource id of the program icon embedded in `AutoCorrect.exe` (for message boxes).
pub fn app_icon_resource_id() -> u16 {
    IDI_APP
}

/// Adds or updates the tray icon. Returns true if the shell accepted it.
fn add_or_update_tray(hwnd: HWND, op: u32) -> bool {
    let enabled = SHARED
        .get()
        .is_some_and(|s| s.state.enabled.load(Ordering::Acquire));
    let icon = load_tray_icon(enabled).unwrap_or_else(|| make_icon(enabled));
    // SAFETY: all-zero is a valid initial `NOTIFYICONDATAW`.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = icon;
    for (slot, unit) in nid.szTip.iter_mut().zip(
        tray_tooltip(enabled)
            .encode_utf16()
            .chain(std::iter::once(0)),
    ) {
        *slot = unit;
    }
    // SAFETY: `nid` is fully initialised with the exact `cbSize`.
    let ok = unsafe {
        let mut ok = Shell_NotifyIconW(op, &nid) != 0;
        if !ok {
            // ADD fails if the icon is still there; MODIFY fails if it vanished. Try the other.
            let other = if op == NIM_ADD { NIM_MODIFY } else { NIM_ADD };
            ok = Shell_NotifyIconW(other, &nid) != 0;
        }
        if ok {
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            TRAY_V4.store(
                Shell_NotifyIconW(NIM_SETVERSION, &nid) != 0,
                Ordering::Release,
            );
        }
        // The shell copies the icon; release our handle (stock icons are shared and harmless).
        if !icon.is_null() {
            DestroyIcon(icon);
        }
        ok
    };
    TRAY_SHOWN.store(ok, Ordering::Release);
    ok
}

/// Shows the tray icon now, or keeps retrying every 2 s until the taskbar accepts it.
fn ensure_tray(hwnd: HWND) {
    if add_or_update_tray(hwnd, NIM_ADD) {
        // SAFETY: killing a timer that does not exist simply fails.
        unsafe {
            KillTimer(hwnd, TRAY_RETRY_TIMER_ID);
        }
    } else {
        // SAFETY: `hwnd` is this thread's window; re-arming an existing timer id replaces it.
        unsafe {
            SetTimer(hwnd, TRAY_RETRY_TIMER_ID, TRAY_RETRY_INTERVAL_MS, None);
        }
    }
}

/// Window classes of the taskbar / notification area: never treated as "the user's app".
fn is_shell_class(class: &str) -> bool {
    matches!(
        class,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "TopLevelWindowForOverflowXamlIsland"
            | "Windows.UI.Core.CoreWindow"
            | "XamlExplorerHostIslandWindow"
            | "#32768"
            | "Progman"
            | "WorkerW"
    )
}

fn remember_user_window(hwnd: HWND) {
    if hwnd.is_null() {
        return;
    }
    let host = HOST_HWND.load(Ordering::Acquire) as HWND;
    let popup = POPUP_HWND.load(Ordering::Acquire) as HWND;
    if hwnd == host || hwnd == popup {
        return;
    }
    if crate::windows_impl::window_class_name(hwnd).is_some_and(|c| is_shell_class(&c)) {
        return;
    }
    LAST_USER_HWND.store(hwnd as u64, Ordering::Release);
}

unsafe extern "system" fn foreground_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // OBJID_WINDOW == 0: the foreground window itself changed.
    if id_object == 0 {
        remember_user_window(hwnd);
    }
}

/// The application window the user was working in before they clicked the tray icon.
fn user_window_for_menu() -> HWND {
    // SAFETY: plain query.
    let fg = unsafe { GetForegroundWindow() };
    remember_user_window(fg);
    let h = LAST_USER_HWND.load(Ordering::Acquire) as HWND;
    // SAFETY: `IsWindow` accepts any value.
    if !h.is_null() && unsafe { IsWindow(h) } != 0 {
        h
    } else {
        ptr::null_mut()
    }
}

fn remove_tray(hwnd: HWND) {
    // SAFETY: all-zero is a valid initial `NOTIFYICONDATAW`.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    // SAFETY: `nid` identifies the icon added earlier by (hwnd, uID).
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn send_command(cmd: TrayMenuAction) {
    if let Some(s) = SHARED.get() {
        let _ = s.commands.send(cmd);
    }
}

/// Left click / Enter on the tray icon: the action chosen in Settings > General.
fn tray_primary_action() {
    let now = crate::windows_impl::tick_ms();
    let last = LAST_TRAY_SELECT_TICK.swap(now, Ordering::AcqRel);
    if now.saturating_sub(last) < TRAY_SELECT_DEBOUNCE_MS {
        return;
    }
    let what = SHARED
        .get()
        .map_or(0, |s| s.state.left_click.load(Ordering::Acquire));
    send_command(match what {
        1 => TrayMenuAction::ToggleEnabled,
        2 => TrayMenuAction::OpenLaboratory,
        _ => TrayMenuAction::OpenSettings,
    });
}

/// "Label<TAB>Shortcut" so Windows right-aligns the shortcut like in any native menu.
fn menu_label(label: &str, shortcut: Option<&str>) -> String {
    match shortcut
        .and_then(|t| ac_storage::shortcuts::parse_hotkey(t).ok().flatten())
        .map(|h| h.canonical())
    {
        Some(sc) => format!("{label}\t{sc}"),
        None => label.to_string(),
    }
}

/// Friendly program name for the menu: "notepad.exe" -> "Notepad".
fn friendly_app_name(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").unwrap_or(exe);
    let mut chars = stem.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => exe.to_string(),
    }
}

enum MenuEntry {
    Item {
        id: usize,
        label: String,
        checked: bool,
        enabled: bool,
    },
    Separator,
}

fn item(id: usize, label: String, checked: bool, enabled: bool) -> MenuEntry {
    MenuEntry::Item {
        id,
        label,
        checked,
        enabled,
    }
}

/// The tray right-click menu, laid out like a native Windows notification-area menu:
/// the default action in bold at the top, on/off switches with check marks and their
/// keyboard shortcuts, the windows the app can open, then Exit at the bottom.
fn show_tray_menu(hwnd: HWND, anchor: Option<POINT>) {
    let Some(shared) = SHARED.get() else {
        return;
    };
    let st = &shared.state;
    let enabled = st.enabled.load(Ordering::Acquire);
    let startup = st.start_with_windows.load(Ordering::Acquire);
    let suggestions = st.suggestions_enabled.load(Ordering::Acquire);
    let sc = st.shortcuts.lock().clone();

    // The app the user was in before clicking the taskbar (the taskbar itself is skipped).
    let user_hwnd = user_window_for_menu();
    LAST_FOREGROUND_HWND.store(user_hwnd as u64, Ordering::Release);
    let app = if user_hwnd.is_null() {
        None
    } else {
        crate::windows_impl::window_process_name(user_hwnd)
    };
    *LAST_FOREGROUND_APP.lock() = app.clone();
    let app_paused = match (&app, &st.compat) {
        (Some(a), Some(c)) => c.is_app_paused(a),
        _ => false,
    };
    let shown_name = app.as_ref().map(|a| {
        crate::windows_impl::window_app_display_name(user_hwnd)
            .unwrap_or_else(|| friendly_app_name(a))
    });
    let pause_label = match &shown_name {
        Some(n) if app_paused => format!("Paused in {n}"),
        Some(n) => format!("Pause in {n}"),
        None => "Pause in current program".to_string(),
    };

    let entries = [
        item(
            ID_SETTINGS,
            menu_label("Open Settings", Some(&sc.open_settings)),
            false,
            true,
        ),
        MenuEntry::Separator,
        item(
            ID_TOGGLE,
            menu_label("Autocorrect on", Some(&sc.toggle_enabled)),
            enabled,
            true,
        ),
        item(
            ID_PAUSE_APP,
            menu_label(&pause_label, Some(&sc.pause_current_app)),
            app_paused,
            app.is_some() && enabled,
        ),
        item(
            ID_SUGGEST,
            "Show suggestions".to_string(),
            suggestions,
            true,
        ),
        item(
            ID_UNDO,
            menu_label("Undo last correction", Some(&sc.undo_last_correction)),
            false,
            enabled,
        ),
        MenuEntry::Separator,
        item(
            ID_LAB,
            "Correction Lab and dictionaries…".to_string(),
            false,
            true,
        ),
        item(
            ID_EXPORT,
            "Import, export and backups…".to_string(),
            false,
            true,
        ),
        item(ID_DIAG, "Status…".to_string(), false, true),
        item(ID_STARTUP, "Start with Windows".to_string(), startup, true),
        item(ID_ABOUT, "About WinAutoCorrect".to_string(), false, true),
        MenuEntry::Separator,
        item(ID_EXIT, "Exit WinAutoCorrect".to_string(), false, true),
    ];

    // SAFETY: standard popup-menu sequence on the window-owning thread; the menu is destroyed,
    // and all strings are NUL-terminated and outlive their calls.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for e in &entries {
            match e {
                MenuEntry::Separator => {
                    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
                }
                MenuEntry::Item {
                    id,
                    label,
                    checked,
                    enabled,
                } => {
                    let wide = to_wide_null(&label.replace('&', "&&"));
                    let mut flags = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if !*enabled {
                        flags |= MF_GRAYED;
                    }
                    AppendMenuW(menu, flags, *id, wide.as_ptr());
                }
            }
        }
        // Bold default item = what a double click / Enter means in Windows menus.
        SetMenuDefaultItem(menu, ID_SETTINGS as u32, 0);

        let pt = anchor.unwrap_or_else(|| {
            let mut p = POINT { x: 0, y: 0 };
            GetCursorPos(&mut p);
            p
        });
        // Required so the menu closes when the user clicks elsewhere.
        SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_BOTTOMALIGN,
            pt.x,
            pt.y,
            0,
            hwnd,
            ptr::null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        match chosen as usize {
            ID_TOGGLE => send_command(TrayMenuAction::ToggleEnabled),
            ID_PAUSE_APP => send_command(TrayMenuAction::PauseInCurrentApp),
            ID_UNDO => {
                // Give the keyboard back to the window the correction was typed in.
                let prev = LAST_FOREGROUND_HWND.load(Ordering::Acquire) as HWND;
                if !prev.is_null() {
                    SetForegroundWindow(prev);
                }
                send_command(TrayMenuAction::UndoLastCorrection)
            }
            ID_SUGGEST => send_command(TrayMenuAction::ToggleSuggestions),
            ID_SETTINGS => send_command(TrayMenuAction::OpenSettings),
            ID_LAB => send_command(TrayMenuAction::OpenLaboratory),
            ID_EXPORT => send_command(TrayMenuAction::ExportConfig),
            ID_STARTUP => send_command(TrayMenuAction::ToggleStartWithWindows),
            ID_DIAG => send_command(TrayMenuAction::ShowDiagnosticsStatus),
            ID_ABOUT => send_command(TrayMenuAction::OpenAbout),
            ID_EXIT => send_command(TrayMenuAction::Exit),
            _ => {}
        }
    }
}

fn watchdog_tick() {
    let Some(idle) = ms_since_last_user_input() else {
        return;
    };
    let now = crate::windows_impl::tick_ms();
    let last = LAST_REINSTALL_TICK.load(Ordering::Relaxed);
    if idle < 1_500
        && ms_since_last_hook_event() > HOOK_SILENCE_LIMIT_MS
        && now.saturating_sub(last) > MIN_REINSTALL_SPACING_MS
        && reinstall_hooks().is_ok()
    {
        LAST_REINSTALL_TICK.store(now, Ordering::Relaxed);
        HOOK_REINSTALLS.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe extern "system" fn host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let taskbar_created = TASKBAR_CREATED.load(Ordering::Relaxed);
    if taskbar_created != 0 && msg == taskbar_created {
        // Explorer restarted: the tray icon vanished and must be re-added.
        TRAY_V4.store(false, Ordering::Release);
        ensure_tray(hwnd);
        return 0;
    }
    match msg {
        WM_TRAY => {
            let event = (lparam & 0xFFFF) as u32;
            if TRAY_V4.load(Ordering::Acquire) {
                // Version 4: the shell reports selection (click, Enter, Space) and the context
                // menu request (right click, Shift+F10, menu key) with the anchor point.
                match event {
                    WM_CONTEXTMENU => {
                        let x = (wparam & 0xFFFF) as u16 as i16 as i32;
                        let y = ((wparam >> 16) & 0xFFFF) as u16 as i16 as i32;
                        show_tray_menu(hwnd, Some(POINT { x, y }));
                    }
                    NIN_SELECT | NIN_KEYSELECT => tray_primary_action(),
                    _ => {}
                }
            } else {
                match event {
                    WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(hwnd, None),
                    WM_LBUTTONUP => tray_primary_action(),
                    _ => {}
                }
            }
            0
        }
        WM_HOST_REFRESH => {
            if !add_or_update_tray(hwnd, NIM_MODIFY) {
                ensure_tray(hwnd);
            }
            register_shortcuts(hwnd);
            0
        }
        WM_TIMER if wparam == TRAY_RETRY_TIMER_ID => {
            ensure_tray(hwnd);
            0
        }
        WM_HOTKEY => {
            handle_hotkey(wparam as i32);
            0
        }
        WM_SUGGEST_SHOW => {
            show_popup_now(hwnd);
            0
        }
        WM_SUGGEST_HIDE => {
            hide_popup_now(hwnd);
            0
        }
        WM_HOLD_RELEASE => {
            hold_on_release_message(wparam, lparam);
            0
        }
        WM_TIMER if wparam == HOLD_TIMER_ID => {
            hold_on_timer(hwnd as isize);
            0
        }
        WM_TIMER if wparam == SUGGEST_TIMER_ID => {
            hide_popup_now(hwnd);
            0
        }
        WM_TIMER if wparam == WATCHDOG_TIMER_ID => {
            watchdog_tick();
            0
        }
        WM_ENDSESSION => {
            if wparam != 0 {
                send_command(TrayMenuAction::Exit);
            }
            0
        }
        WM_HOST_STOP | WM_CLOSE => {
            // Never lose keys the user typed: send anything still held, then stop holding.
            hold_flush_all();
            set_hold_window(0);
            // SAFETY: `hwnd` is this thread's window.
            unsafe {
                KillTimer(hwnd, HOLD_TIMER_ID);
                KillTimer(hwnd, WATCHDOG_TIMER_ID);
                KillTimer(hwnd, TRAY_RETRY_TIMER_ID);
                let fg_hook = FOREGROUND_HOOK.swap(0, Ordering::AcqRel) as HWINEVENTHOOK;
                if !fg_hook.is_null() {
                    UnhookWinEvent(fg_hook);
                }
                hide_popup_now(hwnd);
                for id in [HK_TOGGLE, HK_PAUSE, HK_UNDO, HK_SETTINGS] {
                    UnregisterHotKey(hwnd, id);
                }
                crate::windows_impl::set_hook_shortcuts(&[]);
                let popup = POPUP_HWND.swap(0, Ordering::AcqRel) as HWND;
                if !popup.is_null() {
                    DestroyWindow(popup);
                }
                let font = POPUP_FONT.swap(0, Ordering::AcqRel);
                if font != 0 {
                    DeleteObject(font as _);
                }
                HOST_HWND.store(0, Ordering::Release);
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            remove_tray(hwnd);
            uninstall_hooks();
            // SAFETY: ends the message loop of this thread.
            unsafe {
                PostQuitMessage(0);
            }
            0
        }
        // SAFETY: default handling for all other messages.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
