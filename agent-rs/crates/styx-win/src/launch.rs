//! Start the engine as SYSTEM inside the active console session (spec §Process model).
//!
//! The service runs in session 0, which has no desktop. A duplicate of its own SYSTEM token with
//! the console session id set lets `CreateProcessAsUserW` put the engine on `winsta0\default`,
//! where it can capture the desktop and still follow the Winlogon/secure desktop.
//! The token is only ever our own (never a user's) and is closed right after the spawn.
use crate::cmdline::{command_line, env_block};
use crate::session::{Owned, console_session};
use std::ffi::{OsStr, c_void};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use styx_core::engine_spec::{FILE_MANAGER_PATH, NO_FILE_TRANSFERS};
use styx_core::platform::{EngineProcess, EngineSpec};
use windows::Win32::Foundation::{
    HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation, WAIT_OBJECT_0,
};
use windows::Win32::Security::{
    DuplicateTokenEx, GetTokenInformation, IsWellKnownSid, SecurityImpersonation,
    SetTokenInformation, TOKEN_ALL_ACCESS, TOKEN_QUERY, TOKEN_USER, TokenPrimary, TokenSessionId,
    TokenUser, WinLocalSystemSid,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken,
    PROCESS_INFORMATION, ResumeThread, STARTF_USESTDHANDLES, STARTUPINFOW, TerminateProcess,
    WaitForSingleObject,
};
use windows::core::{PCWSTR, PWSTR};

/// Exit code reported when we killed the engine because the console moved to another session.
pub const SESSION_CHANGED: i32 = -2;

enum Inner {
    Win {
        process: Owned,
        /// `None` for helpers that must outlive the service (the privacy hook).
        _job: Option<Owned>,
        pid: u32,
        session: u32,
        /// Whether an engine was started with someone signed in (file transfers on); `None` for
        /// helpers that carry no file settings.
        signed_in: Option<bool>,
    },
    /// Interactive debugging (`run` from a console, not SYSTEM).
    Child(std::process::Child),
}

/// A running engine. Dropping it closes the job handle, which kills the engine with the service.
///
/// `try_wait` also notices a console-session change (fast user switch, sign-out) and kills the
/// engine, reporting [`SESSION_CHANGED`]; the supervisor then restarts it in the new session, so
/// the core needs no Windows knowledge. Someone signing in at the login screen (same session) or
/// out restarts it the same way, so file transfers turn on and off with a user at the console.
pub struct WinProcess(Inner);

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}

fn werr(e: windows::core::Error) -> io::Error {
    io::Error::other(e)
}

fn running_as_system() -> bool {
    let mut token = HANDLE::default();
    // SAFETY: valid out pointer; the pseudo-handle needs no close; token owned below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let token = Owned(token);
    let mut need = 0u32;
    // SAFETY: size probe call with a null buffer.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut need) };
    let mut buf = vec![0u8; need as usize];
    // SAFETY: `buf` is `need` bytes, as the probe asked.
    let ok = unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            need,
            &mut need,
        )
    };
    if ok.is_err() {
        return false;
    }
    // SAFETY: success filled `buf` with a TOKEN_USER whose SID points into the same buffer.
    unsafe {
        let user = std::ptr::read_unaligned(buf.as_ptr().cast::<TOKEN_USER>());
        IsWellKnownSid(user.User.Sid, WinLocalSystemSid).as_bool()
    }
}

/// Start `spec` on the console desktop as SYSTEM, stdout/stderr appended to `log`.
/// Not SYSTEM (debug run): a plain child process with the same env and log.
pub fn spawn_in_console(spec: &EngineSpec, log: &Path) -> io::Result<WinProcess> {
    spawn_impl(spec, log, true, None).map(|(p, _)| p)
}

