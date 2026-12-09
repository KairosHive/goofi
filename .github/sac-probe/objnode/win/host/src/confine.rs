//! The confinement of a node child, with what an ordinary user process may do by default: no
//! privilege, no system setting, no third-party install.
//!
//! - Linux: the child confines itself after it has opened the runtime library and mapped the
//!   region, while it has one thread: `no_new_privs`, a Landlock ruleset with no rule (no file
//!   access, no TCP bind or connect, no abstract unix socket or signal outside its own domain),
//!   and a seccomp allowlist (memory, futex, threads, clocks, read and write on descriptors it
//!   already holds); every other call answers EPERM. `mmap` and `mprotect` with write and execute
//!   together are refused, so the loader's pages stay W^X. No user namespace is used.
//! - macOS: the child calls `sandbox_init` with a deny-default profile that allows the system
//!   libraries, sysctl reads and `dynamic-code-generation` (MAP_JIT).
//! - Windows: the parent starts the child in an AppContainer with no capability (no network, no
//!   user files), in a job object (one process: no process start; killed with the parent), with
//!   the child-process policy, and with only the region's and the bell's handles inherited.
//!   `strict` adds the Win32k lockdown; `acg` adds Arbitrary Code Guard: the BROKEN control,
//!   the loader must then fail.
//!
//! The control of the confinement:
//!
//!   objhost reach <confine> <runtime> <node dir> [input]
//!       the control: a benign probe node (win/node/Reach.rs) in a child: it opens a file in the
//!       home directory, connects to a TCP port of the parent, and starts a process. `open`: all
//!       three succeed; a confinement: all three are refused

use crate::hop;

#[cfg(unix)]
pub type Raw = i32;
#[cfg(windows)]
pub type Raw = win::Handle;

/// How a child is confined.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    /// No confinement: the control.
    Open,
    /// Every layer this system has.
    Box,
    /// Linux: seccomp alone; Landlock alone.
    Seccomp,
    Landlock,
    /// Windows: `box` and the Win32k lockdown; `box` and Arbitrary Code Guard (BROKEN control).
    Strict,
    Acg,
}

impl Level {
    pub fn parse(text: &str) -> Result<Level, String> {
        Ok(match text {
            "open" => Level::Open,
            "box" => Level::Box,
            "seccomp" if cfg!(target_os = "linux") => Level::Seccomp,
            "landlock" if cfg!(target_os = "linux") => Level::Landlock,
            "strict" if cfg!(windows) => Level::Strict,
            "acg" if cfg!(windows) => Level::Acg,
            other => return Err(format!("no confinement `{other}` on this system")),
        })
    }
    pub fn arg(&self) -> &'static str {
        match self {
            Level::Open => "open",
            Level::Box => "box",
            Level::Seccomp => "seccomp",
            Level::Landlock => "landlock",
            Level::Strict => "strict",
            Level::Acg => "acg",
        }
    }
}

/// The descriptors a child keeps through its confinement, by its bell's argument.
pub fn keep_of(bell: &str) -> Vec<i32> {
    bell.strip_prefix("sock:").and_then(|fd| fd.parse().ok()).into_iter().collect()
}

/// Pin this thread to one CPU (Linux); elsewhere nothing.
pub fn pin(cpu: usize) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    // SAFETY: a zeroed set with one bit, for this thread.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(cpu, &mut set);
        if libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set) != 0 {
            return Err(format!("sched_setaffinity {cpu}: {}", std::io::Error::last_os_error()));
        }
    }
    let _ = cpu;
    Ok(())
}

/// A child process of this program.
pub struct Proc {
    #[cfg(unix)]
    child: std::process::Child,
    #[cfg(windows)]
    process: win::Handle,
    #[cfg(windows)]
    job: win::Handle,
}

/// Start this program again with `args`, confined at `level`, inheriting `inherit`.
#[cfg(unix)]
pub fn spawn(args: &[String], _level: Level, _inherit: &[Raw]) -> Result<Proc, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let child = std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).spawn().map_err(|e| format!("spawn the child: {e}"))?;
    Ok(Proc { child })
}

