//! Windows named-pipe server and client for the AutoHotkey channel.

use std::io;
use std::ptr;
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_BAD_PIPE,
    ERROR_FILE_NOT_FOUND, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_SEM_TIMEOUT, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenElevation, TokenUser, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
    TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    CallNamedPipeW, ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_MESSAGE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_MESSAGE, PIPE_WAIT,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentProcessId, OpenProcessToken, ResetEvent, SetEvent,
    WaitForMultipleObjects, INFINITE,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

use crate::protocol::{
    code, parse_request, pipe_name, Request, Response, MAX_REQUEST_BYTES, MAX_RESPONSE_BYTES,
};
use crate::ClientError;

/// How long the server waits for a connected client to send its request or read the reply.
const IO_TIMEOUT_MS: u32 = 2000;
/// How long the server waits, after replying, for the client to close its end.
const CLOSE_WAIT_MS: u32 = 500;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Windows session id of this process (each signed-in user session has its own).
pub fn current_session_id() -> Option<u32> {
    let mut sid = 0u32;
    // SAFETY: valid out pointer.
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut sid) };
    (ok != 0).then_some(sid)
}

/// Owned kernel handle, closed on drop. Stored as `usize` so it can cross threads.
struct Owned(usize);
impl Owned {
    fn h(&self) -> HANDLE {
        self.0 as HANDLE
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        if self.0 != 0 && self.0 as HANDLE != INVALID_HANDLE_VALUE {
            // SAFETY: we own the handle and close it once.
            unsafe { CloseHandle(self.0 as HANDLE) };
        }
    }
}

