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

// The system's part, with the same names on each: `Raw` (what a child inherits), `Proc` and
// `spawn` (a child of this program), `enter` (the child's side), `LEVELS` (the levels this
// system has beside `open` and `box`), `BELL` (the bell of the reach probe) and `diag`.
#[cfg(target_os = "linux")]
use linux as os;
#[cfg(target_os = "macos")]
use mac as os;
#[cfg(windows)]
use win as os;
pub use os::{Proc, Raw};

/// Start this program again with `args`, confined at `level`, inheriting `inherit`.
pub fn spawn(args: &[String], level: Level, inherit: &[Raw]) -> Result<Proc, String> {
    os::spawn(args, level, inherit)
}

/// The child's side: apply `level` to this process, keeping the descriptors `keep`. The answer
/// says what was applied, as the system reports it back.
pub fn enter(level: Level, keep: &[i32]) -> Result<String, String> {
    os::enter(level, keep)
}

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
        let level = match text {
            "open" => Some(Level::Open),
            "box" => Some(Level::Box),
            "seccomp" => Some(Level::Seccomp),
            "landlock" => Some(Level::Landlock),
            "strict" => Some(Level::Strict),
            "acg" => Some(Level::Acg),
            _ => None,
        };
        level.filter(|l| matches!(l, Level::Open | Level::Box) || os::LEVELS.contains(l)).ok_or_else(|| format!("no confinement `{text}` on this system"))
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

/// Linux and macOS: a child is a process of std; it confines itself (`enter`).
#[cfg(unix)]
mod unix {
    use super::Level;

    pub type Raw = i32;
    pub const BELL: &str = "sock";

    /// A child process of this program.
    pub struct Proc {
        child: std::process::Child,
    }