#[cfg(unix)]
impl Proc {
    pub fn alive(&mut self) -> Result<(), String> {
        match self.child.try_wait() {
            Ok(Some(status)) => Err(format!("the child exited: {status}")),
            Ok(None) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn wait(&mut self) -> Result<i32, String> {
        let status = self.child.wait().map_err(|e| e.to_string())?;
        Ok(status.code().unwrap_or_else(|| {
            use std::os::unix::process::ExitStatusExt;
            -status.signal().unwrap_or(0)
        }))
    }
}

#[cfg(unix)]
impl Drop for Proc {
    fn drop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The child's side: apply `level` to this process, keeping the descriptors `keep`. The answer
/// says what was applied, as the kernel reports it back.
#[cfg(target_os = "linux")]
pub fn enter(level: Level, keep: &[i32]) -> Result<String, String> {
    if level == Level::Open {
        return Ok("open: no confinement".into());
    }
    linux::enter(level, keep)
}

#[cfg(target_os = "macos")]
pub fn enter(level: Level, _keep: &[i32]) -> Result<String, String> {
    if level == Level::Open {
        return Ok("open: no confinement".into());
    }
    mac::enter()
}

#[cfg(windows)]
pub fn enter(level: Level, _keep: &[i32]) -> Result<String, String> {
    // Windows confines at the start, in the parent: this reports what the token and job say.
    let _ = level;
    win::report()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::Level;

    fn err(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    const RET_ALLOW: u32 = 0x7fff_0000;
    const RET_ERRNO: u32 = 0x0005_0000;
    const RET_KILL_PROCESS: u32 = 0x8000_0000;
    const LD_W_ABS: u16 = 0x20;
    const JEQ_K: u16 = 0x15;
    #[cfg(target_arch = "x86_64")]
    const JGE_K: u16 = 0x35;
    const JSET_K: u16 = 0x45;
    const AND_K: u16 = 0x54;
    const RET_K: u16 = 0x06;
    #[cfg(target_arch = "x86_64")]
    const ARCH: u32 = 0xC000_003E;
    #[cfg(target_arch = "aarch64")]
    const ARCH: u32 = 0xC000_00B7;
    const OFF_NR: u32 = 0;
    const OFF_ARCH: u32 = 4;
    const fn arg(i: u32) -> u32 {
        16 + 8 * i
    }

    fn op(code: u16, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
        libc::sock_filter { code, jt, jf, k }
    }

    /// Calls a node and the loader make that are allowed as they are.
    fn plain() -> Vec<libc::c_long> {
        let v = vec![
            libc::SYS_read,
            libc::SYS_write,
            libc::SYS_readv,
            libc::SYS_writev,
            libc::SYS_close,
            libc::SYS_futex,
            libc::SYS_munmap,
            libc::SYS_mremap,
            libc::SYS_madvise,
            libc::SYS_brk,
            libc::SYS_rt_sigreturn,
            libc::SYS_rt_sigprocmask,
            libc::SYS_rt_sigaction,
            libc::SYS_sigaltstack,
            libc::SYS_exit,
            libc::SYS_exit_group,
            libc::SYS_gettid,
            libc::SYS_getpid,
            libc::SYS_sched_yield,
            libc::SYS_sched_getaffinity,
            libc::SYS_getrandom,
            libc::SYS_clock_gettime,
            libc::SYS_clock_getres,
            libc::SYS_clock_nanosleep,
            libc::SYS_nanosleep,
            libc::SYS_gettimeofday,
            libc::SYS_set_robust_list,
            libc::SYS_rseq,
            libc::SYS_ppoll,
            libc::SYS_restart_syscall,
            libc::SYS_membarrier,
        ];
        #[cfg(target_arch = "x86_64")]
        let v = [v, vec![libc::SYS_poll]].concat();
        v
    }

    /// The filter: the architecture checked, then one block for each allowed call, then EPERM.
    fn program() -> Vec<libc::sock_filter> {
        let pid = std::process::id();
        let eperm = RET_ERRNO | libc::EPERM as u32;
        let mut p = vec![op(LD_W_ABS, OFF_ARCH, 0, 0), op(JEQ_K, ARCH, 1, 0), op(RET_K, RET_KILL_PROCESS, 0, 0), op(LD_W_ABS, OFF_NR, 0, 0)];
        // x86-64: the x32 numbers are another ABI; none is allowed.
        #[cfg(target_arch = "x86_64")]
        p.extend([op(JGE_K, 0x4000_0000, 0, 1), op(RET_K, RET_KILL_PROCESS, 0, 0)]);
        for nr in plain() {
            p.extend([op(JEQ_K, nr as u32, 0, 1), op(RET_K, RET_ALLOW, 0, 0)]);
        }
        // clone3 passes its flags in memory a filter cannot read: ENOSYS, and glibc uses clone.
        p.extend([op(JEQ_K, libc::SYS_clone3 as u32, 0, 1), op(RET_K, RET_ERRNO | libc::ENOSYS as u32, 0, 0)]);
        // clone: a thread of this process only (CLONE_THREAD); a fork or a spawn is refused.
        p.extend([
            op(JEQ_K, libc::SYS_clone as u32, 0, 4),
            op(LD_W_ABS, arg(0), 0, 0),
            op(JSET_K, libc::CLONE_THREAD as u32, 0, 1),
            op(RET_K, RET_ALLOW, 0, 0),
            op(RET_K, eperm, 0, 0),
        ]);
        // mmap and mprotect: never writable and executable at once.
        for nr in [libc::SYS_mmap, libc::SYS_mprotect] {
            p.extend([
                op(JEQ_K, nr as u32, 0, 5),
                op(LD_W_ABS, arg(2), 0, 0),
                op(AND_K, (libc::PROT_WRITE | libc::PROT_EXEC) as u32, 0, 0),
                op(JEQ_K, (libc::PROT_WRITE | libc::PROT_EXEC) as u32, 0, 1),
                op(RET_K, eperm, 0, 0),
                op(RET_K, RET_ALLOW, 0, 0),
            ]);
        }
        // tgkill: a signal to this process only (abort, a thread's own signal).
        p.extend([
            op(JEQ_K, libc::SYS_tgkill as u32, 0, 4),
            op(LD_W_ABS, arg(0), 0, 0),
            op(JEQ_K, pid, 0, 1),
            op(RET_K, RET_ALLOW, 0, 0),
            op(RET_K, eperm, 0, 0),
        ]);
        // prctl: a thread's name, and two reads of this process's own state.
        let options: [u32; 5] = [libc::PR_SET_NAME as u32, libc::PR_GET_NAME as u32, libc::PR_GET_SECCOMP as u32, libc::PR_GET_NO_NEW_PRIVS as u32, 0x5356_4d41];
        let n = options.len() as u8;
        p.push(op(JEQ_K, libc::SYS_prctl as u32, 0, n + 3));
        p.push(op(LD_W_ABS, arg(0), 0, 0));
        for (i, o) in options.iter().enumerate() {
            p.push(op(JEQ_K, *o, n - i as u8, 0));
        }
        p.extend([op(RET_K, eperm, 0, 0), op(RET_K, RET_ALLOW, 0, 0)]);
        p.push(op(RET_K, eperm, 0, 0));
        p
    }

    #[repr(C)]
    struct Ruleset {
        fs: u64,
        net: u64,
        scoped: u64,
    }

    /// A ruleset that handles every right this kernel knows and grants none. The ABI version.
    fn landlock() -> Result<String, String> {
        // SAFETY: the version query: no attribute, flag LANDLOCK_CREATE_RULESET_VERSION.
        let abi = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<Ruleset>(), 0usize, 1u32) };
        if abi < 1 {
            return Err(err("Landlock is not available"));
        }
        let fs: u64 = match abi {
            1 => (1 << 13) - 1,
            2 => (1 << 14) - 1,
            3 | 4 => (1 << 15) - 1,
            _ => (1 << 16) - 1,
        };
        let net: u64 = if abi >= 4 { 0b11 } else { 0 };
        let scoped: u64 = if abi >= 6 { 0b11 } else { 0 };
        let size = match abi {
            1..=3 => 8,
            4 | 5 => 16,
            _ => 24,
        };
        let attr = Ruleset { fs, net, scoped };
        // SAFETY: an attribute of the size this ABI reads.
        let fd = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, &attr as *const Ruleset, size as usize, 0u32) };
        if fd < 0 {
            return Err(err("landlock_create_ruleset"));
        }
        // SAFETY: the ruleset descriptor made above.
        let r = unsafe { libc::syscall(libc::SYS_landlock_restrict_self, fd as i32, 0u32) };
        // SAFETY: as above.
        unsafe { libc::close(fd as i32) };
        if r != 0 {
            return Err(err("landlock_restrict_self"));
        }
        Ok(format!("landlock ABI {abi} (files: no right; tcp bind and connect: {}; scope abstract-unix and signal: {})", if net != 0 { "denied" } else { "not in this ABI" }, if scoped != 0 { "denied" } else { "not in this ABI" }))
    }