/// SDDL for the pipe: full access for the current user only (no Everyone, no Anonymous, no
/// network logon), protected from inheritance; plus a High mandatory label when this process is
/// elevated so a non-elevated process cannot drive it (no write-up / read-up / execute-up).
fn pipe_sddl() -> io::Result<String> {
    // SAFETY: standard token queries with correctly sized buffers; every allocation is freed.
    unsafe {
        let mut tok: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return Err(io::Error::last_os_error());
        }
        let tok = Owned(tok as usize);
        let mut len = 0u32;
        GetTokenInformation(tok.h(), TokenUser, ptr::null_mut(), 0, &mut len);
        if len == 0 || len > 4096 {
            return Err(io::Error::last_os_error());
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        if GetTokenInformation(tok.h(), TokenUser, buf.as_mut_ptr().cast(), len, &mut len) == 0 {
            return Err(io::Error::last_os_error());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut sid_str: *mut u16 = ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut sid_str) == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut n = 0;
        while *sid_str.add(n) != 0 {
            n += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(sid_str, n));
        LocalFree(sid_str.cast());

        let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut rl = 0u32;
        let elevated = GetTokenInformation(
            tok.h(),
            TokenElevation,
            (&mut elev as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut rl,
        ) != 0
            && elev.TokenIsElevated != 0;
        let mut sddl = format!("D:P(A;;GA;;;{sid})");
        if elevated {
            sddl.push_str("S:(ML;;NWNRNX;;;HI)");
        }
        Ok(sddl)
    }
}

/// Whether this process runs elevated (used by the CLI to explain access errors).
pub fn is_elevated() -> bool {
    pipe_sddl().map(|s| s.contains(";;;HI)")).unwrap_or(false)
}

/// Running pipe server. Dropping it (or calling [`PipeServer::stop`]) ends the thread and
/// closes the pipe; afterwards nothing of the integration remains in the process.
pub struct PipeServer {
    stop_event: Owned,
    thread: Option<JoinHandle<()>>,
    name: String,
}

impl PipeServer {
    /// Creates the pipe for this session and starts the single server thread `ac-ahk-pipe`.
    ///
    /// Fails (and starts nothing) when the pipe name is already taken, by another
    /// WinAutoCorrect instance in this session or by any other process
    /// (`FILE_FLAG_FIRST_PIPE_INSTANCE`), so a squatter is detected instead of joined.
    ///
    /// `handler` runs on the server thread for each valid request; it must not block for long.
    pub fn start<F>(handler: F) -> io::Result<Self>
    where
        F: Fn(Request) -> Response + Send + 'static,
    {
        let session = current_session_id().ok_or_else(io::Error::last_os_error)?;
        Self::start_named(&pipe_name(session), handler)
    }

    /// As [`start`](Self::start) with an explicit pipe name (tests).
    pub fn start_named<F>(name: &str, handler: F) -> io::Result<Self>
    where
        F: Fn(Request) -> Response + Send + 'static,
    {
        let sddl = wide(&pipe_sddl()?);
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: valid NUL-terminated SDDL; `sd` is freed with LocalFree below.
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd,
            bInheritHandle: 0,
        };
        let wname = wide(name);
        // SAFETY: valid arguments; one instance only; the descriptor outlives the call.
        let pipe = unsafe {
            CreateNamedPipeW(
                wname.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                MAX_RESPONSE_BYTES as u32,
                MAX_REQUEST_BYTES as u32,
                0,
                &sa,
            )
        };
        let create_err = io::Error::last_os_error();
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(sd) };
        if pipe == INVALID_HANDLE_VALUE {
            return Err(create_err);
        }
        let pipe = Owned(pipe as usize);
        // SAFETY: plain manual-reset events.
        let stop = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if stop.is_null() {
            return Err(io::Error::last_os_error());
        }
        let stop_event = Owned(stop as usize);
        let io_ev = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if io_ev.is_null() {
            return Err(io::Error::last_os_error());
        }
        let io_ev = Owned(io_ev as usize);
        let stop_raw = stop_event.0;
        let thread = thread::Builder::new()
            .name("ac-ahk-pipe".into())
            .stack_size(64 * 1024)
            .spawn(move || serve(pipe, io_ev, stop_raw, handler))?;
        Ok(Self {
            stop_event,
            thread: Some(thread),
            name: name.to_string(),
        })
    }

    /// Pipe path this server listens on.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Stops the thread and closes the pipe (also done on drop).
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        // SAFETY: valid event handle owned by self.
        unsafe { SetEvent(self.stop_event.h()) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PipeServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

enum Wait {
    Done(Result<u32, u32>),
    Stopped,
    TimedOut,
}

/// Waits for an overlapped operation that returned `started` (the API's BOOL result).
/// Always leaves the OVERLAPPED unused on return (cancels and drains on stop/timeout).
fn finish(pipe: HANDLE, ov: &mut OVERLAPPED, started: i32, stop: HANDLE, timeout: u32) -> Wait {
    // SAFETY: `ov` lives on the caller's stack until this returns, and every pending operation is
    // either completed or cancelled and drained (GetOverlappedResult with bWait=TRUE) before return.
    unsafe {
        if started == 0 {
            let e = GetLastError();
            if e != ERROR_IO_PENDING {
                return Wait::Done(Err(e));
            }
            // A null `stop` means: wait for the I/O (or the timeout) only.
            let handles = [ov.hEvent, stop];
            let count = if stop.is_null() { 1 } else { 2 };
            let w = WaitForMultipleObjects(count, handles.as_ptr(), 0, timeout);
            if w != WAIT_OBJECT_0 {
                CancelIoEx(pipe, ov);
                let mut n = 0u32;
                GetOverlappedResult(pipe, ov, &mut n, 1);
                return if w == WAIT_OBJECT_0 + 1 {
                    Wait::Stopped
                } else {
                    Wait::TimedOut
                };
            }
        }
        let mut n = 0u32;
        if GetOverlappedResult(pipe, ov, &mut n, 1) == 0 {
            Wait::Done(Err(GetLastError()))
        } else {
            Wait::Done(Ok(n))
        }
    }
}

fn new_ov(ev: HANDLE) -> OVERLAPPED {
    // SAFETY: OVERLAPPED is plain data; zeroed is its documented initial state.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    ov.hEvent = ev;
    // SAFETY: valid event handle.
    unsafe { ResetEvent(ev) };
    ov
}

fn serve<F>(pipe: Owned, io_ev: Owned, stop_raw: usize, handler: F)
where
    F: Fn(Request) -> Response,
{
    let stop = stop_raw as HANDLE;
    let p = pipe.h();
    loop {
        let mut ov = new_ov(io_ev.h());
        // SAFETY: valid pipe and overlapped.
        let r = unsafe { ConnectNamedPipe(p, &mut ov) };
        let connected = if r == 0 && unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
            true
        } else {
            match finish(p, &mut ov, r, stop, INFINITE) {
                Wait::Stopped => break,
                Wait::Done(Ok(_)) => true,
                // ERROR_NO_DATA: the client already left; anything else: reset and go on.
                Wait::Done(Err(_)) | Wait::TimedOut => false,
            }
        };
        if connected && !serve_one(p, io_ev.h(), stop, &handler) {
            // SAFETY: valid pipe.
            unsafe { DisconnectNamedPipe(p) };
            break;
        }
        // SAFETY: valid pipe; drops any half-finished client.
        unsafe { DisconnectNamedPipe(p) };
    }
}

