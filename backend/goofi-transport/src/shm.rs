//! One named shared-memory segment, made by one process and opened by another: POSIX shared
//! memory on Unix, a pagefile-backed section on Windows. The maker unlinks it; a crash's
//! leftover carries the session's prefix, which the session sweep removes.

use std::ptr::NonNull;

/// What every segment starts with: its capacity in the first word, which an opener reads its
/// length from, and three words more that are its user's.
pub(crate) const HEADER: usize = 32;

/// The whole length of a segment that holds `capacity` bytes after its header.
pub(crate) fn segment_len(capacity: usize) -> usize {
    HEADER + capacity
}

/// `rest` under the session's prefix, which the session sweep removes a crash's leftovers by.
pub(crate) fn name(session: &str, rest: &str) -> String {
    let prefix = if cfg!(windows) { "Local\\" } else { "/" };
    format!("{prefix}{}{rest}", goofi_supervisor::session::shm_prefix(session))
}

/// A mapped segment. `len` is the whole mapping, header included.
pub(crate) struct Segment {
    ptr: NonNull<u8>,
    len: usize,
    /// The name an owner unlinks, and a private view is mapped from; a Windows section goes
    /// with its last handle, unnamed.
    #[cfg(unix)]
    name: String,
    /// Whether this value's drop unlinks the name: its maker's does, and the session's for a
    /// segment whose maker is gone.
    #[cfg(unix)]
    owner: std::sync::atomic::AtomicBool,
    #[cfg(windows)]
    handle: windows_sys::Win32::Foundation::HANDLE,
}

// SAFETY: the mapping is shared by design; its user orders every access, by a seqlock or by
// the count of who holds it.
unsafe impl Send for Segment {}
unsafe impl Sync for Segment {}

/// A view of a whole segment that is this process's own: a page is copied when it is first
/// written, and what its segment holds later is not seen in a page that was.
pub(crate) struct Private {
    ptr: NonNull<u8>,
    /// What an unmap names; a Windows view is unmapped by its address alone.
    #[cfg(unix)]
    len: usize,
}

// SAFETY: memory of this process alone; its user orders the writes.
unsafe impl Send for Private {}
unsafe impl Sync for Private {}

impl Private {
    pub(crate) fn as_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }
}

impl Segment {
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn as_ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }
}

#[cfg(unix)]
mod imp {
    use super::{Private, Segment};
    use std::ffi::CString;
    use std::ptr::NonNull;

    fn cname(name: &str) -> Result<CString, String> {
        CString::new(name).map_err(|_| format!("a segment name with a NUL: {name:?}"))
    }