    fn threads() -> usize {
        std::fs::read_to_string("/proc/self/status").ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("Threads:").and_then(|n| n.trim().parse().ok()))).unwrap_or(0)
    }

    pub fn enter(level: Level, keep: &[i32]) -> Result<String, String> {
        // Landlock confines the calling thread and the threads it starts later: one thread now.
        let n = threads();
        if n != 1 {
            return Err(format!("the child has {n} threads before its confinement; it must have 1"));
        }
        // Every descriptor but stdio and the bell: the region is mapped and its descriptor closed.
        let mut from = 3u32;
        let mut keep: Vec<u32> = keep.iter().map(|k| *k as u32).collect();
        keep.sort();
        for k in keep.iter().copied().chain([u32::MAX]) {
            if k > from {
                // SAFETY: closing descriptors of this process.
                unsafe { libc::syscall(libc::SYS_close_range, from, k - 1, 0u32) };
            }
            from = k.saturating_add(1);
        }
        let mut said = Vec::new();
        // SAFETY: prctl with integer arguments.
        if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            return Err(err("PR_SET_NO_NEW_PRIVS"));
        }
        if matches!(level, Level::Box | Level::Landlock) {
            said.push(landlock()?);
        }
        if matches!(level, Level::Box | Level::Seccomp) {
            let prog = program();
            let fprog = libc::sock_fprog { len: prog.len() as u16, filter: prog.as_ptr() as *mut libc::sock_filter };
            // SAFETY: a filter program that lives through the call; TSYNC for any thread.
            let r = unsafe { libc::syscall(libc::SYS_seccomp, libc::SECCOMP_SET_MODE_FILTER, libc::SECCOMP_FILTER_FLAG_TSYNC, &fprog as *const libc::sock_fprog) };
            if r != 0 {
                return Err(format!("seccomp: answer {r}: {}", std::io::Error::last_os_error()));
            }
            said.push(format!("seccomp allowlist of {} calls, {} instructions, every other call EPERM, W+X refused", plain().len() + 6, prog.len()));
        }
        // SAFETY: two reads of this process's state.
        let (nnp, mode) = unsafe { (libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0), libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0)) };
        Ok(format!("{} :: no_new_privs {nnp}, seccomp mode {mode}", said.join(", ")))
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, CStr};

    extern "C" {
        fn sandbox_init(profile: *const c_char, flags: u64, errorbuf: *mut *mut c_char) -> i32;
        fn sandbox_free_error(errorbuf: *mut c_char);
    }

    /// Deny by default; allow what the loaded program still reads and what the loader needs.
    const PROFILE: &CStr = c"(version 1)
