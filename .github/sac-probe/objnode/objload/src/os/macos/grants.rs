//! macOS: the system grant's own part. A library is a full path of the system volume (the
//! system's libraries live in the dyld shared cache, not as files); a name binds from the image
//! of a granted dylib or of one they re-export (r8/J), read from dyld's image list and the load
//! commands in each image's header.

use super::libraries::Found;
use crate::system::dylib;
use std::ffi::{c_char, c_void, CStr, CString};

/// Where the system grant takes a library named at run time: the full path of a library of
/// the system, or why not.
pub(crate) fn resolve(name: &str) -> Result<String, String> {
    crate::system::check_name(name, crate::System::Macos)?;
    Ok(name.to_string())
}

/// r7/G: the key of the library at the full path `full` in the list of granted libraries: the
/// path itself.
pub(crate) fn key(full: &str) -> String {
    full.to_string()
}

/// The lookup of a name with a symbol version: a Mach-O name has none.
///
/// # Safety
/// None: it reads nothing.
pub(crate) unsafe fn versioned(_handle: *mut c_void, _name: &CStr, _version: &CStr) -> *mut c_void {
    std::ptr::null_mut()
}

/// What a refusal says of the file where the system's loader found the name.
pub(crate) fn elsewhere(file: &str) -> String {
    format!("dyld finds it in `{file}`, which the grant does not name and no library of the grant re-exports")
}

/// The places a name may bind from: the images of the granted dylibs and of those they
/// re-export, each by the address of its Mach-O header.
pub(crate) struct Scope {
    allowed: Vec<(usize, dylib::Allowed)>,
}

impl Scope {
    pub fn of(libs: &[(String, *mut c_void)]) -> Result<Scope, String> {
        Ok(Scope { allowed: allowed(libs)? })
    }

    pub fn binds_from(&self, p: &Found) -> bool {
        self.allowed.iter().any(|(base, _)| *base == p.base as usize)
    }

    /// How the library of `p` comes into the grant.
    pub fn why(&self, p: &Found) -> String {
        match self.allowed.iter().find(|(base, _)| *base == p.base as usize) {
            Some((_, a)) if dylib::same_library(&a.by, &a.name) || a.by == a.name => format!("a library the grant names ({})", a.by),
            Some((_, a)) => format!("which `{}` re-exports", a.by),
            None => "an image of the grant".into(),
        }
    }
}

extern "C" {
    fn _dyld_image_count() -> u32;
    fn _dyld_get_image_header(index: u32) -> *const c_void;
    fn _dyld_get_image_name(index: u32) -> *const c_char;
}

/// Every loaded image: its header's address, its name in dyld's list, and what its load
/// commands say. An image whose header cannot be read is left out (no name binds from it).
fn images() -> Vec<(usize, String, dylib::Dylib)> {
    let mut out = Vec::new();
    // SAFETY: dyld's image list; an index past a concurrent removal answers null.
    let count = unsafe { _dyld_image_count() };
    for i in 0..count {
        let (header, name) = unsafe { (_dyld_get_image_header(i), _dyld_get_image_name(i)) };
        if header.is_null() || name.is_null() {
            continue;
        }
        // SAFETY: a loaded image's Mach-O header is mapped and readable: first the
        // 32-byte header, then the load commands its size field names.
        let first = unsafe { std::slice::from_raw_parts(header.cast::<u8>(), 32) };
        let Ok(len) = dylib::commands_len(first) else { continue };
        let all = unsafe { std::slice::from_raw_parts(header.cast::<u8>(), len) };
        let Ok(d) = dylib::read(all) else { continue };
        out.push((header as usize, unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned(), d));
    }
    out
}

/// The image dyld opened for `handle`: the one whose name is the granted path, else the
/// one whose own `dlopen` answers the same handle.
fn root(grant: &str, handle: *mut c_void, list: &[(String, dylib::Dylib)]) -> Option<usize> {
    dylib::root(grant, list).or_else(|| {
        list.iter().position(|(name, _)| {
            let Ok(c) = CString::new(name.as_str()) else { return false };
            // SAFETY: RTLD_NOLOAD opens nothing new; an image of the list is loaded.
            let h = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOLOAD | libc::RTLD_NOW | libc::RTLD_LOCAL) };
            !h.is_null() && h == handle
        })
    })
}

/// The images of the granted dylibs `libs` (path, handle) and of every dylib they
/// re-export, by header address. A granted dylib that is not in dyld's list is an error.
fn allowed(libs: &[(String, *mut c_void)]) -> Result<Vec<(usize, dylib::Allowed)>, String> {
    let all = images();
    let list: Vec<(String, dylib::Dylib)> = all.iter().map(|(_, n, d)| (n.clone(), d.clone())).collect();
    let mut roots = Vec::new();
    for (path, handle) in libs {
        let i = root(path, *handle, &list).ok_or_else(|| format!("`{path}`: opened, but no image of dyld's list is this library"))?;
        roots.push((i, path.clone()));
    }
    Ok(dylib::closure(&roots, &list).into_iter().map(|a| (all[a.image].0, a)).collect())
}
