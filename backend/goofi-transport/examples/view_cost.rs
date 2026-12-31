//! TEMPORARY, for one CI run: what each way to a frame's bytes costs on this system.
//!
//! A frame lies in a shared memory object. A reader reaches it through a view of its own that
//! the system copies page by page as it is written (`view`), through a read-only mapping that
//! stays (`in place`), or as a copy in memory of its own (`copy`). Each is timed with what a
//! node does to it: it reads every page, writes every page, or writes one.
use std::time::Instant;

const PAGE: usize = 4096;

/// What a node does to a frame.
#[derive(Clone, Copy)]
enum Does {
    Reads,
    Writes,
    WritesOnePage,
}

#[derive(Clone, Copy)]
enum How {
    Write,
    Read,
    Private,
}

#[cfg(unix)]
mod os {
    use super::How;

    pub struct Object(libc::c_int, usize);

    impl Object {
        pub fn new(len: usize) -> Object {
            let name = std::ffi::CString::new(format!("/goofi-cost-{}", std::process::id())).unwrap();
            // SAFETY: a valid name; the object lives on through its descriptor after the unlink.
            unsafe {
                let fd = libc::shm_open(name.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600);
                assert!(fd >= 0, "shm_open: {}", std::io::Error::last_os_error());
                libc::shm_unlink(name.as_ptr());
                assert_eq!(libc::ftruncate(fd, len as libc::off_t), 0, "ftruncate: {}", std::io::Error::last_os_error());
                Object(fd, len)
            }
        }

        pub fn map(&self, how: How) -> Option<*mut u8> {
            let (access, kind) = match how {
                How::Write => (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED),
                How::Read => (libc::PROT_READ, libc::MAP_SHARED),
                How::Private => (libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE),
            };
            // SAFETY: a mapping of the object's whole length.
            let ptr = unsafe { libc::mmap(std::ptr::null_mut(), self.1, access, kind, self.0, 0) };
            (ptr != libc::MAP_FAILED).then_some(ptr as *mut u8)
        }

        pub fn unmap(&self, ptr: *mut u8) {
            // SAFETY: a mapping `map` made.
            unsafe { libc::munmap(ptr as *mut libc::c_void, self.1) };
        }
    }
}

#[cfg(windows)]
mod os {
    use super::How;
    use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, FILE_MAP_COPY, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE,
    };

    pub struct Object(HANDLE, usize);

    impl Object {
        pub fn new(len: usize) -> Object {
            // SAFETY: an unnamed pagefile-backed section of `len` bytes.
            let handle = unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, (len as u64 >> 32) as u32, len as u32, std::ptr::null()) };
            assert!(!handle.is_null(), "CreateFileMapping: {}", std::io::Error::last_os_error());
            Object(handle, len)
        }

        pub fn map(&self, how: How) -> Option<*mut u8> {
            let access = match how {
                How::Write => FILE_MAP_ALL_ACCESS,
                How::Read => FILE_MAP_READ,
                How::Private => FILE_MAP_COPY,
            };
            // SAFETY: a view of the section's whole length.
            let ptr = unsafe { MapViewOfFile(self.0, access, 0, 0, self.1) }.Value as *mut u8;
            (!ptr.is_null()).then_some(ptr)
        }

        pub fn unmap(&self, ptr: *mut u8) {
            // SAFETY: a view `map` made.
            unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: ptr as *mut _ }) };
        }
    }
}

/// One byte of every page of `len` bytes at `ptr`, read or written, or one byte written.
fn touch(ptr: *mut u8, len: usize, does: Does) {
    let mut sum = 0u8;
    // SAFETY: inside the mapping or the allocation.
    unsafe {
        match does {
            Does::WritesOnePage => ptr.add(len / 2).write_volatile(1),
            _ => {
                for at in (0..len).step_by(PAGE) {
                    sum = sum.wrapping_add(ptr.add(at).read_volatile());
                    if matches!(does, Does::Writes) {
                        ptr.add(at).write_volatile(sum);
                    }
                }
            }
        }
    }
    std::hint::black_box(sum);
}

/// A copy of `len` bytes at `from` in fresh memory, touched, and freed.
fn copied(from: *const u8, len: usize, does: Does) {
    let layout = std::alloc::Layout::from_size_align(len, 64).unwrap();
    // SAFETY: a non-zero layout, filled before it is read.
    unsafe {
        let ptr = std::alloc::alloc(layout);
        std::ptr::copy_nonoverlapping(from, ptr, len);
        touch(ptr, len, does);
        std::alloc::dealloc(ptr, layout);
    }
}

/// The median of nine runs of `once`, after two more, in microseconds.
fn median(mut once: impl FnMut()) -> u128 {
    once();
    once();
    let mut took: Vec<u128> = (0..9)
        .map(|_| {
            let start = Instant::now();
            once();
            start.elapsed().as_micros()
        })
        .collect();
    took.sort();
    took[4]
}

fn main() {
    println!("COST {} {}: microseconds, the median of nine, for a node to reach a frame and read all, write all or write one page", std::env::consts::OS, std::env::consts::ARCH);
    println!("COST today is a view of its own for each frame; option 1 reads in place and copies to write");
    for kb in [256, 1024, 4096, 16384, 65536] {
        let len = kb * 1024;
        let object = os::Object::new(len);
        let filled = object.map(How::Write).expect("a shared mapping");
        // SAFETY: the mapping's whole length.
        unsafe { std::ptr::write_bytes(filled, 7, len) };
        let kept = object.map(How::Read).expect("a read-only mapping");
        let view = |does: Does| match object.map(How::Private) {
            Some(first) => {
                object.unmap(first);
                median(|| {
                    let ptr = object.map(How::Private).expect("a view of its own");
                    touch(ptr, len, does);
                    object.unmap(ptr);
                })
                .to_string()
            }
            None => "refused".to_string(),
        };
        println!(
            "COST {kb} KB | reads: today {} option1 {} | writes all: today {} option1 {} | writes one page: today {} option1 {}",
            view(Does::Reads),
            median(|| touch(kept, len, Does::Reads)),
            view(Does::Writes),
            median(|| copied(kept, len, Does::Writes)),
            view(Does::WritesOnePage),
            median(|| copied(kept, len, Does::WritesOnePage)),
        );
    }
}