(deny default)
(allow file-read* (subpath \"/usr/lib\") (subpath \"/System/Library\") (literal \"/dev/urandom\") (literal \"/dev/random\"))
(allow sysctl-read)
(allow dynamic-code-generation)
(allow signal (target self))
(allow process-info* (target self))
";

    pub fn enter() -> Result<String, String> {
        let mut e: *mut c_char = std::ptr::null_mut();
        // SAFETY: a NUL-terminated profile; flags 0 compiles the text as a profile.
        let r = unsafe { sandbox_init(PROFILE.as_ptr(), 0, &mut e) };
        if r != 0 {
            // SAFETY: the error buffer sandbox_init wrote.
            let why = if e.is_null() { "no reason".to_string() } else { unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned() };
            if !e.is_null() {
                // SAFETY: as above.
                unsafe { sandbox_free_error(e) };
            }
            return Err(format!("sandbox_init: {why}"));
        }
        Ok("sandbox_init: deny default; system libraries, sysctl read, dynamic-code-generation, signals to itself".into())
    }
}

#[cfg(windows)]
pub mod win {
    #![allow(clippy::upper_case_acronyms)]
    use super::{Level, Proc, Raw};
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    pub type Handle = *mut c_void;
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
    pub const WAIT_OBJECT_0: u32 = 0;
    pub const WAIT_TIMEOUT: u32 = 258;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const ATTR_HANDLE_LIST: usize = 0x0002_0002;
    const ATTR_MITIGATION_POLICY: usize = 0x0002_0007;
    const ATTR_SECURITY_CAPABILITIES: usize = 0x0002_0009;
    const ATTR_CHILD_PROCESS_POLICY: usize = 0x0002_000E;
    const CHILD_PROCESS_RESTRICTED: u32 = 0x01;
    const WIN32K_SYSTEM_CALL_DISABLE_ALWAYS_ON: u64 = 1 << 28;
    const EXTENSION_POINT_DISABLE_ALWAYS_ON: u64 = 1 << 32;
    const PROHIBIT_DYNAMIC_CODE_ALWAYS_ON: u64 = 1 << 36;
    const IMAGE_LOAD_NO_REMOTE_ALWAYS_ON: u64 = 1 << 52;
    const JOB_EXTENDED_LIMIT_INFORMATION: i32 = 9;
    const JOB_BASIC_UI_RESTRICTIONS: i32 = 4;
    const LIMIT_ACTIVE_PROCESS: u32 = 0x0000_0008;
    const LIMIT_DIE_ON_UNHANDLED_EXCEPTION: u32 = 0x0000_0400;
    const LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const UI_ALL: u32 = 0xFF;
    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_IS_APP_CONTAINER: i32 = 29;
    const HRESULT_ALREADY_EXISTS: i32 = 0x8007_00B7u32 as i32;
    /// The name of the AppContainer profile node children run in.
    const PROFILE: &str = "goofi.probe.node";

    #[repr(C)]
    pub struct SecurityAttributes {
        pub length: u32,
        pub descriptor: *mut c_void,
        pub inherit: i32,
    }

    #[repr(C)]
    struct StartupInfoW {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: u32,
        y: u32,
        x_size: u32,
        y_size: u32,
        x_chars: u32,
        y_chars: u32,
        fill: u32,
        flags: u32,
        show: u16,
        cb_reserved2: u16,
        reserved2: *mut u8,
        std_in: Handle,
        std_out: Handle,
        std_err: Handle,
    }

    #[repr(C)]
    struct StartupInfoExW {
        info: StartupInfoW,
        attributes: *mut c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        pid: u32,
        tid: u32,
    }

    #[repr(C)]
    struct SecurityCapabilities {
        app_container_sid: *mut c_void,
        capabilities: *mut c_void,
        count: u32,
        reserved: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimit {
        per_process_user_time: i64,
        per_job_user_time: i64,
        flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_processes: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimit {
        basic: BasicLimit,
        io: [u64; 6],
        process_memory: usize,
        job_memory: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateFileMappingW(file: Handle, sa: *const SecurityAttributes, protect: u32, high: u32, low: u32, name: *const u16) -> Handle;
        pub fn MapViewOfFile(section: Handle, access: u32, high: u32, low: u32, len: usize) -> *mut c_void;
        pub fn CreateEventW(sa: *const SecurityAttributes, manual: i32, initial: i32, name: *const u16) -> Handle;
        pub fn SetEvent(event: Handle) -> i32;
        pub fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
        fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
        fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize, value: *const c_void, size: usize, previous: *mut c_void, ret: *mut usize) -> i32;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(
            app: *const u16,
            cmd: *mut u16,
            psa: *const c_void,
            tsa: *const c_void,
            inherit: i32,
            flags: u32,
            env: *const c_void,
            dir: *const u16,
            si: *const StartupInfoExW,
            pi: *mut ProcessInformation,
        ) -> i32;
        fn ResumeThread(thread: Handle) -> u32;
        fn TerminateProcess(process: Handle, code: u32) -> i32;
        fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
        fn CreateJobObjectW(sa: *const c_void, name: *const u16) -> Handle;
        fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn IsProcessInJob(process: Handle, job: Handle, result: *mut i32) -> i32;
        fn GetCurrentProcess() -> Handle;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(token: Handle, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
        fn FreeSid(sid: *mut c_void) -> *mut c_void;
    }

    #[link(name = "userenv")]
    extern "system" {
        fn CreateAppContainerProfile(name: *const u16, display: *const u16, description: *const u16, caps: *const c_void, count: u32, sid: *mut *mut c_void) -> i32;
        fn DeriveAppContainerSidFromAppContainerName(name: *const u16, sid: *mut *mut c_void) -> i32;
    }

    fn err(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    /// The SID of goofi's node AppContainer: the profile is made once for this user, no privilege.
    fn container_sid() -> Result<*mut c_void, String> {
        let name = wide(PROFILE);
        let mut sid = std::ptr::null_mut();
        // SAFETY: NUL-terminated names, no capability.
        let hr = unsafe { CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), name.as_ptr(), std::ptr::null(), 0, &mut sid) };
        if hr == HRESULT_ALREADY_EXISTS {
            // SAFETY: as above.
            let hr = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid) };
            if hr != 0 {
                return Err(format!("DeriveAppContainerSidFromAppContainerName: HRESULT 0x{hr:08x}"));
            }
        } else if hr != 0 {
            return Err(format!("CreateAppContainerProfile: HRESULT 0x{hr:08x}"));
        }
        Ok(sid)
    }

    pub fn spawn(args: &[String], level: Level, inherit: &[Raw]) -> Result<Proc, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut line = format!("\"{}\"", exe.display());
        for a in args {
            line.push_str(&format!(" \"{a}\""));
        }
        let mut cmd = wide(&line);
        let confined = level != Level::Open;
        let count = if confined { 4 } else { 1 };
        let mut size = 0usize;
        // SAFETY: the size query.
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), count, 0, &mut size) };
        let mut buf = vec![0u64; size.div_ceil(8)];
        let list = buf.as_mut_ptr().cast::<c_void>();
        // SAFETY: a buffer of the size asked.
        if unsafe { InitializeProcThreadAttributeList(list, count, 0, &mut size) } == 0 {
            return Err(err("InitializeProcThreadAttributeList"));
        }
        let handles: Vec<Handle> = inherit.to_vec();
        let sid = if confined { container_sid()? } else { std::ptr::null_mut() };
        let caps = SecurityCapabilities { app_container_sid: sid, capabilities: std::ptr::null_mut(), count: 0, reserved: 0 };
        let child_policy = CHILD_PROCESS_RESTRICTED;
        let mitigation: u64 = match level {
            Level::Strict => WIN32K_SYSTEM_CALL_DISABLE_ALWAYS_ON | EXTENSION_POINT_DISABLE_ALWAYS_ON | IMAGE_LOAD_NO_REMOTE_ALWAYS_ON,
            Level::Acg => PROHIBIT_DYNAMIC_CODE_ALWAYS_ON,
            _ => EXTENSION_POINT_DISABLE_ALWAYS_ON,
        };
        let update = |attr: usize, value: *const c_void, len: usize, what: &str| -> Result<(), String> {
            // SAFETY: a live list; the value lives until the list is deleted below.
            match unsafe { UpdateProcThreadAttribute(list, 0, attr, value, len, std::ptr::null_mut(), std::ptr::null_mut()) } {
                0 => Err(err(what)),
                _ => Ok(()),
            }
        };
        let result = (|| -> Result<Proc, String> {
            update(ATTR_HANDLE_LIST, handles.as_ptr().cast(), std::mem::size_of_val(&handles[..]), "the handle list")?;
            if confined {
                update(ATTR_SECURITY_CAPABILITIES, (&caps as *const SecurityCapabilities).cast(), std::mem::size_of::<SecurityCapabilities>(), "the AppContainer")?;
                update(ATTR_CHILD_PROCESS_POLICY, (&child_policy as *const u32).cast(), 4, "the child-process policy")?;
                update(ATTR_MITIGATION_POLICY, (&mitigation as *const u64).cast(), 8, "the mitigation policy")?;
            }
            // SAFETY: zeroed plain data.
            let mut si: StartupInfoExW = unsafe { std::mem::zeroed() };
            si.info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
            si.attributes = list;
            // SAFETY: zeroed plain data.
            let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
            let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW;
            // SAFETY: a mutable command line, the extended startup info, inheritable handles listed.
            if unsafe { CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, flags, std::ptr::null(), std::ptr::null(), &si, &mut pi) } == 0 {
                return Err(err("CreateProcessW"));
            }
            let mut job = std::ptr::null_mut();
            if confined {
                // SAFETY: an unnamed job; limits as plain data; the suspended child assigned before it runs.
                unsafe {
                    job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                    let mut limit = ExtendedLimit::default();
                    limit.basic.flags = LIMIT_ACTIVE_PROCESS | LIMIT_KILL_ON_JOB_CLOSE | LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
                    limit.basic.active_processes = 1;
                    let ui = UI_ALL;
                    let ok = !job.is_null()
                        && SetInformationJobObject(job, JOB_EXTENDED_LIMIT_INFORMATION, (&limit as *const ExtendedLimit).cast(), std::mem::size_of::<ExtendedLimit>() as u32) != 0
                        && SetInformationJobObject(job, JOB_BASIC_UI_RESTRICTIONS, (&ui as *const u32).cast(), 4) != 0
                        && AssignProcessToJobObject(job, pi.process) != 0;
                    if !ok {
                        let why = err("the job object");
                        TerminateProcess(pi.process, 1);
                        CloseHandle(pi.thread);
                        CloseHandle(pi.process);
                        return Err(why);
                    }
                }
            }
            // SAFETY: the child's main thread, suspended.
            unsafe {
                ResumeThread(pi.thread);
                CloseHandle(pi.thread);
            }
            Ok(Proc { process: pi.process, job })
        })();
        // SAFETY: the list initialized above; the SID from the profile call.
        unsafe {
            DeleteProcThreadAttributeList(list);
            if !sid.is_null() {
                FreeSid(sid);
            }
        }
        result
    }

    impl Proc {
        pub fn alive(&mut self) -> Result<(), String> {
            // SAFETY: a live process handle.
            if unsafe { WaitForSingleObject(self.process, 0) } == WAIT_OBJECT_0 {
                return Err(format!("the child exited: {}", self.code()));
            }
            Ok(())
        }
        fn code(&self) -> i32 {
            let mut code = 0u32;
            // SAFETY: a live process handle.
            unsafe { GetExitCodeProcess(self.process, &mut code) };
            code as i32
        }
        pub fn wait(&mut self) -> Result<i32, String> {
            // SAFETY: a live process handle.
            match unsafe { WaitForSingleObject(self.process, 10_000) } {
                WAIT_OBJECT_0 => Ok(self.code()),
                _ => Err("the child did not end within 10 s".into()),
            }
        }
    }

    impl Drop for Proc {
        fn drop(&mut self) {
            // SAFETY: handles of ours; closing the job kills what is left in it.
            unsafe {
                if WaitForSingleObject(self.process, 0) != WAIT_OBJECT_0 {
                    TerminateProcess(self.process, 1);
                }
                CloseHandle(self.process);
                if !self.job.is_null() {
                    CloseHandle(self.job);
                }
            }
        }
    }

    /// What this process's token and job say: whether it is an AppContainer, whether it is in a job.
    pub fn report() -> Result<String, String> {
        let (mut token, mut is_ac, mut ret, mut in_job) = (std::ptr::null_mut(), 0u32, 0u32, 0i32);
        // SAFETY: the current process's token, queried; a u32 answer.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(err("OpenProcessToken"));
            }
            let ok = GetTokenInformation(token, TOKEN_IS_APP_CONTAINER, (&mut is_ac as *mut u32).cast(), 4, &mut ret);
            CloseHandle(token);
            if ok == 0 {
                return Err(err("GetTokenInformation"));
            }
            IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut in_job);
        }
        Ok(format!("token AppContainer {}, in a job {}", is_ac != 0, in_job != 0))
    }
}

