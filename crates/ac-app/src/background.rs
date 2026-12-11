//! Windows background mode: system-wide autocorrect (keyboard hook + pipeline worker + tray).
//!
//! STATUS: compiled and clippy-checked for `x86_64-pc-windows-gnu` only; NOT yet run on a real
//! Windows 10/11 desktop. See `docs/WINDOWS_TEST_CHECKLIST.md`.
//!
//! Threads: main (tray command loop) | `ac-platform-host` (hidden window, tray, LL hooks,
//! message loop) | `ac-pipeline-worker` (owns the `InputPipeline`).
//! Settings run as a separate short-lived process so closing them frees all UI memory.

use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, RecvTimeoutError, Sender};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_SYSTEM_AWARE;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxIndirectW, MessageBoxW, MB_ICONERROR, MB_OK, MB_USERICON, MSGBOXPARAMSW,
};

use ac_os::traits::{StartupRegistrar, TrayMenuAction};
use ac_os::windows_impl::{
    tick_ms, Win32ClipboardGuard, Win32FocusProvider, Win32SendInputInjector, Win32StartupRegistrar,
};
use ac_os::windows_runtime::{
    hide_suggestions, hook_reinstall_count, last_foreground_app, shortcut_problems,
    show_suggestions, PlatformHost, TrayState,
};
use ac_os::{
    run_pipeline_worker, InputPipeline, ManualUndoSource, WorkerCommand, DEFAULT_QUEUE_CAPACITY,
    MAX_SUGGESTIONS,
};
use ac_service::AppService;

const DETACHED_PROCESS: u32 = 0x0000_0008;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Result of the console-detach step.
pub enum DetachOutcome {
    /// Keep running in this process.
    Continue,
    /// A detached copy was started (or failed); this process should exit with the code.
    Exit(u8),
}

/// Console-subsystem exes get a console window when launched from Explorer/Run. Background
/// mode must not keep one: if we are the console's only process, release it; if the console is
/// shared with a shell, start a detached copy so the shell prompt returns, and exit.
pub fn detach_from_console(args: &[String]) -> DetachOutcome {
    let mut pids = [0u32; 2];
    // SAFETY: `pids` is a valid buffer of the length passed.
    let count = unsafe { GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) };
    match count {
        0 => DetachOutcome::Continue,
        1 => {
            // SAFETY: releasing our (exclusive) console has no preconditions.
            unsafe {
                FreeConsole();
            }
            DetachOutcome::Continue
        }
        _ => {
            let Ok(exe) = std::env::current_exe() else {
                return DetachOutcome::Continue;
            };
            match Command::new(exe)
                .args(args)
                .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(_) => DetachOutcome::Exit(0),
                Err(e) => {
                    eprintln!("Could not start the background process: {e}");
                    DetachOutcome::Exit(1)
                }
            }
        }
    }
}

fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Returns `false` if another background instance already owns this portable root.
fn acquire_single_instance(root: &Path) -> bool {
    let key = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let name = format!(
        "Local\\WinAutoCorrect-{:016x}",
        fnv1a(&key.to_string_lossy())
    );
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: valid NUL-terminated name; the handle is intentionally kept for the process lifetime.
    unsafe {
        let handle = CreateMutexW(ptr::null(), 0, wide.as_ptr());
        !handle.is_null() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Starts the Settings window as its own process (no console window). Returns the child.
pub fn spawn_settings(root: &Path, section: Option<&str>) -> std::io::Result<Child> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("--portable-root").arg(root).arg("settings");
    if let Some(s) = section {
        cmd.args(["--section", s]);
    }
    cmd.creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

/// Modal error box for a failed Settings launch. The Settings process is started by the tray with
/// stdio detached, so without this a failure (for example no OpenGL 2.0 under Remote Desktop or in
/// a VM) looked like "nothing happens".
pub fn show_error_blocking(title: &str, body: &str) {
    let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let b: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: valid NUL-terminated strings that outlive the blocking call.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            b.as_ptr(),
            t.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn message_box(title: &str, body: String) {
    let t: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let b: Vec<u16> = body.encode_utf16().chain(std::iter::once(0)).collect();
    std::thread::spawn(move || {
        // SAFETY: all-zero is a valid MSGBOXPARAMSW; strings outlive the blocking call; the icon
        // is the program icon embedded in this exe (resource id from the tray host).
        unsafe {
            let mut p: MSGBOXPARAMSW = std::mem::zeroed();
            p.cbSize = std::mem::size_of::<MSGBOXPARAMSW>() as u32;
            p.hInstance = GetModuleHandleW(ptr::null());
            p.lpszText = b.as_ptr();
            p.lpszCaption = t.as_ptr();
            p.dwStyle = MB_OK | MB_USERICON;
            p.lpszIcon = ac_os::windows_runtime::app_icon_resource_id() as usize as *const u16;
            MessageBoxIndirectW(&p);
        }
    });
}

/// Makes this (background) process system-DPI aware. Looked up at run time so the exe still
/// starts on Windows builds older than 1607, where the function does not exist.
fn set_system_dpi_aware() {
    let user32: Vec<u16> = "user32.dll"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: user32 is always loaded in a GUI process; the looked-up symbol has the documented
    // signature `BOOL SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT)`; called before this
    // process creates any window.
    unsafe {
        let module = GetModuleHandleW(user32.as_ptr());
        if module.is_null() {
            return;
        }
        if let Some(f) = GetProcAddress(module, c"SetProcessDpiAwarenessContext".as_ptr().cast()) {
            let f: unsafe extern "system" fn(
                windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT,
            ) -> i32 = std::mem::transmute(f);
            f(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
        }
    }
}

/// Runs background mode until the user chooses Exit. Returns the process exit code.
pub fn run(service: Arc<AppService>) -> u8 {
    // Crisp tray icon, status box and suggestions popup on scaled displays (125 %, 150 %...).
    // System-aware (not per-monitor) keeps caret and popup coordinates in one consistent space.
    set_system_dpi_aware();
    let root = service.paths.root.clone();
    if !acquire_single_instance(&root) {
        // Already running: just bring up Settings so a second launch is useful.
        let _ = spawn_settings(&root, None);
        return 0;
    }
    // The test-mode build (feature test-mode, used only with tools/typing-sim on its own branch) must
    // never repoint the "start with Windows" entry at itself.
    #[cfg(not(feature = "test-mode"))]
    if let Ok(exe) = std::env::current_exe() {
        let registrar = Win32StartupRegistrar;
        let _ = service.check_and_repair_startup(&registrar, &exe);
    }

    let focus = Arc::new(Win32FocusProvider::new());
    let (producer, pipeline) = InputPipeline::create(
        DEFAULT_QUEUE_CAPACITY,
        Arc::clone(&service.engine),
        Arc::clone(&service.config),
        Arc::clone(&service.compat),
        focus,
        Arc::new(Win32SendInputInjector),
        Arc::new(Win32ClipboardGuard),
    );

    let (enabled0, startup0, ahk0, suggest0, shortcuts0) = {
        let c = service.config.read();
        (
            c.general.enabled,
            c.startup.start_with_windows,
            c.integrations.ahk_enabled,
            c.engine.suggestions_enabled,
            c.shortcuts.clone(),
        )
    };
    let left_click = Arc::new(std::sync::atomic::AtomicU8::new(left_click_code(
        service.config.read().general.tray_left_click,
    )));
    let enabled = Arc::new(AtomicBool::new(enabled0));
    let startup = Arc::new(AtomicBool::new(startup0));
    let suggestions = Arc::new(AtomicBool::new(suggest0));
    let shortcuts = Arc::new(parking_lot::Mutex::new(shortcuts0));
    // Bumped whenever settings that the tray/shortcuts show change, so the host refreshes.
    let host_generation = Arc::new(AtomicU64::new(0));
    // Optional AutoHotkey channel: only this flag exists while the setting is off.
    let ahk_wanted = Arc::new(AtomicBool::new(ahk0));

    let (menu_tx, menu_rx) = unbounded::<TrayMenuAction>();
    let host = match PlatformHost::start(
        producer.clone(),
        menu_tx,
        TrayState {
            enabled: Arc::clone(&enabled),
            start_with_windows: Arc::clone(&startup),
            suggestions_enabled: Arc::clone(&suggestions),
            shortcuts: Arc::clone(&shortcuts),
            left_click: Arc::clone(&left_click),
            compat: Some(Arc::clone(&service.compat)),
        },
    ) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("Fatal: cannot start keyboard hook / tray: {e}");
            service.shutdown();
            return 3;
        }
    };

    let (worker_tx, worker_rx) = unbounded::<WorkerCommand>();
    let worker = {
        let svc = Arc::clone(&service);
        let svc_outcomes = Arc::clone(&service);
        let prod = producer.clone();
        let en = Arc::clone(&enabled);
        let su = Arc::clone(&startup);
        let sg = Arc::clone(&suggestions);
        let sc = Arc::clone(&shortcuts);
        let gen = Arc::clone(&host_generation);
        let lc = Arc::clone(&left_click);
        let ahk_w = Arc::clone(&ahk_wanted);
        std::thread::Builder::new()
            .name("ac-pipeline-worker".into())
            .spawn(move || {
                run_pipeline_worker(
                    pipeline,
                    worker_rx,
                    tick_ms,
                    move || {
                        // Resource governor (RAM mode / scale-down): throttled to every 5 s.
                        let _ = svc.resource_tick_throttled();
                        // Pick up edits made by the Settings window / CLI (other processes).
                        if svc.reload_from_disk_if_changed() {
                            let c = svc.config.read();
                            prod.set_enabled(c.general.enabled);
                            en.store(c.general.enabled, Ordering::Release);
                            su.store(c.startup.start_with_windows, Ordering::Release);
                            ahk_w.store(c.integrations.ahk_enabled, Ordering::Release);
                            sg.store(c.engine.suggestions_enabled, Ordering::Release);
                            lc.store(
                                left_click_code(c.general.tray_left_click),
                                Ordering::Release,
                            );
                            let mut cur = sc.lock();
                            if *cur != c.shortcuts {
                                *cur = c.shortcuts.clone();
                                gen.fetch_add(1, Ordering::AcqRel);
                            }
                        }
                    },
                    {
                        let svc2 = svc_outcomes;
                        move |o| {
                            #[cfg(feature = "ci-inject")]
                            ci_trace(&svc2.paths.root, o);
                            match o {
                                ac_os::PipelineEventOutcome::Suggested(d) => {
                                    let words: Vec<String> = d
                                        .candidates
                                        .iter()
                                        .map(|c| c.replacement.clone())
                                        .filter(|c| !c.is_empty() && *c != d.original)
                                        .take(MAX_SUGGESTIONS)
                                        .collect();
                                    show_suggestions(&words);
                                }
                                _ => hide_suggestions(),
                            }
                            match o {
                                ac_os::PipelineEventOutcome::AutoCorrected { .. }
                                | ac_os::PipelineEventOutcome::SuggestionAccepted { .. } => {
                                    svc2.record_correction_applied()
                                }
                                ac_os::PipelineEventOutcome::Undone {
                                    restored_original, ..
                                } => {
                                    let _ = svc2.record_correction_undone(restored_original);
                                }
                                _ => {}
                            }
                        }
                    },
                );
            })
    };
    let worker = match worker {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Fatal: cannot start pipeline worker: {e}");
            host.stop();
            service.shutdown();
            return 3;
        }
    };

    let mut settings_child: Option<Child> = None;
    let mut drawn = (enabled0, startup0, suggest0, 0u64);
    // The Run-key entry must follow the setting no matter where it was changed (Settings
    // window, first-run prompt, CLI, import): those only write settings.json.
    let mut registered_startup: Option<bool> = None;
    let mut ahk: Option<AhkChannel> = None;
    let mut ahk_retry_at = Instant::now();
    loop {
        reconcile_ahk(&ahk_wanted, &mut ahk, &mut ahk_retry_at, &service);
        let next = match &ahk {
            // Setting off (the default): exactly the loop this app always had.
            None => menu_rx.recv_timeout(Duration::from_millis(500)),
            Some(ch) => crossbeam_channel::select! {
                recv(menu_rx) -> m => m.map_err(|_| RecvTimeoutError::Disconnected),
                recv(ch.jobs) -> job => {
                    if let Ok((req, reply)) = job {
                        let (resp, quit) = handle_remote(
                            req,
                            &service,
                            &producer,
                            &enabled,
                            &worker_tx,
                            &root,
                            &mut settings_child,
                        );
                        let _ = reply.send(resp);
                        if quit {
                            break;
                        }
                    }
                    Err(RecvTimeoutError::Timeout)
                },
                default(Duration::from_millis(500)) => Err(RecvTimeoutError::Timeout),
            },
        };
        match next {
            Ok(TrayMenuAction::Exit) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(action) => handle_action(
                action,
                &service,
                &producer,
                &enabled,
                &startup,
                &suggestions,
                &worker_tx,
                &root,
                &mut settings_child,
            ),
            Err(RecvTimeoutError::Timeout) => {}
        }
        let now = (
            enabled.load(Ordering::Acquire),
            startup.load(Ordering::Acquire),
            suggestions.load(Ordering::Acquire),
            host_generation.load(Ordering::Acquire),
        );
        if now != drawn {
            drawn = now;
            host.refresh();
        }
        sync_startup_registration(now.1, &mut registered_startup);
    }

    // Full teardown: close the optional AHK pipe, stop accepting input, remove tray + hooks,
    // stop worker, release service.
    drop(ahk.take());
    producer.set_enabled(false);
    host.stop();
    let _ = worker_tx.send(WorkerCommand::Stop);
    let _ = worker.join();
    service.shutdown();
    0
}

#[allow(clippy::too_many_arguments)]
fn handle_action(
    action: TrayMenuAction,
    service: &Arc<AppService>,
    producer: &ac_os::InputQueueProducer,
    enabled: &Arc<AtomicBool>,
    startup: &Arc<AtomicBool>,
    suggestions: &Arc<AtomicBool>,
    worker_tx: &crossbeam_channel::Sender<WorkerCommand>,
    root: &Path,
    settings_child: &mut Option<Child>,
) {
    let open_settings =
        |section: Option<&str>, child: &mut Option<Child>| open_settings_once(root, section, child);
    match action {
        TrayMenuAction::ToggleEnabled => {
            let new = !enabled.load(Ordering::Acquire);
            if service.set_enabled(new).is_ok() {
                producer.set_enabled(new);
                enabled.store(new, Ordering::Release);
            }
        }
        TrayMenuAction::PauseInCurrentApp => {
            if let Some(app) = last_foreground_app() {
                service.compat.toggle_pause_app(&app);
            }
        }
        TrayMenuAction::UndoLastCorrection => {
            let _ = worker_tx.send(WorkerCommand::UndoLast(ManualUndoSource::TrayMenu));
        }
        TrayMenuAction::UndoLastCorrectionShortcut => {
            let _ = worker_tx.send(WorkerCommand::UndoLast(ManualUndoSource::Shortcut));
        }
        TrayMenuAction::AcceptSuggestion(i) => {
            let _ = worker_tx.send(WorkerCommand::AcceptSuggestion(i));
            hide_suggestions();
        }
        TrayMenuAction::ToggleSuggestions => {
            let new = !suggestions.load(Ordering::Acquire);
            if service.set_suggestions_enabled(new).is_ok() {
                suggestions.store(new, Ordering::Release);
                if !new {
                    hide_suggestions();
                }
            }
        }
        TrayMenuAction::OpenSettings => open_settings(None, settings_child),
        TrayMenuAction::OpenLaboratory | TrayMenuAction::OpenDictionaryManager => {
            open_settings(Some("dictionary"), settings_child)
        }
        TrayMenuAction::ExportConfig => open_settings(Some("import-export"), settings_child),
        TrayMenuAction::OpenAbout => open_settings(Some("about"), settings_child),
        TrayMenuAction::ToggleStartWithWindows => {
            let new = !startup.load(Ordering::Acquire);
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            let registrar = Win32StartupRegistrar;
            let reg = if new {
                registrar.enable(&exe)
            } else {
                registrar.disable()
            };
            if reg.is_ok() {
                let mut cfg = service.config.read().clone();
                cfg.startup.start_with_windows = new;
                if service.apply_config(cfg).is_ok() {
                    startup.store(new, Ordering::Release);
                }
            }
        }
        TrayMenuAction::ShowDiagnosticsStatus => {
            let st = service.status();
            message_box(
                "WinAutoCorrect status",
                format!(
                    "Autocorrect: {}\nSuggestions popup: {}\nDictionaries on: {}\nDictionaries off: {}\nYour words/rules/exceptions: {}/{}/{}\nShortcuts in use by another program: {}\nDropped input events: {}\nHook re-installs: {}",
                    if st.enabled { "ON" } else { "paused" },
                    if st.suggestions_enabled { "on" } else { "off" },
                    st.packs_on.join(", "),
                    if st.packs_off.is_empty() { "none".to_string() } else { st.packs_off.join(", ") },
                    st.user_words_count,
                    st.user_rules_count,
                    st.user_exceptions_count,
                    {
                        let p = shortcut_problems();
                        if p.is_empty() { "none".to_string() } else { p.join(", ") }
                    },
                    producer.dropped_count(),
                    hook_reinstall_count(),
                ),
            );
        }
        TrayMenuAction::Exit => {}
    }
}

fn left_click_code(a: ac_storage::TrayLeftClickAction) -> u8 {
    match a {
        ac_storage::TrayLeftClickAction::OpenSettings => 0,
        ac_storage::TrayLeftClickAction::ToggleEnabled => 1,
        ac_storage::TrayLeftClickAction::OpenLaboratory => 2,
    }
}

/// Creates or removes the per-user Run entry when it disagrees with the setting.
/// `registered` caches the last known registry state (`None` = not checked yet).
fn sync_startup_registration(wanted: bool, registered: &mut Option<bool>) {
    if cfg!(feature = "test-mode") {
        return; // test-mode build: never touch the "start with Windows" entry
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let registrar = Win32StartupRegistrar;
    if registered.is_none() {
        *registered = registrar.inspect(&exe).ok().map(|st| match st {
            ac_os::traits::StartupStatus::Disabled => false,
            ac_os::traits::StartupStatus::EnabledCurrentPath(_) => true,
            // Entry left behind by a moved folder: repair it, or remove it if unwanted.
            ac_os::traits::StartupStatus::EnabledStalePath { .. } => !wanted,
        });
    }
    if *registered == Some(wanted) {
        return;
    }
    let res = if wanted {
        registrar.enable(&exe)
    } else {
        registrar.disable()
    };
    if res.is_ok() {
        *registered = Some(wanted);
    }
}

/// Opens Settings unless a Settings window started by this instance is still open.
fn open_settings_once(root: &Path, section: Option<&str>, child: &mut Option<Child>) {
    if let Some(c) = child.as_mut() {
        if matches!(c.try_wait(), Ok(None)) {
            return; // a Settings window is already open
        }
    }
    *child = spawn_settings(root, section).ok();
}

/// A request from the AHK pipe thread plus the slot for its reply. Requests are executed here,
/// on the tray loop, one at a time, exactly like tray menu clicks (no new shared-state races).
type RemoteJob = (ac_ahk::Request, Sender<ac_ahk::Response>);

/// The running AutoHotkey channel. Dropping it stops the pipe thread and closes the pipe.
struct AhkChannel {
    jobs: Receiver<RemoteJob>,
    _server: ac_ahk::PipeServer,
}

/// Starts or stops the AHK channel to match the setting. A failed start (pipe name taken, for
/// example by a second portable copy in the same session) is retried at most every 30 s.
fn reconcile_ahk(
    wanted: &AtomicBool,
    ahk: &mut Option<AhkChannel>,
    retry_at: &mut Instant,
    service: &AppService,
) {
    use ac_storage::{DiagnosticCategory, DiagnosticSeverity};
    let want = wanted.load(Ordering::Acquire);
    if !want {
        if ahk.take().is_some() {
            service.diagnostics.lock().record(
                DiagnosticSeverity::Info,
                DiagnosticCategory::Lifecycle,
                "AHK_STOPPED",
                "AutoHotkey integration switched off; pipe closed.",
            );
        }
        return;
    }
    if ahk.is_some() || Instant::now() < *retry_at {
        return;
    }
    let (tx, rx) = crossbeam_channel::bounded::<RemoteJob>(8);
    let started = ac_ahk::PipeServer::start(move |req| {
        let (rtx, rrx) = crossbeam_channel::bounded(1);
        if tx.send_timeout((req, rtx), Duration::from_secs(1)).is_err() {
            return ac_ahk::Response::err(ac_ahk::protocol::code::FAILED, "busy");
        }
        rrx.recv_timeout(Duration::from_secs(2))
            .unwrap_or_else(|_| ac_ahk::Response::err(ac_ahk::protocol::code::FAILED, "no answer"))
    });
    match started {
        Ok(server) => {
            *ahk = Some(AhkChannel {
                jobs: rx,
                _server: server,
            });
            service.diagnostics.lock().record(
                DiagnosticSeverity::Info,
                DiagnosticCategory::Lifecycle,
                "AHK_STARTED",
                "AutoHotkey integration on; local pipe open for the current user.",
            );
        }
        Err(_) => {
            *retry_at = Instant::now() + Duration::from_secs(30);
            service.diagnostics.lock().record(
                DiagnosticSeverity::Warn,
                DiagnosticCategory::Lifecycle,
                "AHK_START_FAILED",
                "AutoHotkey pipe could not be created (name in use by another instance?); retrying in 30 s.",
            );
        }
    }
}

/// Executable name of the app in the foreground right now. (An AHK hotkey keeps the user's app
/// in the foreground, unlike the tray menu, which records it before opening.) Deliberately not
/// the full focus probe: that starts UI Automation/COM threads on the calling thread for good.
fn focused_app() -> Option<String> {
    ac_os::windows_impl::foreground_process_name().filter(|n| !n.is_empty())
}

/// Executes one AHK request. Returns the reply and whether the app should exit.
fn handle_remote(
    req: ac_ahk::Request,
    service: &Arc<AppService>,
    producer: &ac_os::InputQueueProducer,
    enabled: &Arc<AtomicBool>,
    worker_tx: &crossbeam_channel::Sender<WorkerCommand>,
    root: &Path,
    settings_child: &mut Option<Child>,
) -> (ac_ahk::Response, bool) {
    use ac_ahk::protocol::code;
    use ac_ahk::{Request as R, Response};
    let set_enabled = |on: bool| -> Response {
        match service.set_enabled(on) {
            Ok(()) => {
                producer.set_enabled(on);
                enabled.store(on, Ordering::Release);
                Response::ok().with("enabled", u8::from(on))
            }
            Err(_) => Response::err(code::FAILED, "could not save the setting"),
        }
    };
    let resp = match req {
        R::Ping => Response::ok().with("app", "WinAutoCorrect"),
        R::Version => Response::ok()
            .with("version", env!("CARGO_PKG_VERSION"))
            .with("protocol", ac_ahk::PROTOCOL_VERSION),
        R::Status => {
            let st = service.status();
            let app = focused_app();
            let paused = app
                .as_deref()
                .map(|a| service.compat.is_app_paused(a))
                .unwrap_or(false);
            Response::ok()
                .with("enabled", u8::from(enabled.load(Ordering::Acquire)))
                .with("suggestions", u8::from(st.suggestions_enabled))
                .with("app_paused", u8::from(paused))
                .with(
                    "tray_icon",
                    u8::from(ac_os::windows_runtime::tray_icon_shown()),
                )
                .with("packs_on", st.packs_on.len())
                .with("packs_off", st.packs_off.len())
                .with("version", env!("CARGO_PKG_VERSION"))
        }
        R::Enable => set_enabled(true),
        R::Disable => set_enabled(false),
        R::Toggle => set_enabled(!enabled.load(Ordering::Acquire)),
        R::Undo => {
            if worker_tx
                .send(WorkerCommand::UndoLast(ManualUndoSource::Shortcut))
                .is_ok()
            {
                Response::ok().with("undo", "requested")
            } else {
                Response::err(code::FAILED, "worker not running")
            }
        }
        R::PauseApp => match focused_app() {
            Some(app) => {
                let paused = service.compat.toggle_pause_app(&app);
                Response::ok()
                    .with("app_paused", u8::from(paused))
                    .with("app", &app)
            }
            None => Response::err(code::FAILED, "no foreground app"),
        },
        R::Settings(section) => {
            if let Some(s) = section.as_deref() {
                if ac_gui::model::SettingsSection::from_cli_name(s).is_none() {
                    return (
                        Response::err(code::USAGE, "unknown settings section"),
                        false,
                    );
                }
            }
            open_settings_once(root, section.as_deref(), settings_child);
            Response::ok().with("settings", "opened")
        }
        R::Quit => return (Response::ok().with("quit", 1), true),
    };
    (resp, false)
}

/// CI-only outcome trace (variant names and skip reasons, never typed text) used to debug the
/// live Windows test. Compiled only with `--features ci-inject`.
#[cfg(feature = "ci-inject")]
fn ci_trace(root: &Path, o: &ac_os::PipelineEventOutcome) {
    use ac_os::PipelineEventOutcome as O;
    use std::io::Write;
    let line = match o {
        O::Buffered => "Buffered".to_string(),
        O::ResetBuffer => "ResetBuffer".to_string(),
        O::SkippedDisabledOrCompat(r) => format!("Skipped: {r}"),
        O::NoChange(d) => format!("NoChange: {:?}", d.kind),
        O::Suggested(_) => "Suggested".to_string(),
        O::SuggestionAccepted { .. } => "SuggestionAccepted".to_string(),
        O::AutoCorrected { .. } => "AutoCorrected".to_string(),
        O::ReplacementAborted(r) => format!("ReplacementAborted: {r}"),
        O::Undone { .. } => "Undone".to_string(),
    };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join("ci_trace.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}
