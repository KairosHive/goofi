//! A node's library on Windows: put in memory as the system's loader does it, because Smart App
//! Control lets that loader open no library that was made on this machine. `rust-lld` has done a
//! linker's work already. What is left is written into a plain buffer, where each access is
//! checked: the sections in their places, the addresses that depend on where the library lies,
//! and its imports. The finished bytes then go into executable memory once.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::process::Command;

/// A library as it lies in memory, its headers first: what of it is made so far.
struct Layout {
    image: Vec<u8>,
    /// Where the optional header is.
    optional: usize,
    /// Each section: its place, its length and its marks.
    sections: Vec<[usize; 3]>,
}

/// `N` bytes of `from` at `at`: a file that is cut short is an error and never a read past its end.
fn at<const N: usize>(from: &[u8], at: usize) -> Result<[u8; N], String> {
    from.get(at..at.saturating_add(N)).and_then(|b| b.try_into().ok()).ok_or_else(|| format!("the library is cut short at {at:#x}"))
}

fn u16_at(from: &[u8], place: usize) -> Result<usize, String> {
    at(from, place).map(|b| u16::from_le_bytes(b) as usize)
}

fn u32_at(from: &[u8], place: usize) -> Result<usize, String> {
    at(from, place).map(|b| u32::from_le_bytes(b) as usize)
}

fn name_at(from: &[u8], place: usize) -> Result<&CStr, String> {
    from.get(place..).and_then(|rest| CStr::from_bytes_until_nul(rest).ok()).ok_or_else(|| format!("no name at {place:#x}"))
}

impl Layout {
    /// The sections of the library `file`, each at its place.
    fn of(file: &[u8]) -> Result<Layout, String> {
        let coff = u32_at(file, 0x3c)? + 4;
        let optional = coff + 20;
        if at(file, coff - 4)? != *b"PE\0\0" || u16_at(file, optional)? != 0x20b {
            return Err("not a 64-bit library of Windows".into());
        }
        let mut layout = Layout { image: vec![0; u32_at(file, optional + 56)?], optional, sections: Vec::new() };
        layout.put(0, file.get(..u32_at(file, optional + 60)?).ok_or("its headers are cut short")?)?;
        let first = optional + u16_at(file, coff + 16)?;
        for section in (0..u16_at(file, coff + 2)?).map(|n| first + n * 40) {
            let word = |n: usize| u32_at(file, section + n);
            let (len, place, held, from) = (word(8)?, word(12)?, word(16)?, word(20)?);
            layout.within(place, len)?;
            layout.put(place, file.get(from..from + held.min(len)).ok_or("a section is cut short")?)?;
            layout.sections.push([place, len, word(36)?]);
        }
        Ok(layout)
    }

    fn within(&self, at: usize, len: usize) -> Result<std::ops::Range<usize>, String> {
        Some(at..at.saturating_add(len)).filter(|range| range.end <= self.image.len()).ok_or_else(|| format!("{at:#x} is outside the library"))
    }

    fn put(&mut self, at: usize, bytes: &[u8]) -> Result<(), String> {
        let range = self.within(at, bytes.len())?;
        self.image[range].copy_from_slice(bytes);
        Ok(())
    }

    /// Where the table `n` of the library is, and how long it is; both are 0 for one it has not.
    fn table(&self, n: usize) -> Result<(usize, usize), String> {
        let entry = self.optional + 112 + n * 8;
        let (place, len) = (u32_at(&self.image, entry)?, u32_at(&self.image, entry + 4)?);
        self.within(place, len).map(|_| (place, len))
    }

    /// Correct each address in the library for `base`, where it will lie.
    fn relocate(&mut self, base: u64) -> Result<(), String> {
        let moved = base.wrapping_sub(u64::from_le_bytes(at(&self.image, self.optional + 24)?));
        let (mut block, len) = self.table(5)?;
        let end = block + len;
        while block < end {
            let (page, size) = (u32_at(&self.image, block)?, u32_at(&self.image, block + 4)?.max(8));
            for entry in (block + 8..block + size).step_by(2) {
                let entry = u16_at(&self.image, entry)?;
                match entry >> 12 {
                    0 => {}
                    10 => {
                        let place = page + (entry & 0xfff);
                        let address = u64::from_le_bytes(at(&self.image, place)?).wrapping_add(moved);
                        self.put(place, &address.to_le_bytes())?;
                    }
                    kind => return Err(format!("an address of kind {kind}, which no 64-bit library has")),
                }
            }
            block += size;
        }
        Ok(())
    }