#[cfg(windows)]
pub use win::spawn;

/// The reach probe's request to its child: `[u32 n][u32 len]... [bytes]`, the object files.
fn pack(files: &[Vec<u8>]) -> Vec<u8> {
    let mut v = (files.len() as u32).to_le_bytes().to_vec();
    for f in files {
        v.extend((f.len() as u32).to_le_bytes());
    }
    for f in files {
        v.extend(f);
    }
    v
}

/// The object files of a request, checked against its length.
pub fn unpack(req: &[u8]) -> Result<Vec<&[u8]>, String> {
    let n = u32::from_le_bytes(req.get(..4).ok_or("a short request")?.try_into().unwrap()) as usize;
    let mut at = 4 + 4 * n;
    let mut out = Vec::new();
    for i in 0..n {
        let len = u32::from_le_bytes(req.get(4 + 4 * i..8 + 4 * i).ok_or("a short request")?.try_into().unwrap()) as usize;
        out.push(req.get(at..at + len).ok_or("an object past the request's end")?);
        at += len;
    }
    Ok(out)
}

/// Send the object files of `dir` to the child as its HELLO: it links them where it runs.
pub fn send_objects(chan: &mut hop::Channel, dir: &str, alive: hop::Alive<'_>) -> Result<String, String> {
    let req = pack(&crate::probe::read(dir)?);
    chan.region.put_req(0, &req)?;
    let (status, len) = chan.ask(hop::OP_HELLO, req.len(), alive)?;
    let said = String::from_utf8_lossy(&chan.region.take_rep(len)?).into_owned();
    match status {
        0 => Ok(said),
        _ => Err(said),
    }
}

