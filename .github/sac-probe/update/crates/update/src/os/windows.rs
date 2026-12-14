//! The Windows side of [`super`].

use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    fn GetDiskFreeSpaceExW(dir: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn CreateMutexW(attributes: *const core::ffi::c_void, owner: i32, name: *const u16) -> *mut core::ffi::c_void;
    fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    fn GetConsoleWindow() -> *mut core::ffi::c_void;
    fn GetConsoleCP() -> u32;
    fn AttachConsole(process: u32) -> i32;
    fn GetCurrentProcess() -> *mut core::ffi::c_void;
    fn IsWow64Process2(process: *mut core::ffi::c_void, process_machine: *mut u16, native_machine: *mut u16) -> i32;
    #[cfg(feature = "faults")]
    fn TerminateProcess(process: *mut core::ffi::c_void, code: u32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(window: *mut core::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    fn IsWindowVisible(window: *mut core::ffi::c_void) -> i32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(window: *mut core::ffi::c_void, verb: *const u16, file: *const u16, parameters: *const u16, directory: *const u16, show: i32) -> isize;
}

const SW_SHOWNORMAL: i32 = 1;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MB_ICONERROR: u32 = 0x10;
const MB_SETFOREGROUND: u32 = 0x1_0000;
const MB_TOPMOST: u32 = 0x4_0000;
const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
/// Access denied, sharing violation, lock violation: what a program that holds the file gives.
const HELD: [i32; 3] = [5, 32, 33];

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain(Some(0)).collect()
}

/// Try `step` again while another program holds the file: `tries` times, 100 ms apart.
fn patient<T>(tries: u32, held: &[i32], mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tried = 0;
    loop {
        match step() {
            Err(e) if tried < tries && e.raw_os_error().is_some_and(|code| held.contains(&code)) => {
                tried += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// `MOVEFILE_WRITE_THROUGH`: the call does not return before the move is on the disk.
pub fn rename(from: &Path, to: &Path, durable: bool) -> io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    let flags = MOVEFILE_REPLACE_EXISTING | if durable { MOVEFILE_WRITE_THROUGH } else { 0 };
    patient(100, &HELD, || match unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    })
}

/// Windows has no flush of a directory. A name is on the disk by [`rename`] or by the flush of
/// its file.
pub fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

pub fn sync_file(path: &Path) -> io::Result<()> {
    File::options().read(true).write(true).open(path)?.sync_all()
}

/// `FlushFileBuffers`: the whole flush. Windows has a call that writes a file to the drive and
/// leaves the cache of the drive alone (`NtFlushBuffersFileEx` with `FLUSH_FLAGS_NO_SYNC`); with
/// 20000 files it made no apply faster on the two Windows systems that were measured.
pub fn write_out(path: &Path) -> io::Result<()> {
    sync_file(path)
}

pub fn write_out_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

/// A sharing violation ends when the other program closes the file: ten tries, one second.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    patient(10, &HELD[1..], || fs::read(path))
}

pub fn free_space(dir: &Path) -> Option<u64> {
    let dir = wide(dir);
    let mut available = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(dir.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(available)
}

pub fn program() -> io::Result<PathBuf> {
    std::env::current_exe()
}

/// The root of the per-user setup.
pub fn home_root() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA").filter(|d| !d.is_empty())?).join("Programs").join("goofi"))
}

/// `IsWow64Process2` names the processor of the machine also to an x64 program that Windows on
/// Arm emulates.
pub fn machine() -> &'static str {
    const AMD64: u16 = 0x8664;
    const ARM64: u16 = 0xAA64;
    let (mut process, mut native) = (0u16, 0u16);
    match unsafe { IsWow64Process2(GetCurrentProcess(), &mut process, &mut native) } {
        0 => std::env::consts::ARCH,
        _ if native == ARM64 => "aarch64",
        _ if native == AMD64 => "x86_64",
        _ => std::env::consts::ARCH,
    }
}

/// The running file moves into `dir`, and a copy with the same bytes takes its name: the copy
/// is not held, so its owner can replace or remove it. A move to another drive is refused (the
/// rename has no copy), and then the file stays held. The files of launchers that ended are
/// removed here; the file of one that runs is held, and stays.
pub fn free_program(dir: &Path) -> io::Result<()> {
    let program = std::env::current_exe()?;
    fs::create_dir_all(dir)?;
    for entry in fs::read_dir(dir)?.flatten() {
        if entry.file_name().to_string_lossy().starts_with("launcher-") {
            let _ = fs::remove_file(entry.path());
        }
    }
    let pid = std::process::id();
    let (copy, away) = (dir.join(format!("launcher-{pid}.copy")), dir.join(format!("launcher-{pid}.exe")));
    fs::copy(&program, &copy)?;
    let moved = move_file(&program, &away).and_then(|()| match move_file(&copy, &program) {
        Err(e) => move_file(&away, &program).and(Err(e)),
        done => done,
    });
    if moved.is_err() {
        let _ = fs::remove_file(&copy);
    }
    moved
}

/// A rename with no wait and no copy: a running program can be renamed, but not on another drive.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    match unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 0) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

/// `file:///C:/x` names `C:/x`.
pub fn file_url_path(rest: &str) -> &str {
    rest.trim_start_matches('/')
}

/// The uninstall key under HKCU: the Apps list and winget read `DisplayVersion` there.
pub fn shown_version(key: &str, version: &str) -> Option<String> {
    let path = format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{key}");
    let done = Command::new("reg.exe").args(["add", &path, "/v", "DisplayVersion", "/t", "REG_SZ", "/d", version, "/f"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
    Some(format!("DisplayVersion {version}: {done:?}"))
}

/// The named mutex that `AppMutex` in goofi.iss names. It lives until this process ends.
pub fn running_mark() {
    let name: Vec<u16> = "goofi-is-running\0".encode_utf16().collect();
    unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
}

/// `ShellExecuteW` with the verb `open`: the shell starts the program that the user chose for
/// the URL. An answer above 32 says that it did.
pub fn open(url: &str) -> io::Result<()> {
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url));
    match unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) } {
        done if done > 32 => Ok(()),
        done => Err(io::Error::other(format!("ShellExecuteW answered {done}"))),
    }
}

