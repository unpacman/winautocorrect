//! Windows side: pick the target box, type into it with real key events, read it back.

use crate::gen::{Key, Plan};
use crate::{Details, Opts, TargetInfo};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GlobalFree, HWND};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::Console::GetConsoleWindow;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, MapVirtualKeyExW, SendInput, VkKeyScanExW, INPUT, INPUT_0,
    INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    MAPVK_VK_TO_VSC,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo,
    GetWindowTextW, GetWindowThreadProcessId, SendMessageTimeoutW, GUITHREADINFO, HWND_MESSAGE,
    SMTO_ABORTIFHUNG, WM_GETTEXT, WM_GETTEXTLENGTH,
};

/// Must match `CI_INJECT_TAG` in crates/ac-os/src/traits.rs: the test-mode WinAutoCorrect build
/// (`--features ci-inject`) treats injected keys carrying this marker as real typing.
const TEST_TAG: usize = 0xC1_1E57;
const VK_BACK: u16 = 0x08;
const VK_RETURN: u16 = 0x0D;
const VK_SHIFT: u16 = 0x10;
const VK_CONTROL: u16 = 0x11;
const VK_MENU: u16 = 0x12;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_END: u16 = 0x23;
const CF_UNICODETEXT: u32 = 13;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn local_stamp() -> String {
    // SAFETY: plain out-parameter call.
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

fn class_of(h: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: buffer and its length are valid.
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn title_of(h: HWND) -> String {
    let mut buf = [0u16; 512];
    // SAFETY: buffer and its length are valid.
    let n = unsafe { GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn process_of(h: HWND) -> (u32, u32, String) {
    let mut pid = 0u32;
    // SAFETY: valid out pointer.
    let tid = unsafe { GetWindowThreadProcessId(h, &mut pid) };
    let mut name = String::new();
    // SAFETY: handle checked before use and closed after.
    unsafe {
        let ph = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !ph.is_null() {
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) != 0 {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                name = full.rsplit('\\').next().unwrap_or("").to_string();
            }
            CloseHandle(ph);
        }
    }
    (tid, pid, name)
}

fn focus_of(thread: u32) -> HWND {
    // SAFETY: cbSize set as required.
    unsafe {
        let mut g: GUITHREADINFO = std::mem::zeroed();
        g.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(thread, &mut g) != 0 {
            g.hwndFocus
        } else {
            std::ptr::null_mut()
        }
    }
}

fn esc_down() -> bool {
    // SAFETY: no preconditions.
    unsafe { (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 }
}

struct Target {
    hwnd: HWND,
    focus: HWND,
    thread: u32,
    pid: u32,
    info: TargetInfo,
}

/// Windows where random keys (and Enter) could do harm or make no sense.
fn refuse_reason(info: &TargetInfo) -> Option<&'static str> {
    let p = info.process.to_ascii_lowercase();
    let c = info.window_class.as_str();
    if [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "windowsterminal.exe",
        "conhost.exe",
        "openconsole.exe",
        "wt.exe",
        "bash.exe",
        "mintty.exe",
    ]
    .contains(&p.as_str())
        || c == "ConsoleWindowClass"
        || c == "CASCADIA_HOSTING_WINDOW_CLASS"
    {
        return Some("a command window (Enter would run commands)");
    }
    if p == "explorer.exe" {
        return Some("File Explorer or the desktop (keys would open or rename files)");
    }
    if p == "typing-sim.exe" {
        return Some("this tool's own window");
    }
    None
}

fn pick_target(o: &Opts) -> Result<Target, String> {
    // SAFETY: no preconditions.
    let own_console = unsafe { GetConsoleWindow() };
    println!();
    println!("Now click into the text box where it should type (Notepad is best).");
    println!("Do not touch the keyboard or mouse while it types. Press Esc to stop at any time.");
    let mut left = o.countdown as i64;
    let mut extra_wait = 60i64;
    loop {
        if left > 0 {
            print!("\rTyping starts in {left:>2} s ...   ");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            std::thread::sleep(Duration::from_secs(1));
            left -= 1;
            if esc_down() {
                return Err("Esc pressed before typing started".into());
            }
            continue;
        }
        // SAFETY: no preconditions.
        let fg = unsafe { GetForegroundWindow() };
        let (thread, pid, process) = process_of(fg);
        let info = TargetInfo {
            process,
            title: title_of(fg),
            window_class: class_of(fg),
            focus_class: class_of(focus_of(thread)),
        };
        let why = if fg.is_null() {
            Some("no window")
        } else if fg == own_console {
            Some("this tool's own window")
        } else {
            refuse_reason(&info)
        };
        match why {
            None => {
                println!(
                    "\rTyping into: {} ({}).  Esc = stop.            ",
                    info.title, info.process
                );
                return Ok(Target {
                    hwnd: fg,
                    focus: focus_of(thread),
                    thread,
                    pid,
                    info,
                });
            }
            Some(w) => {
                if extra_wait <= 0 {
                    return Err(format!(
                        "no suitable text box was chosen (last window: {w})"
                    ));
                }
                if extra_wait % 5 == 0 {
                    println!("\rThe active window is {w}. Click into a text box (waiting {extra_wait} s more).");
                }
                extra_wait -= 1;
                std::thread::sleep(Duration::from_secs(1));
                if esc_down() {
                    return Err("Esc pressed before typing started".into());
                }
            }
        }
    }
}

fn send(vk: u16, scan: u16, flags: u32, tag: usize) -> bool {
    let inp = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: tag,
            },
        },
    };
    // SAFETY: one valid INPUT.
    unsafe { SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32) == 1 }
}

