//! The Windows side of [`super`].

use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::mem::{size_of, zeroed};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use super::Stop;

type Handle = *mut c_void;

#[repr(C)]
struct Coord {
    x: i16,
    y: i16,
}

/// `STARTUPINFOW`.
#[repr(C)]
struct StartupInfo {
    size: u32,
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
    reserved2_size: u16,
    reserved2: *mut u8,
    input: Handle,
    output: Handle,
    error: Handle,
}

/// `STARTUPINFOEXW`.
#[repr(C)]
struct StartupInfoEx {
    startup: StartupInfo,
    attributes: *mut c_void,
}

/// `PROCESS_INFORMATION`.
#[repr(C)]
struct ProcessInformation {
    process: Handle,
    thread: Handle,
    process_id: u32,
    thread_id: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn AttachConsole(process: u32) -> i32;
    fn FreeConsole() -> i32;
    fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
    fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *const c_void, size: u32) -> i32;
    fn CreatePseudoConsole(size: Coord, input: Handle, output: Handle, flags: u32, console: *mut Handle) -> i32;
    fn ClosePseudoConsole(console: Handle);
    fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
    fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize, value: *const c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> i32;
    fn CreateProcessW(
        application: *const u16,
        command_line: *mut u16,
        process_attributes: *const c_void,
        thread_attributes: *const c_void,
        inherit: i32,
        flags: u32,
        environment: *const c_void,
        directory: *const u16,
        startup: *const StartupInfo,
        information: *mut ProcessInformation,
    ) -> i32;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn GetExitCodeProcess(process: Handle, code: *mut u32) -> i32;
    fn ReadFile(file: Handle, buffer: *mut u8, size: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
    fn WriteFile(file: Handle, buffer: *const u8, size: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn TerminateProcess(process: Handle, code: u32) -> i32;
    fn GetStdHandle(which: u32) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
}

const CREATE_UNICODE_ENVIRONMENT: u32 = 0x400;
const CREATE_NEW_CONSOLE: u32 = 0x10;
const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
const STARTF_USESTDHANDLES: u32 = 0x100;
/// `INVALID_HANDLE_VALUE`.
const INVALID_HANDLE: Handle = -1isize as Handle;
const PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE: usize = 0x0002_0016;
const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
const STD_ERROR_HANDLE: u32 = -12i32 as u32;
const INFINITE: u32 = u32::MAX;
const CTRL_C_EVENT: u32 = 0;
const CTRL_BREAK_EVENT: u32 = 1;
/// The exit code of a process that the system ended for a console event.
const CONTROL_C_EXIT: i32 = 0xC000_013Au32 as i32;

/// A process whose parent ignores Ctrl-C ignores it too. The runner's shell can be such a
/// parent: this takes the test program, and so its children, back to the system's own answer.
pub fn prepare() {
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

pub fn kill(pid: u32) {
    let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output();
}

/// The keys go to a console of its own. The close goes to a pseudoconsole: a console window of
/// a machine with no desktop takes no close message (windows-2025 of round 12), and a terminal
/// program of today closes a pseudoconsole. A second process of this program holds it, starts
/// `program` on it and ends with its exit code.
pub fn terminal(program: &Path, takes: Stop) -> Command {
    match (takes, super::helper()) {
        (Stop::Close, Some(host)) => {
            let mut command = Command::new(host);
            command.arg("--console-host").arg(program).stdin(Stdio::piped());
            command
        }
        _ => {
            let mut command = Command::new(program);
            command.creation_flags(CREATE_NEW_CONSOLE).stdin(Stdio::null());
            command
        }
    }
}

/// A file that is not a program: `ERROR_BAD_EXE_FORMAT` at the start.
pub fn unrunnable(path: &Path) -> std::io::Result<()> {
    std::fs::write(path, [0u8; 64])
}

/// The Start menu shortcut names the entry `goofi-open.exe`.
pub fn icon_is_the_entry() -> bool {
    true
}

pub fn console_windows() -> bool {
    true
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Handle, isize) -> i32, data: isize) -> i32;
    fn EnumChildWindows(parent: Handle, callback: unsafe extern "system" fn(Handle, isize) -> i32, data: isize) -> i32;
    fn GetWindowTextW(window: Handle, text: *mut u16, size: i32) -> i32;
    fn GetClassNameW(window: Handle, text: *mut u16, size: i32) -> i32;
    fn GetWindowThreadProcessId(window: Handle, pid: *mut u32) -> u32;
    fn IsWindowVisible(window: Handle) -> i32;
    fn PostMessageW(window: Handle, message: u32, w: usize, l: isize) -> i32;
}

const WM_CLOSE: u32 = 0x10;

unsafe extern "system" fn collect(window: Handle, data: isize) -> i32 {
    (*(data as *mut Vec<usize>)).push(window as usize);
    1
}