/// Like [`spawn_in_console`] but with stdin and stdout piped to the caller, which gets
/// `(process, to its stdin, from its stdout)`; stderr still goes to `log`.
pub fn spawn_in_console_piped(
    spec: &EngineSpec,
    log: &Path,
) -> io::Result<(WinProcess, std::fs::File, std::fs::File)> {
    let (stdin_r, stdin_w) = pipe()?;
    let (stdout_r, stdout_w) = pipe()?;
    // Our ends must not be inherited, or the child would hold its own stdin open.
    let (to_child, from_child) = (into_file(stdin_w), into_file(stdout_r));
    let (p, child) = spawn_impl(spec, log, true, Some((stdin_r.0, stdout_w.0)))?;
    // The child's ends were inherited; ours close here, so its exit shows as end of file.
    drop((stdin_r, stdout_w));
    match child {
        Some((i, o)) => Ok((p, i, o)),
        None => Ok((p, to_child, from_child)),
    }
}

/// An anonymous pipe `(read, write)`, both ends inheritable; the caller clears inheritance on
/// the end it keeps.
fn pipe() -> io::Result<(Owned, Owned)> {
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::System::Pipes::CreatePipe;
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        bInheritHandle: true.into(),
        ..Default::default()
    };
    let (mut r, mut w) = (HANDLE::default(), HANDLE::default());
    // SAFETY: valid out pointers; both handles are owned below.
    unsafe { CreatePipe(&mut r, &mut w, Some(&sa), 0) }.map_err(werr)?;
    Ok((Owned(r), Owned(w)))
}

/// Our end of a pipe, kept out of later children.
fn into_file(h: Owned) -> std::fs::File {
    use std::os::windows::io::FromRawHandle;
    // SAFETY: a live handle we own.
    let _ = unsafe { SetHandleInformation(h.0, HANDLE_FLAG_INHERIT.0, Default::default()) };
    let raw = h.0.0;
    std::mem::forget(h);
    // SAFETY: ownership moves from `h` to the file, which closes it once.
    unsafe { std::fs::File::from_raw_handle(raw) }
}

/// Like [`spawn_in_console`] but the child is NOT killed when the service dies. For the privacy
/// input hook, which must outlive a crashed agent so it can lock the console before letting go.
/// Stopping it is then explicit (`kill`).
pub fn spawn_in_console_persistent(spec: &EngineSpec, log: &Path) -> io::Result<WinProcess> {
    spawn_impl(spec, log, false, None).map(|(p, _)| p)
}

/// The child's stdio pipes the plain-process path makes itself: `(to its stdin, from its stdout)`.
type ChildPipes = Option<(std::fs::File, std::fs::File)>;