#[derive(Clone, Copy)]
struct Ev {
    at: f64,
    seq: usize,
    vk: u16,
    unicode: u16,
    up: bool,
    step: Option<usize>,
}

/// Turns the plan into timed key-down/key-up events: keys are held 40-190 ms and the next key
/// may go down before the previous one comes up (rollover), like real fast typing. Shift (and
/// Ctrl+Alt for AltGr layouts) wraps capitals and symbols, without rollover across the chord.
fn schedule(plan: &Plan, layout: isize, unicode_fallback: &mut usize) -> Vec<Ev> {
    let mut evs = Vec::new();
    let mut seq = 0;
    let mut push =
        |evs: &mut Vec<Ev>, at: f64, vk: u16, unicode: u16, up: bool, step: Option<usize>| {
            evs.push(Ev {
                at,
                seq,
                vk,
                unicode,
                up,
                step,
            });
            seq += 1;
        };
    let mut t = 300.0;
    let mut last_up = std::collections::HashMap::<u16, f64>::new();
    let mut chord_free = 0.0f64;
    for (i, st) in plan.steps.iter().enumerate() {
        t += st.gap_ms;
        let hold = st.hold_ms;
        let (vk, mods) = match st.key {
            Key::Backspace => (VK_BACK, 0u8),
            Key::Char('\n') => (VK_RETURN, 0),
            Key::Char(' ') => (VK_SPACE, 0),
            Key::Char(c) => {
                // SAFETY: plain call with the target's layout.
                let r = unsafe { VkKeyScanExW(c as u16, layout as _) };
                if r == -1 || (r as u16 & 0xFF) == 0xFF {
                    *unicode_fallback += 1;
                    t = t.max(chord_free);
                    push(&mut evs, t, 0, c as u16, false, Some(i));
                    push(&mut evs, t + hold, 0, c as u16, true, None);
                    continue;
                }
                ((r as u16 & 0xFF), ((r as u16 >> 8) & 0x7) as u8)
            }
        };
        if let Some(&u) = last_up.get(&vk) {
            t = t.max(u + 10.0); // a key must come up before it can go down again
        }
        t = t.max(chord_free);
        if mods == 0 {
            push(&mut evs, t, vk, 0, false, Some(i));
            push(&mut evs, t + hold, vk, 0, true, None);
            last_up.insert(vk, t + hold);
        } else {
            let mod_keys: Vec<u16> = [(1u8, VK_SHIFT), (2, VK_CONTROL), (4, VK_MENU)]
                .iter()
                .filter(|(b, _)| mods & b != 0)
                .map(|(_, k)| *k)
                .collect();
            for &m in &mod_keys {
                push(&mut evs, t, m, 0, false, None);
            }
            let kd = t + 25.0;
            push(&mut evs, kd, vk, 0, false, Some(i));
            push(&mut evs, kd + hold, vk, 0, true, None);
            for &m in mod_keys.iter().rev() {
                push(&mut evs, kd + hold + 8.0, m, 0, true, None);
            }
            last_up.insert(vk, kd + hold);
            chord_free = kd + hold + 15.0;
            t = kd;
        }
    }
    evs.sort_by(|a, b| a.at.partial_cmp(&b.at).unwrap().then(a.seq.cmp(&b.seq)));
    evs
}