    /// A read-write mapping of `fd`, `how` shared or private.
    fn map(fd: libc::c_int, len: usize, how: libc::c_int) -> Result<NonNull<u8>, String> {
        // SAFETY: a mapping of a descriptor sized to at least `len`.
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, how, fd, 0) };
        if ptr == libc::MAP_FAILED {
            return Err(format!("mmap: {}", std::io::Error::last_os_error()));
        }
        NonNull::new(ptr as *mut u8).ok_or_else(|| "mmap answered null".to_string())
    }

    /// `fd`, mapped shared, as a segment; the mapping needs the descriptor no longer.
    fn mapped(fd: libc::c_int, len: usize, name: &str, owner: bool) -> Result<Segment, String> {
        let ptr = map(fd, len, libc::MAP_SHARED);
        // SAFETY: closing what the caller opened.
        unsafe { libc::close(fd) };
        Ok(Segment { ptr: ptr?, len, name: name.to_string(), owner: owner.into() })
    }

    impl Segment {
        /// Make `name` of `len` bytes, zeroed, refusing one that exists.
        pub(crate) fn create(name: &str, len: usize) -> Result<Segment, String> {
            let c = cname(name)?;
            // SAFETY: a valid C string; the descriptor is the segment's, or closed below.
            let fd = unsafe { libc::shm_open(c.as_ptr(), libc::O_CREAT | libc::O_EXCL | libc::O_RDWR, 0o600) };
            if fd < 0 {
                return Err(format!("shm_open {name}: {}", std::io::Error::last_os_error()));
            }
            // SAFETY: a plain ftruncate on the descriptor just opened.
            let made = match unsafe { libc::ftruncate(fd, len as libc::off_t) } {
                0 => mapped(fd, len, name, true),
                _ => {
                    let e = format!("ftruncate {name}: {}", std::io::Error::last_os_error());
                    // SAFETY: closing what this function opened.
                    unsafe { libc::close(fd) };
                    Err(e)
                }
            };
            made.inspect_err(|_| {
                // SAFETY: a valid C string.
                unsafe { libc::shm_unlink(c.as_ptr()) };
            })
        }

        /// Open `name`, made by another process, whole.
        pub(crate) fn open(name: &str) -> Result<Segment, String> {
            let c = cname(name)?;
            // SAFETY: a valid C string; the descriptor is the segment's, or closed below.
            let fd = unsafe { libc::shm_open(c.as_ptr(), libc::O_RDWR, 0) };
            if fd < 0 {
                return Err(format!("shm_open {name}: {}", std::io::Error::last_os_error()));
            }
            // SAFETY: a zeroed stat buffer, filled by fstat on the open descriptor.
            let len = unsafe {
                let mut st: libc::stat = std::mem::zeroed();
                if libc::fstat(fd, &mut st) != 0 {
                    libc::close(fd);
                    return Err(format!("fstat {name}: {}", std::io::Error::last_os_error()));
                }
                st.st_size as usize
            };
            mapped(fd, len, name, false)
        }

        /// A view of the whole segment that is this process's own. Its holder keeps the name
        /// for as long as a frame in it is read.
        pub(crate) fn private(&self) -> Result<Private, String> {
            let c = cname(&self.name)?;
            // SAFETY: a valid C string; the descriptor is closed once the view is mapped.
            let fd = unsafe { libc::shm_open(c.as_ptr(), libc::O_RDWR, 0) };
            if fd < 0 {
                return Err(format!("shm_open {}: {}", self.name, std::io::Error::last_os_error()));
            }
            let ptr = map(fd, self.len, libc::MAP_PRIVATE);
            // SAFETY: closing what this function opened.
            unsafe { libc::close(fd) };
            Ok(Private { ptr: ptr?, len: self.len })
        }

        /// Whether this value's drop unlinks the name, from here on.
        pub(crate) fn own(&self, owner: bool) {
            self.owner.store(owner, std::sync::atomic::Ordering::Release);
        }

        /// Unlink `name` now; a mapping of it lives on. Whether there was one.
        pub(crate) fn unlink(name: &str) -> bool {
            // SAFETY: a valid C string.
            cname(name).is_ok_and(|c| unsafe { libc::shm_unlink(c.as_ptr()) } == 0)
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            // SAFETY: the mapping this value made, unmapped once.
            unsafe { libc::munmap(self.ptr.as_ptr() as *mut libc::c_void, self.len) };
        }
    }

    impl Drop for Segment {
        fn drop(&mut self) {
            // SAFETY: the mapping this value made, released once; an owner's name unlinked once.
            unsafe { libc::munmap(self.ptr.as_ptr() as *mut libc::c_void, self.len) };
            if self.owner.load(std::sync::atomic::Ordering::Acquire) {
                Segment::unlink(&self.name);
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Private, Segment};
    use std::ptr::NonNull;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, FILE_MAP_COPY, PAGE_READWRITE,
    };

    fn wide(name: &str) -> Vec<u16> {
        name.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A view of `handle` under `access`: shared, or a copy as it is written.
    fn view(handle: HANDLE, len: usize, access: u32) -> Result<NonNull<u8>, String> {
        // SAFETY: a valid section handle; `len` 0 maps the whole section.
        let ptr = unsafe { MapViewOfFile(handle, access, 0, 0, len) };
        NonNull::new(ptr.Value as *mut u8).ok_or_else(|| format!("MapViewOfFile: {}", std::io::Error::last_os_error()))
    }

    impl Segment {
        pub(crate) fn create(name: &str, len: usize) -> Result<Segment, String> {
            let wide = wide(name);
            // SAFETY: a pagefile-backed section of `len` bytes under a NUL-terminated name.
            let handle = unsafe {
                CreateFileMappingW(INVALID_HANDLE_VALUE, std::ptr::null(), PAGE_READWRITE, (len as u64 >> 32) as u32, len as u32, wide.as_ptr())
            };
            if handle.is_null() {
                return Err(format!("CreateFileMapping {name}: {}", std::io::Error::last_os_error()));
            }
            match view(handle, len, FILE_MAP_ALL_ACCESS) {
                Ok(ptr) => Ok(Segment { ptr, len, handle }),
                Err(e) => {
                    // SAFETY: the handle just made.
                    unsafe { CloseHandle(handle) };
                    Err(e)
                }
            }
        }

        /// Open `name` whole: the view is the section's own size, and its length is read from
        /// its header.
        pub(crate) fn open(name: &str) -> Result<Segment, String> {
            let wide = wide(name);
            // SAFETY: a NUL-terminated name.
            let handle = unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS, 0, wide.as_ptr()) };
            if handle.is_null() {
                return Err(format!("OpenFileMapping {name}: {}", std::io::Error::last_os_error()));
            }
            let ptr = match view(handle, 0, FILE_MAP_ALL_ACCESS) {
                Ok(ptr) => ptr,
                Err(e) => {
                    // SAFETY: the handle just opened.
                    unsafe { CloseHandle(handle) };
                    return Err(e);
                }
            };
            // The first word of every segment is its capacity, written by the maker.
            // SAFETY: the maker zeroed the section and wrote its header before naming it.
            let capacity = unsafe { std::ptr::read_volatile(ptr.as_ptr() as *const u64) } as usize;
            Ok(Segment { ptr, len: super::segment_len(capacity), handle })
        }

        /// A view of the whole segment that is this process's own.
        pub(crate) fn private(&self) -> Result<Private, String> {
            Ok(Private { ptr: view(self.handle, self.len, FILE_MAP_COPY)? })
        }

        /// A section goes with its last handle: there is no name to own or unlink.
        pub(crate) fn own(&self, _owner: bool) {}

        pub(crate) fn unlink(_name: &str) -> bool {
            false
        }
    }

    fn unmap(ptr: NonNull<u8>) {
        let view = windows_sys::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS { Value: ptr.as_ptr() as *mut _ };
        // SAFETY: a view this module mapped, unmapped once.
        unsafe { UnmapViewOfFile(view) };
    }

    impl Drop for Private {
        fn drop(&mut self) {
            unmap(self.ptr);
        }
    }

    impl Drop for Segment {
        fn drop(&mut self) {
            unmap(self.ptr);
            // SAFETY: the handle this value holds, closed once. The section goes with its last
            // handle; there is nothing to unlink.
            unsafe { CloseHandle(self.handle) };
        }
    }
}
