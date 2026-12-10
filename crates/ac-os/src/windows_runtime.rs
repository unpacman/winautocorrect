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
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, KillTimer, LoadIconW,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetTimer, TrackPopupMenu, TranslateMessage, HICON, IDI_APPLICATION, MF_CHECKED, MF_SEPARATOR,
    MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE,
    WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP, WM_TIMER,
    WNDCLASSW,
};

use crate::pipeline::InputQueueProducer;
use crate::traits::WindowFocusProvider;
use crate::traits::{OsError, OsResult, TrayMenuAction};
use crate::windows_impl::{
    install_hooks, ms_since_last_hook_event, ms_since_last_user_input, reinstall_hooks,
    to_wide_null, uninstall_hooks,
};

const WM_TRAY: u32 = WM_APP + 1;
const WM_HOST_STOP: u32 = WM_APP + 2;
const WM_HOST_REFRESH: u32 = WM_APP + 3;

const TRAY_ICON_ID: u32 = 1;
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

/// Live state mirrored into the tray menu (checkmarks / tooltip). The app updates these and
/// calls [`PlatformHost::refresh`].
#[derive(Clone)]
pub struct TrayState {
    pub enabled: Arc<AtomicBool>,
    pub start_with_windows: Arc<AtomicBool>,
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
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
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
    add_or_update_tray(hwnd, NIM_ADD);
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

fn tray_tooltip(enabled: bool) -> &'static str {
    if enabled {
        "WinAutoCorrect: ON"
    } else {
        "WinAutoCorrect: paused"
    }
}

/// Builds a small solid-colour 16x16 icon (green = on, grey = paused) without any resource file.
fn make_icon(enabled: bool) -> HICON {
    const W: usize = 16;
    let (b, g, r) = if enabled {
        (0x50u8, 0xA8u8, 0x2Eu8)
    } else {
        (0x8Au8, 0x8Au8, 0x8Au8)
    };
    let mut xor = vec![0u8; W * W * 4];
    for y in 0..W {
        for x in 0..W {
            let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
            if dx * dx + dy * dy <= 7.2 * 7.2 {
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

fn add_or_update_tray(hwnd: HWND, op: u32) {
    let enabled = SHARED
        .get()
        .is_some_and(|s| s.state.enabled.load(Ordering::Acquire));
    let icon = make_icon(enabled);
    // SAFETY: all-zero is a valid initial `NOTIFYICONDATAW`.
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ICON_ID;
    nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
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
    unsafe {
        Shell_NotifyIconW(op, &nid);
        // The shell copies the icon; release our handle (stock icons are shared and harmless to skip).
        if !icon.is_null() {
            DestroyIcon(icon);
        }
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

fn show_tray_menu(hwnd: HWND) {
    let (enabled, startup) = SHARED.get().map_or((false, false), |s| {
        (
            s.state.enabled.load(Ordering::Acquire),
            s.state.start_with_windows.load(Ordering::Acquire),
        )
    });
    // Capture the user's app BEFORE the menu steals the foreground.
    if let Ok(info) = crate::windows_impl::Win32FocusProvider::new().active_window_verified() {
        *LAST_FOREGROUND_APP.lock() = Some(info.process_name);
    }
    let items: [(usize, &str, bool); 8] = [
        (ID_TOGGLE, "Autocorrect enabled", enabled),
        (ID_PAUSE_APP, "Pause / resume in current app", false),
        (ID_UNDO, "Undo last correction", false),
        (ID_SETTINGS, "Open Settings…", false),
        (ID_LAB, "Dictionary && Correction Lab…", false),
        (ID_EXPORT, "Import / Export…", false),
        (ID_STARTUP, "Start with Windows", startup),
        (ID_DIAG, "Diagnostics status…", false),
    ];
    // SAFETY: standard popup-menu sequence on the window-owning thread; every created menu is
    // destroyed, and all strings are NUL-terminated and outlive their calls.
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        for (i, (id, label, checked)) in items.iter().enumerate() {
            let wide = to_wide_null(label);
            if i == 3 {
                AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
            }
            AppendMenuW(
                menu,
                MF_STRING | if *checked { MF_CHECKED } else { 0 },
                *id,
                wide.as_ptr(),
            );
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
        let exit = to_wide_null("Exit");
        AppendMenuW(menu, MF_STRING, ID_EXIT, exit.as_ptr());

        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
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
            ID_UNDO => send_command(TrayMenuAction::UndoLastCorrection),
            ID_SETTINGS => send_command(TrayMenuAction::OpenSettings),
            ID_LAB => send_command(TrayMenuAction::OpenLaboratory),
            ID_EXPORT => send_command(TrayMenuAction::ExportConfig),
            ID_STARTUP => send_command(TrayMenuAction::ToggleStartWithWindows),
            ID_DIAG => send_command(TrayMenuAction::ShowDiagnosticsStatus),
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
        add_or_update_tray(hwnd, NIM_ADD);
        return 0;
    }
    match msg {
        WM_TRAY => {
            match (lparam & 0xFFFF) as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => show_tray_menu(hwnd),
                WM_LBUTTONDBLCLK => send_command(TrayMenuAction::OpenSettings),
                _ => {}
            }
            0
        }
        WM_HOST_REFRESH => {
            add_or_update_tray(hwnd, NIM_MODIFY);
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
            // SAFETY: `hwnd` is this thread's window.
            unsafe {
                KillTimer(hwnd, WATCHDOG_TIMER_ID);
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