pub fn type_and_capture(
    o: &Opts,
    plan: &Plan,
    d: &mut Details,
) -> Result<(String, Option<String>), String> {
    if esc_down() {
        std::thread::sleep(Duration::from_millis(500));
    }
    let target = pick_target(o)?;
    d.target = target.info.clone();
    let tag = if o.tag == "test" { TEST_TAG } else { 0 };
    // What was in the box before typing (read without touching the keyboard or clipboard).
    let before = if o.capture == "none" {
        None
    } else {
        read_quiet(&target, &o.capture).map(|(s, _)| s)
    };
    let before = before.unwrap_or_default();
    d.text_already_in_box_chars = before.chars().count();
    if !before.trim().is_empty() {
        println!(
            "Note: the box already holds {} characters; they are left out of the results.",
            d.text_already_in_box_chars
        );
    }
    // SAFETY: plain call.
    let layout = unsafe { GetKeyboardLayout(target.thread) } as isize;
    let mut fallback = 0;
    let evs = schedule(plan, layout, &mut fallback);
    d.unicode_fallback_keys = fallback;
    // SAFETY: 1 ms timer resolution for this process while typing; undone below.
    unsafe { timeBeginPeriod(1) };
    let start = Instant::now();
    let mut buf = String::new();
    let mut down: Vec<(u16, u16)> = Vec::new();
    let mut stop = "finished".to_string();
    let mut sent = 0usize;
    let total = plan.steps.len().max(1);
    let mut last_progress = Instant::now();
    'play: for ev in &evs {
        loop {
            let now = start.elapsed().as_secs_f64() * 1000.0;
            if esc_down() {
                stop = "esc".into();
                break 'play;
            }
            // SAFETY: no preconditions.
            if unsafe { GetForegroundWindow() } != target.hwnd {
                stop = "focus_changed".into();
                break 'play;
            }
            if now >= ev.at {
                break;
            }
            std::thread::sleep(Duration::from_millis(((ev.at - now) as u64).clamp(1, 15)));
        }
        let ok = if ev.unicode != 0 {
            send(
                0,
                ev.unicode,
                KEYEVENTF_UNICODE | if ev.up { KEYEVENTF_KEYUP } else { 0 },
                tag,
            )
        } else {
            // SAFETY: plain call.
            let scan =
                unsafe { MapVirtualKeyExW(ev.vk as u32, MAPVK_VK_TO_VSC, layout as _) } as u16;
            send(ev.vk, scan, if ev.up { KEYEVENTF_KEYUP } else { 0 }, tag)
        };
        if !ok {
            stop = "send_failed (the window may run as administrator: run this tool the same way)"
                .into();
            break;
        }
        if ev.up {
            down.retain(|k| *k != (ev.vk, ev.unicode));
        } else {
            down.push((ev.vk, ev.unicode));
        }
        if let Some(i) = ev.step {
            sent += 1;
            match plan.steps[i].key {
                Key::Char(c) => buf.push(c),
                Key::Backspace => {
                    buf.pop();
                }
            }
            if last_progress.elapsed() > Duration::from_secs(5) {
                last_progress = Instant::now();
                print!(
                    "\r  typed {:>3}% ({} of {} keys), {:.0} s   ",
                    sent * 100 / total,
                    sent,
                    total,
                    start.elapsed().as_secs_f64()
                );
                let _ = std::io::Write::flush(&mut std::io::stdout());
            }
        }
    }
    // Never leave a key (or Shift) held down.
    for (vk, u) in down.drain(..) {
        if u != 0 {
            send(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, tag);
        } else {
            send(vk, 0, KEYEVENTF_KEYUP, tag);
        }
    }
    // SAFETY: pairs with timeBeginPeriod above.
    unsafe { timeEndPeriod(1) };
    d.typing_ms = start.elapsed().as_millis() as u64;
    d.keys_sent = sent;
    d.stop_reason = stop.clone();
    println!(
        "\r  typed {sent} of {} keys in {:.0} s, stopped because: {stop}.          ",
        plan.steps.len(),
        d.typing_ms as f64 / 1000.0
    );
    // Give the autocorrect a moment to finish its last change.
    std::thread::sleep(Duration::from_millis(1500));
    if o.capture == "none" {
        d.capture_method = "none".into();
        return Ok((buf, None));
    }
    let focused_now = unsafe { GetForegroundWindow() } == target.hwnd;
    let got = if focused_now {
        read_quiet(&target, &o.capture).or_else(|| {
            if o.capture == "auto" || o.capture == "clipboard" {
                read_clipboard(tag)
            } else {
                None
            }
        })
    } else {
        // The user switched windows: only the no-focus method is safe now.
        if o.capture == "auto" || o.capture == "text" {
            read_wm_gettext(target.focus).map(|s| (s, "text".to_string()))
        } else {
            None
        }
    };
    let Some((mut actual, how)) = got else {
        d.capture_method = "failed".into();
        d.capture_note = "The box could not be read back. Notepad and WordPad always work.".into();
        return Ok((buf, Some(String::new())));
    };
    actual = crate::score::normalize_newlines(&actual);
    let before_n = crate::score::normalize_newlines(&before);
    if !before_n.is_empty() {
        if let Some(rest) = actual.strip_prefix(&before_n) {
            actual = rest.to_string();
            d.capture_note = "Text that was already in the box was cut off the start.".into();
        } else {
            d.capture_note = "The box held text before the run and the new text was not simply added at its end; the _actual file holds the whole box.".into();
        }
    }
    d.capture_method = how;
    Ok((buf, Some(actual)))
}