fn text_of(window: Handle, read: unsafe extern "system" fn(Handle, *mut u16, i32) -> i32) -> String {
    let mut buffer = [0u16; 512];
    let n = unsafe { read(window, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

/// The visible top-level windows, by handle.
fn visible() -> Vec<Handle> {
    let mut all: Vec<usize> = Vec::new();
    unsafe { EnumWindows(collect, &mut all as *mut Vec<usize> as isize) };
    all.into_iter().map(|w| w as Handle).filter(|w| unsafe { IsWindowVisible(*w) } != 0).collect()
}

/// `EnumWindows`: each visible top-level window, with the process that owns it, its class and
/// its title.
pub fn windows() -> Vec<String> {
    visible()
        .into_iter()
        .map(|window| {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(window, &mut pid) };
            format!("{:#x} pid {pid} class {} title `{}`", window as usize, text_of(window, GetClassNameW), text_of(window, GetWindowTextW))
        })
        .collect()
}

pub fn sees_messages() -> bool {
    true
}

/// A message box is a window of the class `#32770` with the caption as its title; its text is
/// a child window. `WM_CLOSE` closes a box with one button, as the Esc key does.
pub fn close_message(title: &str) -> Option<String> {
    let window = visible().into_iter().find(|w| text_of(*w, GetClassNameW) == "#32770" && text_of(*w, GetWindowTextW) == title)?;
    let mut children: Vec<usize> = Vec::new();
    unsafe { EnumChildWindows(window, collect, &mut children as *mut Vec<usize> as isize) };
    let texts: Vec<String> = children.into_iter().map(|c| text_of(c as Handle, GetWindowTextW)).filter(|t| !t.is_empty()).collect();
    let closed = unsafe { PostMessageW(window, WM_CLOSE, 0, 0) } != 0;
    Some(format!("{} (closed: {closed})", texts.join(" | ")))
}

pub fn quoted(path: &Path) -> String {
    format!("\"{}\"", path.display())
}

pub const ENTER: &str = "\r";

/// `cmd.exe` on a pseudoconsole of this process.
pub struct Shell {
    console: usize,
    process: usize,
    input: usize,
    shown: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
}

impl Shell {
    pub fn start(env: &[(String, String)]) -> Result<Shell, String> {
        let failed = |what: &str| format!("{what}: {}", std::io::Error::last_os_error());
        // The environment block: this process's, with `env` over it, sorted by name.
        let mut all: std::collections::BTreeMap<String, (String, String)> = std::env::vars().map(|(k, v)| (k.to_uppercase(), (k, v))).collect();
        all.extend(env.iter().map(|(k, v)| (k.to_uppercase(), (k.clone(), v.clone()))));
        let mut block: Vec<u16> = all.values().flat_map(|(k, v)| format!("{k}={v}\0").encode_utf16().collect::<Vec<u16>>()).collect();
        block.push(0);
        let mut line: Vec<u16> = format!("cmd.exe /D /Q /K prompt {}$S", super::PROMPT.replace('>', "$G")).encode_utf16().chain([0]).collect();
        unsafe {
            let (mut input, mut input_end, mut output_end, mut output): (Handle, Handle, Handle, Handle) = (null_mut(), null_mut(), null_mut(), null_mut());
            if CreatePipe(&mut input, &mut input_end, null(), 0) == 0 || CreatePipe(&mut output_end, &mut output, null(), 0) == 0 {
                return Err(failed("CreatePipe"));
            }
            let mut console: Handle = null_mut();
            // Wide enough that no line of a test is broken.
            let result = CreatePseudoConsole(Coord { x: 1000, y: 50 }, input, output, 0, &mut console);
            if result != 0 {
                return Err(format!("CreatePseudoConsole: {result:#x}"));
            }
            CloseHandle(input);
            CloseHandle(output);
            let mut size = 0usize;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
            let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
            if InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut size) == 0 {
                return Err(failed("InitializeProcThreadAttributeList"));
            }
            if UpdateProcThreadAttribute(list.as_mut_ptr().cast(), 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, console, size_of::<Handle>(), null_mut(), null_mut()) == 0 {
                return Err(failed("UpdateProcThreadAttribute"));
            }
            let mut startup: StartupInfoEx = zeroed();
            startup.startup.size = size_of::<StartupInfoEx>() as u32;
            // With no handles named, a console program gets the standard handles of this process
            // where they are not a console (a pipe on a CI runner), and the shell writes there
            // and not to the pseudoconsole. Invalid handles leave the pseudoconsole's in place.
            startup.startup.flags = STARTF_USESTDHANDLES;
            startup.startup.input = INVALID_HANDLE;
            startup.startup.output = INVALID_HANDLE;
            startup.startup.error = INVALID_HANDLE;
            startup.attributes = list.as_mut_ptr().cast();
            let mut started: ProcessInformation = zeroed();
            if CreateProcessW(null(), line.as_mut_ptr(), null(), null(), 0, EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT, block.as_ptr().cast(), null(), &startup.startup, &mut started) == 0 {
                return Err(failed("CreateProcessW cmd.exe"));
            }
            CloseHandle(started.thread);
            let shown = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let (kept, from) = (shown.clone(), output_end as usize);
            std::thread::spawn(move || {
                let (mut buffer, mut read) = ([0u8; 4096], 0u32);
                while ReadFile(from as Handle, buffer.as_mut_ptr(), buffer.len() as u32, &mut read, null_mut()) != 0 && read > 0 {
                    kept.lock().expect("the screen").extend_from_slice(&buffer[..read as usize]);
                }
            });
            Ok(Shell { console: console as usize, process: started.process as usize, input: input_end as usize, shown })
        }
    }

    pub fn write(&mut self, text: &str) -> Result<(), String> {
        let mut written = 0u32;
        match unsafe { WriteFile(self.input as Handle, text.as_ptr(), text.len() as u32, &mut written, null_mut()) } {
            0 => Err(format!("type on the pseudoconsole: {}", std::io::Error::last_os_error())),
            _ => Ok(()),
        }
    }

    pub fn shown(&self) -> Vec<u8> {
        self.shown.lock().expect("the screen").clone()
    }
}

/// The close of the pseudoconsole ends the shell and every program on it, as the close of a
/// tab of a terminal does.
impl Drop for Shell {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.input as Handle);
            ClosePseudoConsole(self.console as Handle);
            if WaitForSingleObject(self.process as Handle, 10_000) != 0 {
                TerminateProcess(self.process as Handle, 1);
            }
            CloseHandle(self.process as Handle);
        }
    }
}

