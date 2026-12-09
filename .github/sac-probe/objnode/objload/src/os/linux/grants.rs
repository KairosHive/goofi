//! Linux: the system grant's own part. A library is a file of the system's library directories
//! (owned by root, writable by no one else), named by its file name; a name binds from a file
//! the grant names or from the kernel's vDSO.

use super::libraries::Found;
use std::ffi::{c_void, CStr};

/// Where the system grant takes a library named at run time: the full path of a library of
/// the system, or why not.
pub(crate) fn resolve(name: &str) -> Result<String, String> {
    if name.starts_with('/') {
        let path = std::path::Path::new(name);
        let file = path.file_name().and_then(|f| f.to_str()).ok_or_else(|| format!("`{name}`: not a library path"))?;
        let found = find(file)?;
        let same = std::fs::canonicalize(path).map_err(|e| format!("`{name}`: {e}"))? == std::fs::canonicalize(&found).map_err(|e| format!("`{found}`: {e}"))?;
        return if same { Ok(found) } else { Err(format!("`{name}` is not in the system's library directories")) };
    }
    crate::system::check_name(name, crate::System::Linux)?;
    find(name)
}

/// r7/G: the key of the library at the full path `full` in the list of granted libraries: the
/// real path (a link and its target are one library).
pub(crate) fn key(full: &str) -> String {
    std::fs::canonicalize(full).map_or_else(|_| full.to_string(), |p| p.to_string_lossy().into_owned())
}

/// The lookup of a name with an ELF symbol version.
///
/// # Safety
/// `handle` is a handle of `dlopen`.
pub(crate) unsafe fn versioned(handle: *mut c_void, name: &CStr, version: &CStr) -> *mut c_void {
    libc::dlvsym(handle, name.as_ptr(), version.as_ptr())
}

/// What a refusal says of the file where the system's loader found the name.
pub(crate) fn elsewhere(file: &str) -> String {
    format!("it is in `{file}`, which the grant does not name")
}

/// The places a name may bind from: a library the grant names, of the system's directories (a
/// lookup in `libm.so.6` answers for libc's `socket`), or the vDSO.
pub(crate) struct Scope {
    /// r8/M: the real path of each library, read once at `open` (a lookup read them again for
    /// every name it bound).
    real: Vec<std::path::PathBuf>,
}

impl Scope {
    pub fn of(libs: &[(String, *mut c_void)]) -> Result<Scope, String> {
        Ok(Scope { real: libs.iter().filter_map(|(full, _)| std::fs::canonicalize(full).ok()).collect() })
    }

    pub fn binds_from(&self, p: &Found) -> bool {
        if vdso(p.base) {
            return true;
        }
        let Ok(real) = std::fs::canonicalize(&p.file) else { return false };
        of_system(&p.file) && self.real.contains(&real)
    }

    /// How the library of `p` comes into the grant.
    pub fn why(&self, p: &Found) -> String {
        if vdso(p.base) {
            "the kernel's vDSO (glibc's `time` and `gettimeofday` resolve into it)".into()
        } else {
            "a library the grant names".into()
        }
    }
}

/// Is `base` the image the kernel maps into every process (the vDSO; glibc's `time` and
/// `gettimeofday` resolve into it). It is no file of the machine.
fn vdso(base: *mut c_void) -> bool {
    // SAFETY: getauxval reads the auxiliary vector of this process.
    let vdso = unsafe { libc::getauxval(libc::AT_SYSINFO_EHDR) } as usize;
    vdso != 0 && base as usize == vdso
}

use std::os::unix::fs::MetadataExt;

/// A file and a directory of the system: owned by root, writable by no one else.
fn root_only(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
}

/// The full path of the library file `name` in the system's library directories.
fn find(name: &str) -> Result<String, String> {
    for dir in crate::system::linux_dirs() {
        let path = std::path::Path::new(dir).join(name);
        let Ok(real) = std::fs::canonicalize(&path) else { continue };
        let parent = real.parent().unwrap_or(std::path::Path::new("/"));
        let in_system = crate::system::linux_dirs().iter().any(|d| std::fs::canonicalize(d).is_ok_and(|d| d == parent));
        if in_system && root_only(&real) && root_only(parent) {
            return Ok(path.to_string_lossy().into_owned());
        }
        return Err(format!("`{}` is not a file of the system (owned by root, in a library directory, writable by no one else)", path.display()));
    }
    Err(format!("`{name}` is in none of the system's library directories ({})", crate::system::linux_dirs().join(", ")))
}

/// Is the file a symbol was found in one of the system's own.
fn of_system(file: &str) -> bool {
    let path = std::path::Path::new(file);
    let Ok(real) = std::fs::canonicalize(path) else { return false };
    let parent = real.parent().unwrap_or(std::path::Path::new("/"));
    crate::system::linux_dirs().iter().any(|d| std::fs::canonicalize(d).is_ok_and(|d| d == parent)) && root_only(&real)
}

#[cfg(test)]
mod tests {
    use std::ffi::CStr;

    fn open(name: &CStr) -> Result<(), String> {
        // SAFETY: the checked loader with a NUL-terminated name; the handle is never closed.
        unsafe {
            if super::super::libraries::checked::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL).is_null() {
                Err(CStr::from_ptr(super::super::libraries::checked::dlerror()).to_string_lossy().into_owned())
            } else {
                Ok(())
            }
        }
    }

    /// The checked `dlopen` opens a library of the system only while a live grant names it.
    #[test]
    fn dlopen_takes_the_grant_list() {
        let libc_only = super::super::Libraries::open(&["libc.so.6"], &[]).expect("libc");
        let refused = open(c"libm.so.6").expect_err("libm is not on the list");
        assert!(refused.contains("not one of the libraries the grant names"), "{refused}");
        let with_libm = super::super::Libraries::open(&["libm.so.6"], &[]).expect("libm");
        assert_eq!(open(c"libm.so.6"), Ok(()));
        drop(with_libm);
        assert!(open(c"libm.so.6").is_err(), "a dropped grant still opens libm");
        assert_eq!(open(c"libc.so.6"), Ok(()));
        drop(libc_only);
    }
}