/// `stdio` is the child's `(stdin, stdout)` ends; `None` leaves stdin unset and stdout on `log`.
fn spawn_impl(
    spec: &EngineSpec,
    log: &Path,
    kill_with_service: bool,
    stdio: Option<(HANDLE, HANDLE)>,
) -> io::Result<(WinProcess, ChildPipes)> {
    let logf = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?;
    if !running_as_system() {
        let mut cmd = std::process::Command::new(&spec.program);
        cmd.args(&spec.args)
            .envs(&spec.env)
            .stderr(logf.try_clone()?);
        if stdio.is_some() {
            cmd.stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped());
        } else {
            cmd.stdout(logf);
        }
        let mut child = cmd.spawn()?;
        let pipes = match (child.stdin.take(), child.stdout.take()) {
            (Some(i), Some(o)) => Some((
                std::fs::File::from(std::os::windows::io::OwnedHandle::from(i)),
                std::fs::File::from(std::os::windows::io::OwnedHandle::from(o)),
            )),
            _ => None,
        };
        return Ok((WinProcess(Inner::Child(child)), pipes));
    }
    let session = console_session().ok_or_else(|| io::Error::other("no active console session"))?;
    let log_handle = HANDLE(logf.as_raw_handle());
    // SAFETY: the handle is owned by `logf`; inheritable only matters to the child created below.
    unsafe { SetHandleInformation(log_handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }
        .map_err(werr)?;

    let mut own = HANDLE::default();
    // SAFETY: valid out pointer; owned below.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut own) }.map_err(werr)?;
    let own = Owned(own);
    let mut dup = HANDLE::default();
    // SAFETY: `own` is a live token; `dup` receives a new primary token.
    unsafe {
        DuplicateTokenEx(
            own.0,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut dup,
        )
    }
    .map_err(werr)?;
    let token = Owned(dup);
    // SAFETY: TokenSessionId takes a u32; `session` outlives the call. Needs SeTcbPrivilege (SYSTEM has it).
    unsafe {
        SetTokenInformation(
            token.0,
            TokenSessionId,
            (&session as *const u32).cast::<c_void>(),
            4,
        )
    }
    .map_err(werr)?;

    let program = wide(spec.program.as_os_str());
    let mut cmd = wide(OsStr::new(&command_line(
        &spec.program.to_string_lossy(),
        &spec.args,
    )));
    let cwd = spec
        .program
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| wide(p.as_os_str()));
    let env = env_block(std::env::vars(), &spec.env);
    let mut desktop = wide(OsStr::new("winsta0\\default"));
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        dwFlags: STARTF_USESTDHANDLES,
        hStdInput: stdio.map_or(HANDLE::default(), |(i, _)| i),
        hStdOutput: stdio.map_or(log_handle, |(_, o)| o),
        hStdError: log_handle,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: every pointer refers to a live buffer owned by this frame; `env` is a double-NUL
    // terminated Unicode block (CREATE_UNICODE_ENVIRONMENT); `cmd` is writable as required.
    unsafe {
        CreateProcessAsUserW(
            Some(token.0),
            PCWSTR(program.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            true,
            // Above the game, which would otherwise delay capture and input while it fills the CPU.
            CREATE_UNICODE_ENVIRONMENT
                | CREATE_NO_WINDOW
                | CREATE_SUSPENDED
                | ABOVE_NORMAL_PRIORITY_CLASS,
            Some(env.as_ptr().cast()),
            cwd.as_ref().map_or(PCWSTR::null(), |c| PCWSTR(c.as_ptr())),
            &si,
            &mut pi,
        )
    }
    .map_err(werr)?;
    let process = Owned(pi.hProcess);
    let thread = Owned(pi.hThread);
    let job = if kill_with_service {
        Some(job_kill_on_close(&process).inspect_err(|_| {
            // SAFETY: never leave an engine running that could outlive the service.
            unsafe {
                let _ = TerminateProcess(process.0, 1);
            }
        })?)
    } else {
        None
    };
    // SAFETY: `thread` is the suspended primary thread.
    unsafe { ResumeThread(thread.0) };
    Ok((
        WinProcess(Inner::Win {
            process,
            _job: job,
            pid: pi.dwProcessId,
            session,
            signed_in: launched_signed_in(spec),
        }),
        None,
    ))
}

/// Whether an engine spec was built with someone signed in; `None` when it is not an engine's.
fn launched_signed_in(spec: &EngineSpec) -> Option<bool> {
    if spec.env.contains_key(FILE_MANAGER_PATH) {
        Some(true)
    } else if spec.args.iter().any(|a| a == NO_FILE_TRANSFERS) {
        Some(false)
    } else {
        None
    }
}

fn job_kill_on_close(process: &Owned) -> io::Result<Owned> {
    // SAFETY: unnamed job, default security.
    let job = Owned(unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(werr)?);
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: `info` is the struct JobObjectExtendedLimitInformation expects, with its exact size.
    unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
    .map_err(werr)?;
    // SAFETY: both handles are live.
    unsafe { AssignProcessToJobObject(job.0, process.0) }.map_err(werr)?;
    Ok(job)
}

impl WinProcess {
    /// Session the engine was started in (`None` for the interactive fallback).
    pub fn session_id(&self) -> Option<u32> {
        match &self.0 {
            Inner::Win { session, .. } => Some(*session),
            Inner::Child(_) => None,
        }
    }
}