    /// Start this program again with `args`, confined at `level`, inheriting `inherit`.
    pub fn spawn(args: &[String], _level: Level, _inherit: &[Raw]) -> Result<Proc, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let child = std::process::Command::new(exe).args(args).stdin(std::process::Stdio::null()).spawn().map_err(|e| format!("spawn the child: {e}"))?;
        Ok(Proc { child })
    }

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

    impl Drop for Proc {
        fn drop(&mut self) {
            if let Ok(None) = self.child.try_wait() {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }

    pub fn diag(_: &[&str]) -> Result<String, String> {
        Err("reach-diag is a diagnostic of the Windows confinement".into())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    pub use super::unix::{diag, spawn, Proc, Raw, BELL};
    use super::Level;

    pub const LEVELS: &[Level] = &[Level::Seccomp, Level::Landlock];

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

    /// The child's side: apply `level` to this process, keeping the descriptors `keep`. The
    /// answer says what was applied, as the kernel reports it back.
    pub fn enter(level: Level, keep: &[i32]) -> Result<String, String> {
        if level == Level::Open {
            return Ok("open: no confinement".into());
        }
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
    pub use super::unix::{diag, spawn, Proc, Raw, BELL};
    use super::Level;
    use std::ffi::{c_char, CStr};

    pub const LEVELS: &[Level] = &[];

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

    /// The child's side: apply `level` to this process. The answer says what was applied.
    pub fn enter(level: Level, _keep: &[i32]) -> Result<String, String> {
        if level == Level::Open {
            return Ok("open: no confinement".into());
        }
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
    use super::Level;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;

    pub type Handle = *mut c_void;
    pub type Raw = Handle;
    pub const LEVELS: &[Level] = &[Level::Strict, Level::Acg];
    pub const BELL: &str = "event";

    /// A child process of this program.
    pub struct Proc {
        process: Handle,
        job: Handle,
    }

    /// The child's side. Windows confines at the start, in the parent: this reports what the
    /// token and the job say.
    pub fn enter(_level: Level, _keep: &[i32]) -> Result<String, String> {
        report()
    }
    pub const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
    pub const PAGE_READWRITE: u32 = 0x04;
    pub const FILE_MAP_ALL_ACCESS: u32 = 0x000F_001F;
    pub const WAIT_OBJECT_0: u32 = 0;
    pub const WAIT_TIMEOUT: u32 = 258;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // r7/I: no console at all, standard handles given, a child's view of its start.
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    const FILE_TYPE_DISK: u32 = 1;
    const FILE_TYPE_CHAR: u32 = 2;
    const FILE_TYPE_PIPE: u32 = 3;
    const DUPLICATE_SAME_ACCESS: u32 = 2;
    const HANDLE_FLAG_INHERIT: u32 = 1;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
    const GENERIC_ALL: u32 = 0x1000_0000;
    const SE_FILE_OBJECT: u32 = 1;
    const SE_WINDOW_OBJECT: u32 = 7;
    const DACL_SECURITY_INFORMATION: u32 = 4;
    const UOI_FLAGS: i32 = 1;
    const UOI_NAME: i32 = 2;
    const WSF_VISIBLE: u32 = 1;
    const TOKEN_USER: i32 = 1;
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
        // r7/I
        fn GetStdHandle(which: u32) -> Handle;
        fn GetFileType(file: Handle) -> u32;
        fn DuplicateHandle(from: Handle, handle: Handle, to: Handle, out: *mut Handle, access: u32, inherit: i32, options: u32) -> i32;
        fn CreatePipe(read: *mut Handle, write: *mut Handle, sa: *const SecurityAttributes, size: u32) -> i32;
        fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
        fn ReadFile(file: Handle, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
        fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn GetCurrentThreadId() -> u32;
        fn GetConsoleWindow() -> Handle;
        fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
        fn LocalFree(mem: *mut c_void) -> *mut c_void;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
        fn GetTokenInformation(token: Handle, class: i32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
        fn FreeSid(sid: *mut c_void) -> *mut c_void;
        // r7/I
        fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(text: *const u16, revision: u32, sd: *mut *mut c_void, len: *mut u32) -> i32;
        fn ConvertSecurityDescriptorToStringSecurityDescriptorW(sd: *mut c_void, revision: u32, info: u32, text: *mut *mut u16, len: *mut u32) -> i32;
        fn GetSecurityInfo(handle: Handle, kind: u32, info: u32, owner: *mut c_void, group: *mut c_void, dacl: *mut c_void, sacl: *mut c_void, sd: *mut *mut c_void) -> u32;
        fn GetNamedSecurityInfoW(name: *const u16, kind: u32, info: u32, owner: *mut c_void, group: *mut c_void, dacl: *mut c_void, sacl: *mut c_void, sd: *mut *mut c_void) -> u32;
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
    /// The flag says whether this call made the profile (true) or found it (false). // r7/I
    fn container_sid() -> Result<(*mut c_void, bool), String> {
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
            return Ok((sid, false));
        } else if hr != 0 {
            return Err(format!("CreateAppContainerProfile: HRESULT 0x{hr:08x}"));
        }
        Ok((sid, true))
    }

    /// How a child gets a console. // r7/I
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Console {
        /// `CREATE_NO_WINDOW`: a new console with no window. The child's kernelbase starts a
        /// `conhost.exe` for it as it loads.
        NoWindow,
        /// `DETACHED_PROCESS`: no console, so no `conhost.exe`.
        Detached,
        /// No flag: the child attaches to this process's console, if it has one.
        Inherit,
    }

    /// What a child's standard handles are. // r7/I
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Std {
        /// No `STARTF_USESTDHANDLES`: what Windows chooses.
        Unset,
        /// `STARTF_USESTDHANDLES` with three null handles.
        Null,
        /// Input null; output and error are this process's own, when they are a pipe or a file.
        Parent,
        /// Input null; output and error are this inheritable handle.
        Pipe(Handle),
    }

    /// The job a child is put in before it runs. // r7/I
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub struct Job {
        /// One active process.
        pub one: bool,
        /// Every UI restriction.
        pub ui: bool,
    }

    /// Everything a start of a child sets, one field for each layer. // r7/I
    pub struct Spec {
        pub container: bool,
        pub child_policy: bool,
        pub mitigation: u64,
        pub job: Option<Job>,
        pub console: Console,
        pub std: Std,
        pub cwd: Option<String>,
        pub desktop: Option<String>,
        pub inherit: Vec<Handle>,
    }

    /// The start of a child at `level`. // r7/I
    pub fn level_spec(level: Level, inherit: &[Raw]) -> Spec {
        let confined = level != Level::Open;
        let mitigation: u64 = match level {
            Level::Open => 0,
            Level::Strict => WIN32K_SYSTEM_CALL_DISABLE_ALWAYS_ON | EXTENSION_POINT_DISABLE_ALWAYS_ON | IMAGE_LOAD_NO_REMOTE_ALWAYS_ON,
            Level::Acg => PROHIBIT_DYNAMIC_CODE_ALWAYS_ON,
            _ => EXTENSION_POINT_DISABLE_ALWAYS_ON,
        };
        Spec {
            container: confined,
            child_policy: confined,
            mitigation,
            job: confined.then_some(Job { one: true, ui: true }),
            // r7/I: a confined child has no console. With CREATE_NO_WINDOW the child's kernelbase
            // starts a conhost.exe as it loads; the child-process policy refuses it and the child
            // dies before `main` with STATUS_DLL_INIT_FAILED (CI run 27: 0xC0000142 on every
            // confined level). Its output and error are the parent's pipes or files, input none.
            console: if confined { Console::Detached } else { Console::NoWindow },
            std: if confined { Std::Parent } else { Std::Unset },
            cwd: None,
            desktop: None,
            inherit: inherit.to_vec(),
        }
    }

    pub fn spawn(args: &[String], level: Level, inherit: &[Raw]) -> Result<Proc, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut line = format!("\"{}\"", exe.display());
        for a in args {
            line.push_str(&format!(" \"{a}\""));
        }
        start(&line, &level_spec(level, inherit))
    }

    /// Start the command line `line` as `spec` says, suspended until its job holds it. // r7/I
    pub fn start(line: &str, spec: &Spec) -> Result<Proc, String> {
        let mut cmd = wide(line);
        // The parent's output and error, duplicated inheritable for this start alone.
        let mut dups: Vec<Handle> = Vec::new();
        let (std_out, std_err) = match spec.std {
            Std::Unset | Std::Null => (std::ptr::null_mut(), std::ptr::null_mut()),
            Std::Pipe(h) => (h, h),
            Std::Parent => {
                let mut two = [std::ptr::null_mut(); 2];
                for (i, which) in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].into_iter().enumerate() {
                    // SAFETY: this process's own standard handle, queried and duplicated.
                    unsafe {
                        let h = GetStdHandle(which);
                        if h.is_null() || h == INVALID_HANDLE_VALUE || !matches!(GetFileType(h), FILE_TYPE_DISK | FILE_TYPE_PIPE) {
                            continue;
                        }
                        let mut d = std::ptr::null_mut();
                        if DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &mut d, 0, 1, DUPLICATE_SAME_ACCESS) != 0 {
                            dups.push(d);
                            two[i] = d;
                        }
                    }
                }
                (two[0], two[1])
            }
        };
        let mut handles: Vec<Handle> = spec.inherit.clone();
        for h in [std_out, std_err] {
            if !h.is_null() && !handles.contains(&h) {
                handles.push(h);
            }
        }
        let close_dups = |dups: &[Handle]| {
            for d in dups {
                // SAFETY: duplicates made above, owned here.
                unsafe { CloseHandle(*d) };
            }
        };
        let sid = if spec.container {
            match container_sid() {
                Ok((sid, _)) => sid,
                Err(e) => {
                    close_dups(&dups);
                    return Err(e);
                }
            }
        } else {
            std::ptr::null_mut()
        };
        let count = [!handles.is_empty(), spec.container, spec.child_policy, spec.mitigation != 0].iter().filter(|b| **b).count().max(1) as u32;
        let mut size = 0usize;
        // SAFETY: the size query.
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), count, 0, &mut size) };
        let mut buf = vec![0u64; size.div_ceil(8)];
        let list = buf.as_mut_ptr().cast::<c_void>();
        // SAFETY: a buffer of the size asked.
        if unsafe { InitializeProcThreadAttributeList(list, count, 0, &mut size) } == 0 {
            close_dups(&dups);
            return Err(err("InitializeProcThreadAttributeList"));
        }
        let caps = SecurityCapabilities { app_container_sid: sid, capabilities: std::ptr::null_mut(), count: 0, reserved: 0 };
        let child_policy = CHILD_PROCESS_RESTRICTED;
        let mitigation = spec.mitigation;
        let mut cwd = spec.cwd.as_deref().map(wide);
        let mut desktop = spec.desktop.as_deref().map(wide);
        let update = |attr: usize, value: *const c_void, len: usize, what: &str| -> Result<(), String> {
            // SAFETY: a live list; the value lives until the list is deleted below.
            match unsafe { UpdateProcThreadAttribute(list, 0, attr, value, len, std::ptr::null_mut(), std::ptr::null_mut()) } {
                0 => Err(err(what)),
                _ => Ok(()),
            }
        };
        let result = (|| -> Result<Proc, String> {
            if !handles.is_empty() {
                update(ATTR_HANDLE_LIST, handles.as_ptr().cast(), std::mem::size_of_val(&handles[..]), "the handle list")?;
            }
            if spec.container {
                update(ATTR_SECURITY_CAPABILITIES, (&caps as *const SecurityCapabilities).cast(), std::mem::size_of::<SecurityCapabilities>(), "the AppContainer")?;
            }
            if spec.child_policy {
                update(ATTR_CHILD_PROCESS_POLICY, (&child_policy as *const u32).cast(), 4, "the child-process policy")?;
            }
            if mitigation != 0 {
                update(ATTR_MITIGATION_POLICY, (&mitigation as *const u64).cast(), 8, "the mitigation policy")?;
            }
            // SAFETY: zeroed plain data.
            let mut si: StartupInfoExW = unsafe { std::mem::zeroed() };
            si.info.cb = std::mem::size_of::<StartupInfoExW>() as u32;
            si.attributes = list;
            if spec.std != Std::Unset {
                si.info.flags |= STARTF_USESTDHANDLES;
                si.info.std_in = std::ptr::null_mut();
                si.info.std_out = std_out;
                si.info.std_err = std_err;
            }
            if let Some(d) = desktop.as_mut() {
                si.info.desktop = d.as_mut_ptr();
            }
            // SAFETY: zeroed plain data.
            let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
            let console = match spec.console {
                Console::NoWindow => CREATE_NO_WINDOW,
                Console::Detached => DETACHED_PROCESS,
                Console::Inherit => 0,
            };
            let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | console;
            let dir = cwd.as_mut().map_or(std::ptr::null(), |d| d.as_ptr());
            let inherit = i32::from(!handles.is_empty());
            // SAFETY: a mutable command line, the extended startup info, inheritable handles listed.
            if unsafe { CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), inherit, flags, std::ptr::null(), dir, &si, &mut pi) } == 0 {
                return Err(err("CreateProcessW"));
            }
            let mut job = std::ptr::null_mut();
            if let Some(kind) = spec.job {
                // SAFETY: an unnamed job; limits as plain data; the suspended child assigned before it runs.
                unsafe {
                    job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                    let mut limit = ExtendedLimit::default();
                    limit.basic.flags = LIMIT_KILL_ON_JOB_CLOSE | LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
                    if kind.one {
                        limit.basic.flags |= LIMIT_ACTIVE_PROCESS;
                        limit.basic.active_processes = 1;
                    }
                    let ui = UI_ALL;
                    let ok = !job.is_null()
                        && SetInformationJobObject(job, JOB_EXTENDED_LIMIT_INFORMATION, (&limit as *const ExtendedLimit).cast(), std::mem::size_of::<ExtendedLimit>() as u32) != 0
                        && (!kind.ui || SetInformationJobObject(job, JOB_BASIC_UI_RESTRICTIONS, (&ui as *const u32).cast(), 4) != 0)
                        && AssignProcessToJobObject(job, pi.process) != 0;
                    if !ok {
                        let why = err("the job object");
                        TerminateProcess(pi.process, 1);
                        CloseHandle(pi.thread);
                        CloseHandle(pi.process);
                        if !job.is_null() {
                            CloseHandle(job);
                        }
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
        close_dups(&dups);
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

    // ---- r7/I: `objhost reach-diag`: why a confined child does not start ----
    //
    //   objhost reach-diag exit                    the minimal child: it ends with 0 at once
    //   objhost reach-diag report                  a child that says what it sees (token, job,
    //                                              session, directories, console, user32)
    //   objhost reach-diag context                 what this process sees: session, window
    //                                              station, desktop, the ACLs a child meets
    //   objhost reach-diag steps <n> (<child> <spec>)...
    //       start each child <n> times as its spec says, one line for each distinct answer.
    //       child: exit | report | cmd (System32\cmd.exe /d /c exit 7). spec: comma-separated
    //       tokens, each adds ONE thing: ac, childpol, job, job-bare, job-one, job-ui, mit-ext,
    //       mit-win32k, mit-noremote, mit-acg, nowindow (default), detached, console, std-null,
    //       std-parent, std-pipe, ev (one inherited event, as the hop's handles), cwd-bin,
    //       cwd-sys, desk-empty, desk-same, desk-private (GIVES the container a new empty
    //       desktop of its own), level:<open|box|strict|acg> (the start `spawn` makes; later
    //       tokens change it), none.

    /// The name of an NTSTATUS a process can end with as it starts.
    fn status_name(code: i32) -> String {
        let name = match code as u32 {
            0xC000_0142 => "STATUS_DLL_INIT_FAILED",
            0xC000_0135 => "STATUS_DLL_NOT_FOUND",
            0xC000_0022 => "STATUS_ACCESS_DENIED",
            0xC000_0005 => "STATUS_ACCESS_VIOLATION",
            0xC000_0409 => "STATUS_STACK_BUFFER_OVERRUN, a fail-fast",
            0xC000_007B => "STATUS_INVALID_IMAGE_FORMAT",
            0xC000_0139 => "STATUS_ENTRYPOINT_NOT_FOUND",
            0xC000_0017 => "STATUS_NO_MEMORY",
            0xC000_012D => "STATUS_COMMITMENT_LIMIT",
            0xC000_0034 => "STATUS_OBJECT_NAME_NOT_FOUND",
            0xC000_00BB => "STATUS_NOT_SUPPORTED",
            0xC000_0001 => "STATUS_UNSUCCESSFUL",
            _ => return format!("{code}"),
        };
        format!("{code} (0x{:08X} {name})", code as u32)
    }

    /// A NUL-terminated wide string.
    ///
    /// # Safety
    /// `p` points to a NUL-terminated UTF-16 string.
    unsafe fn from_wide(p: *const u16) -> String {
        let mut n = 0;
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }

    fn sid_text(sid: *mut c_void) -> String {
        let mut t = std::ptr::null_mut();
        // SAFETY: a valid SID; the string is freed with LocalFree.
        unsafe {
            if ConvertSidToStringSidW(sid, &mut t) == 0 {
                return err("ConvertSidToStringSidW");
            }
            let s = from_wide(t);
            LocalFree(t.cast());
            s
        }
    }

    /// The SID of this process's user, as text.
    fn user_sid() -> Result<String, String> {
        let (mut token, mut ret) = (std::ptr::null_mut(), 0u32);
        let mut buf = vec![0u64; 64];
        // SAFETY: the current process's token; TOKEN_USER begins with the SID pointer.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(err("OpenProcessToken"));
            }
            let ok = GetTokenInformation(token, TOKEN_USER, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut ret);
            CloseHandle(token);
            if ok == 0 {
                return Err(err("GetTokenInformation(TokenUser)"));
            }
            Ok(sid_text(*buf.as_ptr().cast::<*mut c_void>()))
        }
    }

    /// The DACL of a security descriptor as SDDL; the descriptor is freed.
    ///
    /// # Safety
    /// `sd` is a security descriptor from LocalAlloc.
    unsafe fn dacl_text(sd: *mut c_void) -> Result<String, String> {
        let (mut t, mut n) = (std::ptr::null_mut(), 0u32);
        let ok = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, 1, DACL_SECURITY_INFORMATION, &mut t, &mut n);
        LocalFree(sd);
        if ok == 0 {
            return Err(err("ConvertSecurityDescriptorToStringSecurityDescriptorW"));
        }
        let s = from_wide(t);
        LocalFree(t.cast());
        Ok(s)
    }

    fn object_dacl(handle: Handle) -> Result<String, String> {
        let mut sd = std::ptr::null_mut();
        let n = std::ptr::null_mut();
        // SAFETY: a window station or desktop handle of this process.
        unsafe {
            match GetSecurityInfo(handle, SE_WINDOW_OBJECT, DACL_SECURITY_INFORMATION, n, n, n, n, &mut sd) {
                0 => dacl_text(sd),
                e => Err(format!("GetSecurityInfo: os error {e}")),
            }
        }
    }

    fn file_dacl(path: &str) -> Result<String, String> {
        let mut sd = std::ptr::null_mut();
        let n = std::ptr::null_mut();
        // SAFETY: a NUL-terminated path.
        unsafe {
            match GetNamedSecurityInfoW(wide(path).as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, n, n, n, n, &mut sd) {
                0 => dacl_text(sd),
                e => Err(format!("GetNamedSecurityInfoW: os error {e}")),
            }
        }
    }

    /// Whether a DACL has an entry for ALL APPLICATION PACKAGES (SDDL `AC`).
    fn packages(dacl: &Result<String, String>) -> String {
        match dacl {
            Ok(t) if t.contains(";AC)") || t.contains(";S-1-15-2-1)") => "yes".into(),
            Ok(_) => "no".into(),
            Err(e) => format!("unknown ({e})"),
        }
    }

    type CreateDesktopW = unsafe extern "system" fn(*const u16, *const u16, *const c_void, u32, u32, *const SecurityAttributes) -> Handle;
    type CloseDesktop = unsafe extern "system" fn(Handle) -> i32;
    type GetProcessWindowStation = unsafe extern "system" fn() -> Handle;
    type GetThreadDesktop = unsafe extern "system" fn(u32) -> Handle;
    type GetUserObjectInformationW = unsafe extern "system" fn(Handle, i32, *mut c_void, u32, *mut u32) -> i32;

    /// user32, loaded at run time by the diagnostic's parent alone: objhost.exe imports no
    /// user32, so a child never loads it as it starts.
    struct User32 {
        create_desktop: CreateDesktopW,
        close_desktop: CloseDesktop,
        station: GetProcessWindowStation,
        thread_desktop: GetThreadDesktop,
        info: GetUserObjectInformationW,
    }

    fn user32() -> Result<User32, String> {
        // SAFETY: a system library by name; each symbol is cast to its documented signature.
        unsafe {
            let lib = LoadLibraryExW(wide("user32.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if lib.is_null() {
                return Err(err("LoadLibraryExW(user32.dll)"));
            }
            let get = |name: &std::ffi::CStr| -> Result<*mut c_void, String> {
                let p = GetProcAddress(lib, name.as_ptr().cast());
                if p.is_null() {
                    Err(format!("user32 has no {name:?}"))
                } else {
                    Ok(p)
                }
            };
            Ok(User32 {
                create_desktop: std::mem::transmute::<*mut c_void, CreateDesktopW>(get(c"CreateDesktopW")?),
                close_desktop: std::mem::transmute::<*mut c_void, CloseDesktop>(get(c"CloseDesktop")?),
                station: std::mem::transmute::<*mut c_void, GetProcessWindowStation>(get(c"GetProcessWindowStation")?),
                thread_desktop: std::mem::transmute::<*mut c_void, GetThreadDesktop>(get(c"GetThreadDesktop")?),
                info: std::mem::transmute::<*mut c_void, GetUserObjectInformationW>(get(c"GetUserObjectInformationW")?),
            })
        }
    }

    impl User32 {
        fn name(&self, h: Handle) -> String {
            let mut buf = [0u16; 256];
            let mut n = 0u32;
            // SAFETY: a buffer of the size given.
            if unsafe { (self.info)(h, UOI_NAME, buf.as_mut_ptr().cast(), (buf.len() * 2) as u32, &mut n) } == 0 {
                return err("GetUserObjectInformationW(UOI_NAME)");
            }
            let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        }
        fn visible(&self, h: Handle) -> String {
            let mut flags = [0u32; 3];
            let mut n = 0u32;
            // SAFETY: USEROBJECTFLAGS is three 4-byte fields.
            if unsafe { (self.info)(h, UOI_FLAGS, flags.as_mut_ptr().cast(), 12, &mut n) } == 0 {
                return err("GetUserObjectInformationW(UOI_FLAGS)");
            }
            if flags[2] & WSF_VISIBLE != 0 { "visible: interactive" } else { "not visible: a service's or a non-interactive one" }.into()
        }
        fn here(&self) -> (Handle, Handle) {
            // SAFETY: this process's window station and this thread's desktop.
            unsafe { ((self.station)(), (self.thread_desktop)(GetCurrentThreadId())) }
        }
    }

    fn session() -> u32 {
        let mut s = u32::MAX;
        // SAFETY: this process's id; a u32 answer.
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut s) };
        s
    }

    fn handle_kind(which: u32) -> &'static str {
        // SAFETY: a query of this process's standard handle.
        unsafe {
            let h = GetStdHandle(which);
            if h.is_null() {
                return "none";
            }
            if h == INVALID_HANDLE_VALUE {
                return "invalid";
            }
            match GetFileType(h) {
                FILE_TYPE_DISK => "a file",
                FILE_TYPE_CHAR => "a character device (console)",
                FILE_TYPE_PIPE => "a pipe",
                _ => "unknown",
            }
        }
    }

    fn exe_dir() -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        Ok(exe.parent().ok_or("the program has no folder")?.display().to_string())
    }

    fn context() -> Result<String, String> {
        let u = user32()?;
        let (station, desktop) = u.here();
        let (sd, dd) = (object_dacl(station), object_dacl(desktop));
        let mut out = vec![format!(
            "context :: session {}; window station {} ({}), desktop {}; ALL APPLICATION PACKAGES on the station: {}, on the desktop: {}",
            session(),
            u.name(station),
            u.visible(station),
            u.name(desktop),
            packages(&sd),
            packages(&dd)
        )];
        out.push(format!("context station DACL :: {}", sd.unwrap_or_else(|e| e)));
        out.push(format!("context desktop DACL :: {}", dd.unwrap_or_else(|e| e)));
        let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string());
        // Program Files: where a per-machine install puts goofi; its ACL is what such a folder inherits.
        let programs = std::env::var("ProgramFiles").unwrap_or_else(|_| "C:\\Program Files".into());
        for (what, path) in [("current directory", cwd), ("program folder", exe_dir()?), ("Program Files", programs)] {
            let d = file_dacl(&path);
            out.push(format!("context {what} {path} :: ALL APPLICATION PACKAGES: {} :: {}", packages(&d), d.unwrap_or_else(|e| e)));
        }
        let (sid, made) = container_sid()?;
        let text = sid_text(sid);
        // SAFETY: the SID from the profile call.
        unsafe { FreeSid(sid) };
        out.push(format!("context container {PROFILE} :: SID {text}, profile {}", if made { "made by this call" } else { "found, made earlier" }));
        // SAFETY: a query.
        let window = unsafe { !GetConsoleWindow().is_null() };
        out.push(format!("context this process :: console window {window}; stdout {}; stderr {}", handle_kind(STD_OUTPUT_HANDLE), handle_kind(STD_ERROR_HANDLE)));
        Ok(out.join("\n"))
    }

    /// The child's own view, after `main` began.
    fn report_child() -> String {
        let mut s = vec![report().unwrap_or_else(|e| e), format!("session {}", session())];
        let cwd = std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_else(|e| format!("unknown ({e})"));
        let list = |p: &str| std::fs::read_dir(p).map(|_| "listed".to_string()).unwrap_or_else(|e| format!("not listed ({e})"));
        s.push(format!("current directory {cwd} {}", list(".")));
        match exe_dir() {
            Ok(d) => s.push(format!("program folder {}", list(&d))),
            Err(e) => s.push(e),
        }
        s.push(format!("stdout {}, stderr {}", handle_kind(STD_OUTPUT_HANDLE), handle_kind(STD_ERROR_HANDLE)));
        // SAFETY: a query.
        s.push(format!("console window {}", unsafe { !GetConsoleWindow().is_null() }));
        let name = wide(&format!("Local\\goofi-diag-{}", std::process::id()));
        // SAFETY: a named event in the container's own namespace, closed at once.
        unsafe {
            let e = CreateEventW(std::ptr::null(), 0, 0, name.as_ptr());
            if e.is_null() {
                s.push(err("named event in Local"));
            } else {
                CloseHandle(e);
                s.push("named event in Local: made".into());
            }
        }
        // Last: under the Win32k lockdown this load must fail.
        // SAFETY: a system library by name, kept loaded until the process ends.
        let user = unsafe { LoadLibraryExW(wide("user32.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        s.push(if user.is_null() { err("user32.dll") } else { "user32.dll: loaded".into() });
        format!("report :: {}", s.join("; "))
    }

    /// What a step holds while its child runs; closed when the step ends.
    struct Held {
        desktop: Handle,
        close_desktop: Option<CloseDesktop>,
        event: Handle,
        read: Handle,
        write: Handle,
    }

    impl Drop for Held {
        fn drop(&mut self) {
            // SAFETY: handles this step made.
            unsafe {
                for h in [self.event, self.read, self.write] {
                    if !h.is_null() {
                        CloseHandle(h);
                    }
                }
                if let (false, Some(close)) = (self.desktop.is_null(), self.close_desktop) {
                    close(self.desktop);
                }
            }
        }
    }

    static DESKTOPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn inheritable_event(held: &mut Held) -> Result<Handle, String> {
        if held.event.is_null() {
            let sa = SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: std::ptr::null_mut(), inherit: 1 };
            // SAFETY: an unnamed auto-reset event with an inheritable handle.
            held.event = unsafe { CreateEventW(&sa, 0, 0, std::ptr::null()) };
            if held.event.is_null() {
                return Err(err("CreateEventW"));
            }
        }
        Ok(held.event)
    }

    /// A desktop of its own for the container on this window station: its DACL names the
    /// container, this user and SYSTEM, its label is Low. It GIVES the container a desktop.
    fn private_desktop(held: &mut Held) -> Result<String, String> {
        let u = user32()?;
        let (sid, _) = container_sid()?;
        let ac = sid_text(sid);
        // SAFETY: the SID from the profile call.
        unsafe { FreeSid(sid) };
        let sddl = format!("D:(A;;GA;;;{ac})(A;;GA;;;{})(A;;GA;;;SY)S:(ML;;NW;;;LW)", user_sid()?);
        let name = format!("goofi-diag-{}-{}", std::process::id(), DESKTOPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        let mut sd = std::ptr::null_mut();
        // SAFETY: NUL-terminated text; the descriptor is freed below.
        unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide(&sddl).as_ptr(), 1, &mut sd, std::ptr::null_mut()) == 0 {
                return Err(err("ConvertStringSecurityDescriptorToSecurityDescriptorW"));
            }
            let sa = SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: sd, inherit: 0 };
            let h = (u.create_desktop)(wide(&name).as_ptr(), std::ptr::null(), std::ptr::null(), 0, GENERIC_ALL, &sa);
            let why = err("CreateDesktopW");
            LocalFree(sd);
            if h.is_null() {
                return Err(why);
            }
            held.desktop = h;
            held.close_desktop = Some(u.close_desktop);
        }
        Ok(format!("{}\\{name}", u.name(u.here().0)))
    }

    fn parse(text: &str, held: &mut Held) -> Result<Spec, String> {
        let mut spec = Spec { container: false, child_policy: false, mitigation: 0, job: None, console: Console::NoWindow, std: Std::Unset, cwd: None, desktop: None, inherit: Vec::new() };
        for token in text.split(',') {
            match token {
                "none" => {}
                "ac" => spec.container = true,
                "childpol" => spec.child_policy = true,
                "job" => spec.job = Some(Job { one: true, ui: true }),
                "job-bare" => spec.job = Some(Job { one: false, ui: false }),
                "job-one" => spec.job = Some(Job { one: true, ui: false }),
                "job-ui" => spec.job = Some(Job { one: false, ui: true }),
                "mit-ext" => spec.mitigation |= EXTENSION_POINT_DISABLE_ALWAYS_ON,
                "mit-win32k" => spec.mitigation |= WIN32K_SYSTEM_CALL_DISABLE_ALWAYS_ON,
                "mit-noremote" => spec.mitigation |= IMAGE_LOAD_NO_REMOTE_ALWAYS_ON,
                "mit-acg" => spec.mitigation |= PROHIBIT_DYNAMIC_CODE_ALWAYS_ON,
                "nowindow" => spec.console = Console::NoWindow,
                "detached" => spec.console = Console::Detached,
                "console" => spec.console = Console::Inherit,
                "std-null" => spec.std = Std::Null,
                "std-parent" => spec.std = Std::Parent,
                "std-pipe" => {
                    let sa = SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: std::ptr::null_mut(), inherit: 1 };
                    // SAFETY: an anonymous pipe; only the write end stays inheritable.
                    unsafe {
                        if CreatePipe(&mut held.read, &mut held.write, &sa, 0) == 0 {
                            return Err(err("CreatePipe"));
                        }
                        SetHandleInformation(held.read, HANDLE_FLAG_INHERIT, 0);
                    }
                    spec.std = Std::Pipe(held.write);
                }
                "ev" => {
                    let e = inheritable_event(held)?;
                    spec.inherit.push(e);
                }
                "cwd-bin" => spec.cwd = Some(exe_dir()?),
                "cwd-sys" => spec.cwd = Some(format!("{}\\System32", std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))),
                "desk-empty" => spec.desktop = Some(String::new()),
                "desk-same" => {
                    let u = user32()?;
                    let (station, desktop) = u.here();
                    spec.desktop = Some(format!("{}\\{}", u.name(station), u.name(desktop)));
                }
                "desk-private" => spec.desktop = Some(private_desktop(held)?),
                _ => match token.strip_prefix("level:") {
                    Some(level) => {
                        let e = inheritable_event(held)?;
                        spec = level_spec(Level::parse(level)?, &[e]);
                    }
                    None => return Err(format!("no diagnostic token `{token}`")),
                },
            }
        }
        Ok(spec)
    }

    fn read_all(h: Handle) -> String {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let mut n = 0u32;
            // SAFETY: the read end of a pipe this step made; a buffer of the size given.
            if unsafe { ReadFile(h, buf.as_mut_ptr(), buf.len() as u32, &mut n, std::ptr::null_mut()) } == 0 || n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    fn step(child: &str, text: &str) -> Result<String, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?.display().to_string();
        let line = match child {
            "exit" => format!("\"{exe}\" reach-diag exit"),
            "report" => format!("\"{exe}\" reach-diag report"),
            "cmd" => format!("\"{}\\System32\\cmd.exe\" /d /c exit 7", std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())),
            other => return Err(format!("no diagnostic child `{other}`")),
        };
        let mut held = Held { desktop: std::ptr::null_mut(), close_desktop: None, event: std::ptr::null_mut(), read: std::ptr::null_mut(), write: std::ptr::null_mut() };
        let spec = parse(text, &mut held)?;
        let proc = start(&line, &spec)?;
        if !held.write.is_null() {
            // SAFETY: this process's copy of the write end: the read ends when the child's does.
            unsafe { CloseHandle(held.write) };
            held.write = std::ptr::null_mut();
        }
        let reader = (!held.read.is_null()).then(|| {
            let h = held.read as usize;
            std::thread::spawn(move || read_all(h as Handle))
        });
        // SAFETY: a live process handle.
        let code = match unsafe { WaitForSingleObject(proc.process, 5_000) } {
            WAIT_OBJECT_0 => status_name(proc.code()),
            _ => "none: no exit within 5 s, ended".into(),
        };
        drop(proc);
        let said = reader.map(|r| r.join().unwrap_or_default()).unwrap_or_default();
        drop(held);
        let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
        Ok(if said.is_empty() { format!("exit {code}") } else { format!("exit {code} :: said: {said}") })
    }

    fn steps(n: &str, pairs: &[&str]) -> Result<String, String> {
        let n: usize = n.parse().map_err(|_| format!("`{n}` is not a count"))?;
        if pairs.is_empty() || !pairs.len().is_multiple_of(2) {
            return Err("usage: objhost reach-diag steps <n> (<child> <spec>)...".into());
        }
        // The whole run is bounded: a child that hangs costs 5 s a start.
        let begun = std::time::Instant::now();
        for pair in pairs.chunks(2) {
            if begun.elapsed() > std::time::Duration::from_secs(45) {
                println!("steps :: the 45 s budget ended before `{} {}`; that step and the rest did not run", pair[0], pair[1]);
                break;
            }
            let mut answers: Vec<(String, usize)> = Vec::new();
            for _ in 0..n {
                let a = step(pair[0], pair[1]).unwrap_or_else(|e| format!("not started: {e}"));
                match answers.iter_mut().find(|x| x.0 == a) {
                    Some(x) => x.1 += 1,
                    None => answers.push((a, 1)),
                }
            }
            for (a, count) in answers {
                println!("step {} {} :: x{count} {a}", pair[0], pair[1]);
            }
        }
        Ok(String::new())
    }

    pub fn diag(args: &[&str]) -> Result<String, String> {
        match args {
            ["report"] => Ok(report_child()),
            ["context"] => context(),
            ["steps", n, rest @ ..] => steps(n, rest),
            _ => Err("usage: objhost reach-diag exit | report | context | steps <n> (<child> <spec>)...".into()),
        }
    }
}

/// `objhost reach-diag ...`: why a confined child does not start (Windows; see `win`). // r7/I
pub fn reach_diag(args: &[&str]) -> Result<String, String> {
    // The minimal child: it ends before this program does anything of its own.
    if args == ["exit"] {
        std::process::exit(0);
    }
    os::diag(args)
}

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
    let mut ends = hop::ends(os::BELL, hop::Mode::Block, 16 << 20)?;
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