/// The system calls a console handler in a new thread of the process.
pub fn handler_is_a_thread() -> bool {
    true
}

/// A key goes to the processes of one console, from a process on that console: this program
/// starts itself once more, and that process joins the console of the launcher. The close is a
/// line to the process that holds the pseudoconsole.
pub fn ask(launcher: &Child, stop: Stop) -> Result<(), String> {
    let event = match stop {
        Stop::Interrupt => "c",
        Stop::Quit => "break",
        Stop::Close => {
            let mut host = launcher.stdin.as_ref().ok_or("the launcher was not started on a pseudoconsole")?;
            return host.write_all(b"close\n").map_err(|e| format!("tell the console host to close: {e}"));
        }
    };
    let program = super::helper().ok_or("os::prepare was not called")?;
    let done = Command::new(program).args(["--console-event", &launcher.id().to_string(), event]).stdin(Stdio::null()).output().map_err(|e| format!("start the console helper: {e}"))?;
    match done.status.success() {
        true => Ok(()),
        false => Err(format!("the console helper could not give `{event}`: {}", String::from_utf8_lossy(&done.stderr).trim())),
    }
}

/// Start a process that only waits, on a pseudoconsole, and close that console as a case does.
/// The system ends the process, with its code for a console event, if the means works.
pub fn can_close() -> Result<(), String> {
    let program = super::helper().ok_or("os::prepare was not called")?;
    let mut waiter = terminal(program, Stop::Close);
    waiter.args(["--console-event", "0", "wait"]).stdout(Stdio::piped());
    let mut waiter = waiter.spawn().map_err(|e| format!("start a process on a pseudoconsole: {e}"))?;
    let mut said = String::new();
    let heard = waiter.stdout.take().map(BufReader::new).and_then(|mut out| out.read_line(&mut said).ok().map(|_| out));
    let given = match said.trim() == "waits" {
        true => ask(&waiter, Stop::Close),
        false => Err("the process on the pseudoconsole did not start".to_string()),
    };
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(10) && matches!(waiter.try_wait(), Ok(None)) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let code = waiter.try_wait().ok().flatten().and_then(|status| status.code());
    let _ = waiter.kill();
    let _ = waiter.wait();
    drop(heard);
    match (given, code) {
        (Ok(()), Some(CONTROL_C_EXIT)) => Ok(()),
        (Ok(()), Some(code)) => Err(format!("the close of a pseudoconsole on this machine ended a process on it with the code {code:#x}, not with the code of a console event")),
        (Ok(()), None) => Err("the close of a pseudoconsole on this machine did not end a process on it in 10 s".to_string()),
        (Err(e), _) => Err(e),
    }
}

/// The system's own answer to every console event ends the process.
pub fn ends_a_plain_launcher(_stop: Stop) -> bool {
    true
}

unsafe extern "system" fn swallow(_event: u32) -> i32 {
    1
}