impl EngineProcess for WinProcess {
    fn id(&self) -> Option<u32> {
        match &self.0 {
            Inner::Win { pid, .. } => Some(*pid),
            Inner::Child(c) => Some(c.id()),
        }
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        match &mut self.0 {
            Inner::Child(c) => EngineProcess::try_wait(c),
            Inner::Win {
                process,
                pid,
                session,
                signed_in,
                ..
            } => {
                // SAFETY: live process handle.
                if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0 {
                    let mut code = 0u32;
                    // SAFETY: live handle, valid out pointer.
                    unsafe { GetExitCodeProcess(process.0, &mut code) }.map_err(werr)?;
                    return Ok(Some(code as i32));
                }
                if console_session().is_some_and(|c| c != *session) {
                    tracing::info!(pid, "console session changed; stopping engine for restart");
                    // SAFETY: live process handle.
                    let _ = unsafe { TerminateProcess(process.0, SESSION_CHANGED as u32) };
                    return Ok(Some(SESSION_CHANGED));
                }
                if signed_in.is_some_and(|s| s != crate::files::user_downloads().is_some()) {
                    tracing::info!(pid, "console sign-in changed; stopping engine for restart");
                    // SAFETY: live process handle.
                    let _ = unsafe { TerminateProcess(process.0, SESSION_CHANGED as u32) };
                    return Ok(Some(SESSION_CHANGED));
                }
                Ok(None)
            }
        }
    }

    /// ponytail: no graceful stop. Selkies has no Ctrl event that crosses sessions.
    fn request_stop(&mut self) -> io::Result<()> {
        EngineProcess::kill(self)
    }

    fn kill(&mut self) -> io::Result<()> {
        match &mut self.0 {
            // SAFETY: live process handle.
            Inner::Win { process, .. } => unsafe { TerminateProcess(process.0, 1) }.map_err(werr),
            Inner::Child(c) => c.kill(),
        }
    }
}

/// Run a short-lived program as the logged-on console user (not SYSTEM), e.g. `LockWorkStation`,
/// which only affects the calling process's own session. `program` is always one of our own
/// constants (never config or network input). Returns `Ok(false)` when nobody is logged on
/// (nothing to lock); waits up to `wait` for the program and reports whether it exited 0.
pub fn spawn_as_console_user(
    program: &Path,
    args: &[String],
    wait: std::time::Duration,
) -> io::Result<bool> {
    use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
    let Some(token) = crate::session::console_user_token() else {
        return Ok(false);
    };
    let mut env: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid out pointer and a live primary token; destroyed below on every path.
    unsafe { CreateEnvironmentBlock(&mut env, Some(token.0), false) }.map_err(werr)?;
    let prog = wide(program.as_os_str());
    let mut cmd = wide(OsStr::new(&command_line(&program.to_string_lossy(), args)));
    let mut desktop = wide(OsStr::new("winsta0\\default"));
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: as in `spawn_in_console`; `env` is the block CreateEnvironmentBlock returned.
    let created = unsafe {
        CreateProcessAsUserW(
            Some(token.0),
            PCWSTR(prog.as_ptr()),
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            Some(env.cast_const()),
            PCWSTR::null(),
            &si,
            &mut pi,
        )
    };
    // SAFETY: `env` came from CreateEnvironmentBlock and is freed once.
    unsafe {
        let _ = DestroyEnvironmentBlock(env);
    }
    created.map_err(werr)?;
    let (process, _thread) = (Owned(pi.hProcess), Owned(pi.hThread));
    // SAFETY: live process handle.
    let done = unsafe { WaitForSingleObject(process.0, wait.as_millis() as u32) } == WAIT_OBJECT_0;
    let mut code = 1u32;
    if done {
        // SAFETY: live handle, valid out pointer.
        unsafe { GetExitCodeProcess(process.0, &mut code) }.map_err(werr)?;
    }
    Ok(done && code == 0)
}