/// Handles one connected client. Returns `false` when the stop event fired.
fn serve_one<F>(p: HANDLE, ev: HANDLE, stop: HANDLE, handler: &F) -> bool
where
    F: Fn(Request) -> Response,
{
    let mut buf = [0u8; MAX_REQUEST_BYTES + 1];
    let mut ov = new_ov(ev);
    // SAFETY: buffer and overlapped outlive the operation (`finish` drains it).
    let r = unsafe {
        ReadFile(
            p,
            buf.as_mut_ptr(),
            buf.len() as u32,
            ptr::null_mut(),
            &mut ov,
        )
    };
    let reply = match finish(p, &mut ov, r, stop, IO_TIMEOUT_MS) {
        Wait::Stopped => return false,
        Wait::TimedOut => return true,
        Wait::Done(Err(e)) if e == ERROR_MORE_DATA => {
            Response::err(code::USAGE, "request too long")
        }
        Wait::Done(Err(_)) => return true,
        Wait::Done(Ok(n)) => match parse_request(&buf[..n as usize]) {
            Ok(req) => handler(req),
            Err(e) => Response::from_parse_error(&e),
        },
    };
    let line = reply.encode();
    let mut ov = new_ov(ev);
    // SAFETY: `line` outlives the operation.
    let r = unsafe {
        WriteFile(
            p,
            line.as_ptr(),
            line.len() as u32,
            ptr::null_mut(),
            &mut ov,
        )
    };
    match finish(p, &mut ov, r, stop, IO_TIMEOUT_MS) {
        Wait::Stopped => return false,
        Wait::TimedOut | Wait::Done(Err(_)) => return true,
        Wait::Done(Ok(_)) => {}
    }
    // Wait (briefly, and deliberately NOT interrupted by stop, so a QUIT reply is still
    // delivered) for the client to read the reply and close its end: the DisconnectNamedPipe
    // that follows would otherwise discard an unread reply.
    let mut one = [0u8; 1];
    let mut ov = new_ov(ev);
    // SAFETY: as above.
    let r = unsafe { ReadFile(p, one.as_mut_ptr(), 1, ptr::null_mut(), &mut ov) };
    let _ = finish(p, &mut ov, r, ptr::null_mut(), CLOSE_WAIT_MS);
    true
}