/// The home directory, as std reads it on each system.
fn home() -> Result<std::path::PathBuf, String> {
    std::env::home_dir().ok_or_else(|| "no home directory".into())
}

/// `objhost reach <confine> <runtime> <node dir>`: see the head of this file.
pub fn reach(args: &[&str]) -> Result<String, String> {
    let (level, rt, dir, input) = match args {
        [level, rt, dir] => (level, rt, dir, "0"),
        [level, rt, dir, input] => (level, rt, dir, *input),
        _ => return Err("usage: objhost reach <confine> <runtime> <node dir> [input]".into()),
    };
    input.parse::<f32>().map_err(|_| format!("the input `{input}` is not a number"))?;
    let level = Level::parse(level)?;
    // What the probe node tries: a file in the home directory, a TCP port of this process.
    let file = home()?.join(".goofi-reach-probe");
    std::fs::write(&file, b"goofi reach probe\n").map_err(|e| format!("{}: {e}", file.display()))?;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    // SAFETY (edition 2021: safe): one thread sets the variable before the child starts.
    std::env::set_var("GOOFI_REACH_PORT", port.to_string());
    let bell = if cfg!(windows) { "event" } else { "sock" };
    let mut ends = hop::ends(bell, hop::Mode::Block, 16 << 20)?;
    let mut child_args = vec!["reach-child".to_string(), level.arg().to_string(), input.to_string(), rt.to_string()];
    child_args.append(&mut ends.child_args);
    let mut child = spawn(&child_args, level, &ends.inherit)?;
    let mut alive = || child.alive();
    let answer = send_objects(&mut ends.parent, dir, &mut alive);
    let _ = ends.parent.ask(hop::OP_QUIT, 0, &mut alive);
    let code = child.wait().unwrap_or(-1);
    let _ = std::fs::remove_file(&file);
    drop(listener);
    Ok(format!("reach {} :: {} :: child exit {code}", level.arg(), answer.unwrap_or_else(|e| format!("FAILED in the child: {e}"))))
}