/// `CREATE_NO_WINDOW`: the program gets a console that has no window. Its children of the
/// console subsystem share that console, so none of them gets a window either.
pub fn detach(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    command.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
}

/// `GetConsoleCP` answers 0 for a process with no console; `GetConsoleWindow` names the window
/// of the console, if it has one.
pub fn console() -> &'static str {
    unsafe {
        if GetConsoleCP() == 0 {
            return "none";
        }
        let window = GetConsoleWindow();
        match !window.is_null() && IsWindowVisible(window) != 0 {
            true => "window",
            false => "hidden",
        }
    }
}

/// A message box of `user32`: it answers when the user closed it. Windows has no documented
/// time limit for it: a test closes it.
pub fn tell(text: &str, _seconds: f64) -> String {
    let wide = |text: &str| text.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, caption) = (wide(text), wide("goofi"));
    let answer = unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST) };
    format!("MessageBoxW answered {answer}")
}

/// `AttachConsole(ATTACH_PARENT_PROCESS)`.
pub fn attach_parent() {
    unsafe { AttachConsole(u32::MAX) };
}

pub fn exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

/// An abort is a crash report on Windows: this is the end that a kill from outside makes.
#[cfg(feature = "faults")]
pub fn die() -> ! {
    unsafe { TerminateProcess(GetCurrentProcess(), 137) };
    std::process::abort()
}

pub mod stop {
    use std::process::ExitStatus;
    use std::sync::atomic::{AtomicBool, Ordering};

    static ASKED: AtomicBool = AtomicBool::new(false);

    const CTRL_C_EVENT: u32 = 0;
    const CTRL_BREAK_EVENT: u32 = 1;
    /// The exit code of a process that the system's own answer to a console event ended.
    const STATUS_CONTROL_C_EXIT: u32 = 0xC000_013A;

    /// The console gives every event to every process on it, so the child has it by itself.
    /// After Ctrl-C and Ctrl-Break this process lives on and ends with its child. After the
    /// close of the console, a logoff or a shutdown the system ends the process when this
    /// returns, or some seconds later: it waits here, so that the main thread can end first.
    unsafe extern "system" fn take(event: u32) -> i32 {
        // The handler runs in a thread of its own: a test makes it late.
        crate::fault::slow_point("stop-taken");
        ASKED.store(true, Ordering::SeqCst);
        if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        1
    }

    pub fn watch() {
        unsafe { super::SetConsoleCtrlHandler(Some(take), 1) };
    }

    pub fn asked() -> bool {
        ASKED.load(Ordering::SeqCst)
    }

    pub fn child(_pid: u32) {}

    pub fn ended(status: ExitStatus) -> bool {
        status.code() == Some(STATUS_CONTROL_C_EXIT as i32)
    }
}