/// Client: one request, one reply, via `CallNamedPipeW` (connect, write, read, close).
/// While another client is being served the pipe is busy; this retries until `timeout_ms`.
pub fn call(name: &str, request: &[u8], timeout_ms: u32) -> Result<String, ClientError> {
    if request.len() > MAX_REQUEST_BYTES {
        return Err(ClientError::BadReply);
    }
    let wname = wide(name);
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms.into());
    loop {
        let left = deadline
            .saturating_duration_since(std::time::Instant::now())
            .as_millis()
            .clamp(1, u32::MAX as u128) as u32;
        let mut out = [0u8; MAX_RESPONSE_BYTES];
        let mut read = 0u32;
        // SAFETY: valid buffers and lengths.
        let ok = unsafe {
            CallNamedPipeW(
                wname.as_ptr(),
                request.as_ptr().cast(),
                request.len() as u32,
                out.as_mut_ptr().cast(),
                out.len() as u32,
                &mut read,
                left,
            )
        };
        if ok != 0 {
            return std::str::from_utf8(&out[..read as usize])
                .map(str::to_string)
                .map_err(|_| ClientError::BadReply);
        }
        // SAFETY: no preconditions.
        let e = unsafe { GetLastError() };
        let err = match e {
            ERROR_FILE_NOT_FOUND => ClientError::NotAvailable,
            ERROR_ACCESS_DENIED => ClientError::AccessDenied,
            ERROR_SEM_TIMEOUT | ERROR_PIPE_BUSY => ClientError::Timeout,
            ERROR_MORE_DATA | ERROR_BAD_PIPE => ClientError::BadReply,
            other => ClientError::Os(other),
        };
        if err != ClientError::Timeout || std::time::Instant::now() >= deadline {
            return Err(err);
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn unique(tag: &str) -> String {
        static N: AtomicUsize = AtomicUsize::new(0);
        format!(
            r"\\.\pipe\WinAutoCorrect.AHK.test.{}.{}.{tag}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        )
    }

    fn echo_server(name: &str, calls: Arc<AtomicUsize>) -> PipeServer {
        PipeServer::start_named(name, move |req| {
            calls.fetch_add(1, Ordering::SeqCst);
            Response::ok().with("verb", req.verb())
        })
        .expect("server starts")
    }

    #[test]
    fn round_trip_every_verb_and_rejections() {
        let name = unique("rt");
        let calls = Arc::new(AtomicUsize::new(0));
        let srv = echo_server(&name, Arc::clone(&calls));
        for (req, verb) in [
            ("PING", "PING"),
            ("status\n", "STATUS"),
            ("settings languages", "SETTINGS"),
            ("quit", "QUIT"),
        ] {
            let line = call(&name, req.as_bytes(), 2000).unwrap();
            assert_eq!(Response::decode(&line).unwrap().field("verb"), Some(verb));
        }
        let bad = call(&name, b"RUN calc", 2000).unwrap();
        assert!(bad.starts_with("ERR 2 "), "{bad}");
        let bin = call(&name, b"PI\x00NG", 2000).unwrap();
        assert!(bin.starts_with("ERR 2 "), "{bin}");
        assert_eq!(
            calls.load(Ordering::SeqCst),
            4,
            "rejected requests never reach the handler"
        );
        srv.stop();
        assert_eq!(
            call(&name, b"PING", 200),
            Err(ClientError::NotAvailable),
            "no pipe remains after stop"
        );
    }

    #[test]
    fn second_server_on_same_name_is_refused() {
        let name = unique("dup");
        let srv = echo_server(&name, Arc::new(AtomicUsize::new(0)));
        assert!(PipeServer::start_named(&name, |_| Response::ok()).is_err());
        drop(srv);
        // After the first one is gone, the name is free again.
        let again = PipeServer::start_named(&name, |_| Response::ok()).expect("restart");
        again.stop();
    }

    #[test]
    fn silent_client_does_not_wedge_the_server_and_stop_is_prompt() {
        use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING};
        let name = unique("idle");
        let srv = echo_server(&name, Arc::new(AtomicUsize::new(0)));
        let w = wide(&name);
        // A client that connects and never writes.
        // SAFETY: valid name; handle closed below.
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                0xC000_0000,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        assert_ne!(h, INVALID_HANDLE_VALUE);
        // The server times it out after IO_TIMEOUT_MS and serves the next client.
        let t = Instant::now();
        let line = call(&name, b"PING", 5000).unwrap();
        assert!(line.starts_with("OK"), "{line}");
        assert!(t.elapsed() < Duration::from_millis(4500));
        unsafe { CloseHandle(h) };
        let t = Instant::now();
        srv.stop();
        assert!(
            t.elapsed() < Duration::from_millis(1000),
            "stop took {:?}",
            t.elapsed()
        );
    }

    #[test]
    fn oversized_request_is_rejected() {
        let name = unique("big");
        let srv = echo_server(&name, Arc::new(AtomicUsize::new(0)));
        // `call` refuses to send it; go around it with a raw CallNamedPipeW.
        let w = wide(&name);
        let req = [b'A'; MAX_REQUEST_BYTES + 50];
        let mut out = [0u8; MAX_RESPONSE_BYTES];
        let mut read = 0u32;
        let ok = unsafe {
            CallNamedPipeW(
                w.as_ptr(),
                req.as_ptr().cast(),
                req.len() as u32,
                out.as_mut_ptr().cast(),
                out.len() as u32,
                &mut read,
                2000,
            )
        };
        assert_ne!(ok, 0);
        let s = std::str::from_utf8(&out[..read as usize]).unwrap();
        assert!(s.starts_with("ERR 2 request too long"), "{s}");
        srv.stop();
    }

    #[test]
    fn many_sequential_and_concurrent_clients() {
        let name = unique("load");
        let calls = Arc::new(AtomicUsize::new(0));
        let srv = echo_server(&name, Arc::clone(&calls));
        for _ in 0..200 {
            assert!(call(&name, b"PING", 2000).unwrap().starts_with("OK"));
        }
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let n = name.clone();
                std::thread::spawn(move || {
                    (0..25)
                        .filter(|_| {
                            call(&n, b"STATUS", 5000)
                                .map(|l| l.starts_with("OK"))
                                .unwrap_or(false)
                        })
                        .count()
                })
            })
            .collect();
        let ok: usize = threads.into_iter().map(|t| t.join().unwrap()).sum();
        assert_eq!(
            ok, 200,
            "every concurrent client is served (queued, one at a time)"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 400);
        srv.stop();
    }

    /// Reads back the security descriptor Windows actually applied to a live pipe (DACL and
    /// integrity label), through a client handle opened with READ_CONTROL only.
    #[test]
    fn applied_descriptor_matches_policy() {
        use windows_sys::Win32::Security::Authorization::{
            ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT,
        };
        use windows_sys::Win32::Security::{DACL_SECURITY_INFORMATION, LABEL_SECURITY_INFORMATION};
        use windows_sys::Win32::Storage::FileSystem::{CreateFileW, OPEN_EXISTING, READ_CONTROL};
        let name = unique("sd");
        let srv = echo_server(&name, Arc::new(AtomicUsize::new(0)));
        let w = wide(&name);
        // SAFETY: valid name; handle closed below.
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                READ_CONTROL,
                0,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            )
        };
        assert_ne!(h, INVALID_HANDLE_VALUE, "{}", io::Error::last_os_error());
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let info = DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION;
        // SAFETY: valid handle and out pointers; `sd` freed with LocalFree.
        let rc = unsafe {
            GetSecurityInfo(
                h,
                SE_KERNEL_OBJECT,
                info,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(rc, 0, "GetSecurityInfo");
        let mut text: *mut u16 = ptr::null_mut();
        // SAFETY: valid descriptor; output freed with LocalFree.
        let ok = unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                sd,
                SDDL_REVISION_1,
                info,
                &mut text,
                ptr::null_mut(),
            )
        };
        assert_ne!(ok, 0);
        let mut n = 0;
        // SAFETY: NUL-terminated string from the API.
        while unsafe { *text.add(n) } != 0 {
            n += 1;
        }
        let applied = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, n) });
        unsafe {
            LocalFree(text.cast());
            LocalFree(sd);
            CloseHandle(h);
        }
        println!(
            "applied pipe descriptor: {applied} (elevated: {})",
            is_elevated()
        );
        let dacl = applied.split("S:").next().unwrap();
        assert_eq!(
            dacl.matches("(A;").count(),
            1,
            "exactly one allow entry: {applied}"
        );
        assert!(!dacl.contains(";;;WD)") && !dacl.contains(";;;AN)") && !dacl.contains(";;;NU)"));
        if is_elevated() {
            assert!(
                applied.contains("S:") && applied.contains(";;;HI)"),
                "elevated app must label its pipe High: {applied}"
            );
        }
        srv.stop();
    }

    #[test]
    fn sddl_grants_only_the_current_user() {
        let s = pipe_sddl().unwrap();
        assert!(s.starts_with("D:P(A;;GA;;;S-1-5-"), "{s}");
        assert!(
            !s.contains("WD") && !s.contains("AN") && !s.contains("NU"),
            "{s}"
        );
    }
}