    /// Fill in the address of each name that the library imports, as `find` answers it.
    fn import(&mut self, find: impl Fn(&CStr) -> Option<usize>) -> Result<(), String> {
        let (mut from, _) = self.table(1)?;
        while from != 0 && u32_at(&self.image, from + 12)? != 0 {
            let (names, slots) = (u32_at(&self.image, from)?, u32_at(&self.image, from + 16)?);
            for n in 0.. {
                let entry = u64::from_le_bytes(at(&self.image, names + n * 8)?) as usize;
                if entry == 0 {
                    break;
                }
                // Behind two bytes of a hint.
                let name = name_at(&self.image, entry + 2)?;
                let address = find(name).ok_or_else(|| match name.to_bytes() {
                    b"_tls_index" => "a node has no `thread_local!` value of its own on Windows: keep it in the node".to_string(),
                    _ => format!("neither goofi's runtime library nor Windows has `{}`", name.to_string_lossy()),
                })?;
                self.put(slots + n * 8, &address.to_le_bytes())?;
            }
            from += 20;
        }
        Ok(())
    }

    /// Each name that the library exports, and its place.
    fn exports(&self) -> Result<Vec<(CString, usize)>, String> {
        let (table, image) = (self.table(0)?.0, &self.image);
        let (places, names, order) = (u32_at(image, table + 28)?, u32_at(image, table + 32)?, u32_at(image, table + 36)?);
        let one = |n: usize| {
            let place = u32_at(image, places + u16_at(image, order + n * 2)? * 4)?;
            Ok((name_at(image, u32_at(image, names + n * 4)?)?.to_owned(), self.within(place, 1)?.start))
        };
        (0..u32_at(image, table + 24)?).map(one).collect()
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn VirtualAlloc(at: *const c_void, len: usize, kind: u32, access: u32) -> *mut u8;
    fn VirtualProtect(at: *const u8, len: usize, access: u32, was: *mut u32) -> i32;
    fn FlushInstructionCache(process: *const c_void, at: *const u8, len: usize) -> i32;
    fn GetCurrentProcess() -> *const c_void;
    fn RtlAddFunctionTable(table: *const u8, count: u32, base: u64) -> u8;
    fn GetModuleHandleA(name: *const c_char) -> *const c_void;
    fn GetProcAddress(library: *const c_void, name: *const c_char) -> usize;
}

const RESERVE_AND_COMMIT: u32 = 0x3000;
const READ: u32 = 0x02;
const WRITE: u32 = 0x04;
const EXECUTE: u32 = 0x20;

/// The class of a symbol that other objects see.
const EXTERNAL: u8 = 2;

/// The size of one entry of the unwind table.
const UNWIND: usize = if cfg!(target_arch = "aarch64") { 8 } else { 12 };

/// The address of each name that a node's library exports.
pub(crate) type Image = &'static [(CString, usize)];

/// Put the library `path` in memory for the life of the process.
pub(crate) fn open(path: &Path) -> Result<Image, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let bytes = std::fs::read(path).map_err(|e| format!("{name}: {e}"))?;
    map(&bytes, system_name).map(|names| &*names.leak()).map_err(|why| format!("{name}: could not load: {why}"))
}

/// The entry `name` of `image` as the function type `F`.
/// # Safety
/// `F` is the entry's real signature and calling convention.
pub(crate) unsafe fn symbol<F: Copy>(image: Image, name: &CStr) -> Result<F, String> {
    let (_, address) = image.iter().find(|(known, _)| known.as_c_str() == name).ok_or_else(|| format!("no `{}` symbol", name.to_string_lossy()))?;
    Ok(std::mem::transmute_copy(address))
}

/// The address of `name` in the runtime library, else in the libraries of Windows that the
/// compiler and the inline code of std call: the C runtime, and the system.
fn system_name(name: &CStr) -> Option<usize> {
    const LIBRARIES: [&CStr; 7] = [c"goofi_rt.dll", c"ucrtbase.dll", c"kernel32.dll", c"kernelbase.dll", c"ws2_32.dll", c"bcryptprimitives.dll", c"ntdll.dll"];
    // All are in the process: the program itself runs on the C runtime, and std on the others.
    // SAFETY: NUL-terminated names.
    LIBRARIES.iter().map(|library| unsafe { GetProcAddress(GetModuleHandleA(library.as_ptr()), name.as_ptr()) }).find(|address| *address != 0)
}