/// Reads the box without keys or clipboard: WM_GETTEXT on edit controls, else UI Automation.
fn read_quiet(t: &Target, mode: &str) -> Option<(String, String)> {
    let cls = class_of(t.focus).to_ascii_lowercase();
    if mode == "auto" || mode == "text" {
        let edit_like = cls.contains("edit") || cls.contains("scintilla") || cls.contains("memo");
        if edit_like || mode == "text" {
            if let Some(s) = read_wm_gettext(t.focus) {
                return Some((s, format!("text ({})", class_of(t.focus))));
            }
        }
    }
    if mode == "auto" || mode == "uia" {
        if let Some(s) = read_uia(t.pid) {
            return Some((s, "uia".into()));
        }
    }
    None
}

fn read_wm_gettext(h: HWND) -> Option<String> {
    if h.is_null() {
        return None;
    }
    // SAFETY: the buffer is sized from WM_GETTEXTLENGTH plus room; timeouts avoid hangs.
    unsafe {
        let mut len: usize = 0;
        if SendMessageTimeoutW(h, WM_GETTEXTLENGTH, 0, 0, SMTO_ABORTIFHUNG, 3000, &mut len) == 0 {
            return None;
        }
        let mut buf = vec![0u16; len + 64];
        let mut got: usize = 0;
        if SendMessageTimeoutW(
            h,
            WM_GETTEXT,
            buf.len(),
            buf.as_mut_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut got,
        ) == 0
        {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..got.min(buf.len())]))
    }
}

fn read_uia(pid: u32) -> Option<String> {
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationTextPattern, IUIAutomationValuePattern,
        UIA_TextPatternId, UIA_ValuePatternId,
    };
    // SAFETY: COM calls on this thread after CoInitializeEx; all interfaces are owned wrappers.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ua: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let el = ua.GetFocusedElement().ok()?;
        if el.CurrentProcessId().ok()? as u32 != pid {
            return None;
        }
        if let Ok(tp) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            if let Ok(r) = tp.DocumentRange() {
                if let Ok(s) = r.GetText(-1) {
                    return Some(s.to_string());
                }
            }
        }
        if let Ok(vp) = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            if let Ok(s) = vp.CurrentValue() {
                return Some(s.to_string());
            }
        }
    }
    None
}