/// `objhost reach-child <confine> <input> <runtime> <region> <bell> <mode>`: open the runtime, confine,
/// take the objects, link them under the grant of every grantable class (the OS is the boundary
/// here, not the grant), call the node once, answer the result.
pub fn reach_child(args: &[&str]) -> Result<String, String> {
    let [level, input, rt, region, bell, mode] = args else {
        return Err("usage: objhost reach-child <confine> <input> <runtime> <region> <bell> <mode>".into());
    };
    let input: f32 = input.parse().map_err(|_| "the input is a number")?;
    let mut chan = hop::child_end(region, bell, mode)?;
    let rt = objload::Runtime::open(&[rt]).map_err(|e| format!("the runtime library: {e}"));
    let applied = enter(Level::parse(level)?, &keep_of(bell));
    let (op, len) = chan.next()?;
    if op != hop::OP_HELLO {
        return Err(format!("the first request was op {op}"));
    }
    let answer = (|| -> Result<String, String> {
        let applied = applied?;
        let rt = rt?;
        // SAFETY: `len` bytes of the request area, checked by `next`.
        let req = unsafe { std::slice::from_raw_parts(chan.region.req(), len) };
        let objects = unpack(req)?;
        let (image, _) = objload::load(&objects, &rt, objload::caps::Caps::grantable()).map_err(|e| format!("the link in memory: {e}"))?;
        let table = image.symbol("probe_node").ok_or("no `probe_node`")?;
        let mut reply = String::from("no answer");
        // SAFETY: `probe_node` is the entry `probe_sdk::export!` defines; the table has the C layout.
        unsafe {
            let table = &*std::mem::transmute::<*const u8, extern "C" fn() -> *const crate::probe::VTable>(table)();
            let node = (table.create)();
            if node.is_null() {
                return Err("the node's constructor panicked".into());
            }
            (table.call)(node, [input].as_ptr(), 1, (&mut reply as *mut String).cast(), crate::probe::give);
            (table.destroy)(node);
        }
        Ok(format!("{applied} :: [file, network, process] -> {reply}"))
    })();
    match answer {
        Ok(text) => chan.reply_text(0, &text)?,
        Err(text) => chan.reply_text(1, &text)?,
    }
    hop::serve(&mut chan, |_, _, _| (1, 0))?;
    Ok(String::new())
}