/// Put the library `file` in memory for the life of the process, each name that it imports at the
/// address that `find` answers. Gives the address of each name that it exports.
fn map(file: &[u8], find: impl Fn(&CStr) -> Option<usize>) -> Result<Vec<(CString, usize)>, String> {
    let refused = |what: &str| format!("Windows refused {what}: {}", std::io::Error::last_os_error());
    let mut layout = Layout::of(file)?;
    let len = layout.image.len();
    // SAFETY: new pages of this process.
    let base = unsafe { VirtualAlloc(std::ptr::null(), len, RESERVE_AND_COMMIT, WRITE) };
    if base.is_null() {
        return Err(refused("the memory"));
    }
    layout.relocate(base as u64)?;
    layout.import(find)?;
    // SAFETY: the pages above are as long as the image, and nothing else knows them yet.
    unsafe { std::ptr::copy_nonoverlapping(layout.image.as_ptr(), base, len) };
    for [place, len, marks] in layout.sections.iter().copied() {
        let access = if marks & 0x2000_0000 != 0 { EXECUTE } else if marks & 0x8000_0000 != 0 { WRITE } else { READ };
        // SAFETY: the pages of one section, which `Layout::of` found to lie in the image.
        if unsafe { VirtualProtect(base.add(place), len, access, &mut 0) } == 0 {
            return Err(refused("the access of a page"));
        }
    }
    let (unwind, size) = layout.table(3)?;
    // SAFETY: the image is whole and stays for good: its code may run, and its unwind table be read.
    unsafe {
        FlushInstructionCache(GetCurrentProcess(), base, len);
        if size > 0 && RtlAddFunctionTable(base.add(unwind), (size / UNWIND) as u32, base as u64) == 0 {
            return Err(refused("the unwind table"));
        }
    }
    Ok(layout.exports()?.into_iter().map(|(name, place)| (name, base as usize + place)).collect())
}

/// Tell `link` of the names in `objects`: it exports each of goofi's that they define, and leaves
/// open what they only call. An import library, which `lld` writes beside `library`, stands for all
/// of that, and [`open`] finds each name.
pub(crate) fn names(lld: &Path, objects: &[PathBuf], runtime: &Path, library: &Path, link: &mut Command) -> Result<(), String> {
    let mut open = std::collections::BTreeSet::new();
    for object in objects {
        let bytes = std::fs::read(object).map_err(|e| e.to_string())?;
        let (symbols, count) = (u32_at(&bytes, 8)?, u32_at(&bytes, 12)?);
        let mut n = 0;
        while n < count {
            let symbol = symbols + n * 18;
            let [class, more] = at(&bytes, symbol + 16)?;
            n += 1 + more as usize;
            if class != EXTERNAL {
                continue;
            }
            let short: [u8; 8] = at(&bytes, symbol)?;
            let name = match short[..4] == [0; 4] {
                true => name_at(&bytes, symbols + count * 18 + u32_at(&bytes, symbol + 4)?)?.to_string_lossy().into_owned(),
                false => String::from_utf8_lossy(&short).trim_end_matches('\0').to_string(),
            };
            match u16_at(&bytes, symbol + 12)? {
                0 => drop(open.insert(name.trim_start_matches("__imp_").to_string())),
                _ if name.starts_with("goofi_") => drop(link.arg(format!("/export:{name}"))),
                _ => {}
            }
        }
    }
    let (list, stubs) = (library.with_extension("def"), library.with_extension("lib"));
    let text: String = open.iter().map(|name| format!("  \"{name}\"\n")).collect();
    std::fs::write(&list, format!("LIBRARY {}\nEXPORTS\n{text}", runtime.file_name().unwrap_or_default().to_string_lossy())).map_err(|e| format!("{}: {e}", list.display()))?;
    let machine = if cfg!(target_arch = "aarch64") { "/machine:arm64" } else { "/machine:x64" };
    let mut cmd = Command::new(lld);
    cmd.args(["-flavor", "link", "/lib", "/nologo", machine]).arg(format!("/def:{}", list.display())).arg(format!("/out:{}", stubs.display()));
    crate::run("rust-lld", &mut cmd)?;
    link.arg(stubs);
    Ok(())
}