/// Last resort: Ctrl+A, Ctrl+C in the target, read the clipboard, then put the user's
/// clipboard back (memory-based formats; pictures held as GDI handles cannot be restored).
fn read_clipboard(tag: usize) -> Option<(String, String)> {
    // SAFETY: a message-only window owns the clipboard while we use it; destroyed at the end.
    let owner = unsafe {
        let cls = wide("STATIC");
        CreateWindowExW(
            0,
            cls.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    let saved = snapshot_clipboard(owner);
    // SAFETY: plain calls.
    let seq0 = unsafe { GetClipboardSequenceNumber() };
    let chord = |m: u16, k: u16, ext: bool| {
        let e = if ext { KEYEVENTF_EXTENDEDKEY } else { 0 };
        send(m, 0, 0, tag);
        std::thread::sleep(Duration::from_millis(30));
        send(k, 0, e, tag);
        std::thread::sleep(Duration::from_millis(30));
        send(k, 0, e | KEYEVENTF_KEYUP, tag);
        std::thread::sleep(Duration::from_millis(30));
        send(m, 0, KEYEVENTF_KEYUP, tag);
        std::thread::sleep(Duration::from_millis(120));
    };
    chord(VK_CONTROL, b'A' as u16, false);
    chord(VK_CONTROL, b'C' as u16, false);
    let mut text = None;
    for _ in 0..40 {
        // SAFETY: plain call.
        if unsafe { GetClipboardSequenceNumber() } != seq0 {
            std::thread::sleep(Duration::from_millis(100));
            text = read_clipboard_text(owner);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    chord(VK_CONTROL, VK_END, true); // drop the selection so a stray key can't wipe the text
    restore_clipboard(owner, &saved);
    // SAFETY: our own window.
    unsafe { DestroyWindow(owner) };
    text.map(|t| {
        (
            t,
            "clipboard (Ctrl+A, Ctrl+C; your clipboard was put back)".to_string(),
        )
    })
}

fn open_clipboard(owner: HWND) -> bool {
    for _ in 0..20 {
        // SAFETY: plain call.
        if unsafe { OpenClipboard(owner) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

fn snapshot_clipboard(owner: HWND) -> Vec<(u32, Vec<u8>)> {
    let mut out = Vec::new();
    if !open_clipboard(owner) {
        return out;
    }
    // GDI-handle formats are not memory blocks; Windows rebuilds bitmaps from CF_DIB anyway.
    const SKIP: [u32; 8] = [2, 3, 9, 14, 0x80, 0x82, 0x83, 0x8E];
    // SAFETY: clipboard is open; each handle is locked only for the copy.
    unsafe {
        let mut f = EnumClipboardFormats(0);
        while f != 0 {
            if !SKIP.contains(&f) {
                let h = GetClipboardData(f);
                if !h.is_null() {
                    let size = GlobalSize(h);
                    let p = GlobalLock(h) as *const u8;
                    if !p.is_null() && size > 0 {
                        out.push((f, std::slice::from_raw_parts(p, size).to_vec()));
                    }
                    if !p.is_null() {
                        GlobalUnlock(h);
                    }
                }
            }
            f = EnumClipboardFormats(f);
        }
        CloseClipboard();
    }
    out
}

fn restore_clipboard(owner: HWND, saved: &[(u32, Vec<u8>)]) {
    if !open_clipboard(owner) {
        return;
    }
    // SAFETY: clipboard is open; ownership of each allocated block passes to the system on success.
    unsafe {
        EmptyClipboard();
        for (f, data) in saved {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
            if h.is_null() {
                continue;
            }
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                GlobalFree(h);
                continue;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(h);
            if SetClipboardData(*f, h).is_null() {
                GlobalFree(h);
            }
        }
        CloseClipboard();
    }
}

fn read_clipboard_text(owner: HWND) -> Option<String> {
    if !open_clipboard(owner) {
        return None;
    }
    // SAFETY: clipboard is open; the text block is NUL-terminated UTF-16.
    let r = unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut s = None;
        if !h.is_null() {
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let max = GlobalSize(h) / 2;
                let mut n = 0;
                while n < max && *p.add(n) != 0 {
                    n += 1;
                }
                s = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        s
    };
    r
}