pub fn console_event(pid: u32, event: &str) -> u8 {
    let failed = |what: &str| {
        eprintln!("{what}: {}", std::io::Error::last_os_error());
        3
    };
    if event == "wait" {
        println!("waits");
        std::thread::sleep(Duration::from_secs(30));
        return 0;
    }
    unsafe {
        FreeConsole();
        if AttachConsole(pid) == 0 {
            return failed("AttachConsole");
        }
        // This process is on the console too: it lives through the event that it gives.
        SetConsoleCtrlHandler(Some(swallow), 1);
        let code = if event == "c" { CTRL_C_EVENT } else { CTRL_BREAK_EVENT };
        if GenerateConsoleCtrlEvent(code, 0) == 0 {
            return failed("GenerateConsoleCtrlEvent");
        }
        // The event reaches this process as it reaches the others: then it is given.
        std::thread::sleep(Duration::from_millis(300));
        FreeConsole();
    }
    0
}

/// The command line of `words`: each in quotes. A word that quotes cannot hold is refused.
fn command_line(words: &[String]) -> Option<Vec<u16>> {
    let plain = |word: &String| !word.contains('"') && !word.ends_with('\\');
    let quoted: Vec<String> = words.iter().map(|word| format!("\"{word}\"")).collect();
    (!words.is_empty() && words.iter().all(plain)).then(|| quoted.join(" ").encode_utf16().chain([0]).collect())
}

pub fn console_host(words: &[String]) -> i32 {
    let failed = |what: &str| {
        eprintln!("update-matrix: {what}: {}", std::io::Error::last_os_error());
        3
    };
    let Some(mut line) = command_line(words) else {
        eprintln!("update-matrix: --console-host takes a command of plain words");
        return 2;
    };
    unsafe {
        let (mut input, mut input_end, mut output_end, mut output): (Handle, Handle, Handle, Handle) = (null_mut(), null_mut(), null_mut(), null_mut());
        if CreatePipe(&mut input, &mut input_end, null(), 0) == 0 || CreatePipe(&mut output_end, &mut output, null(), 0) == 0 {
            return failed("CreatePipe");
        }
        let mut console: Handle = null_mut();
        let result = CreatePseudoConsole(Coord { x: 80, y: 25 }, input, output, 0, &mut console);
        if result != 0 {
            eprintln!("update-matrix: CreatePseudoConsole: {result:#x}");
            return 3;
        }
        // The console has its own handles of the two ends that it uses.
        CloseHandle(input);
        CloseHandle(output);
        let mut size = 0usize;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())];
        if InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut size) == 0 {
            return failed("InitializeProcThreadAttributeList");
        }
        if UpdateProcThreadAttribute(list.as_mut_ptr().cast(), 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, console, size_of::<Handle>(), null_mut(), null_mut()) == 0 {
            return failed("UpdateProcThreadAttribute");
        }
        // The command is on the pseudoconsole, and what it says goes where this process says it.
        let mut startup: StartupInfoEx = zeroed();
        startup.startup.size = size_of::<StartupInfoEx>() as u32;
        startup.startup.flags = STARTF_USESTDHANDLES;
        startup.startup.output = GetStdHandle(STD_OUTPUT_HANDLE);
        startup.startup.error = GetStdHandle(STD_ERROR_HANDLE);
        startup.attributes = list.as_mut_ptr().cast();
        let mut started: ProcessInformation = zeroed();
        if CreateProcessW(null(), line.as_mut_ptr(), null(), null(), 1, EXTENDED_STARTUPINFO_PRESENT, null(), null(), &startup.startup, &mut started) == 0 {
            return failed("CreateProcessW");
        }
        // A console that nobody reads stops when its pipe is full.
        let shown = output_end as usize;
        std::thread::spawn(move || {
            let (mut buffer, mut read) = ([0u8; 4096], 0u32);
            while ReadFile(shown as Handle, buffer.as_mut_ptr(), buffer.len() as u32, &mut read, null_mut()) != 0 {}
        });
        // One line on the standard input: close the console, as a terminal program closes a tab.
        let held = console as usize;
        std::thread::spawn(move || {
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).is_ok_and(|read| read > 0) {
                ClosePseudoConsole(held as Handle);
            }
        });
        WaitForSingleObject(started.process, INFINITE);
        let mut code = 0u32;
        if GetExitCodeProcess(started.process, &mut code) == 0 {
            return failed("GetExitCodeProcess");
        }
        // The end of this process closes the console and the end `input_end` that nobody wrote.
        let _ = input_end;
        code as i32
    }
}

/// One line for each process: its id, then its program file.
pub fn programs() -> String {
    let script = "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ExecutablePath)\" }";
    let done = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", script]).stdin(Stdio::null()).output();
    done.map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default()
}
