//! What Linux and macOS share of the system grant: the libraries one bundle's grant names,
//! opened with `dlopen`, the binding of its `system` names from them, and the checked `dlopen`
//! and `dlerror` a node with the grant calls.
//!
//! What each system has of its own is in its `grants` module: how a name becomes the full path
//! of a library of the system, the key of a library in the list of live grants, and the places
//! a name may bind from (`Scope`).

use super::grants::{self, Scope};
use std::ffi::{c_void, CStr, CString};

/// The checked library loaders: `dlopen` opens only a library of the system, by the rule of
/// [`crate::system::check_name`]; a refusal answers null, and `dlerror` then says why.
pub mod checked {
    use super::grants::{key, resolve};
    use std::cell::RefCell;
    use std::ffi::{c_char, c_int, c_void, CStr, CString};

    thread_local! {
        static REFUSAL: RefCell<(Option<CString>, Option<CString>)> = const { RefCell::new((None, None)) };
    }

    /// The `dlopen` a node with the system grant calls.
    ///
    /// # Safety
    /// `path` is null or a NUL-terminated string, as for the system's `dlopen`.
    pub unsafe extern "C" fn dlopen(path: *const c_char, flags: c_int) -> *mut c_void {
        if path.is_null() {
            return libc::dlopen(path, flags);
        }
        let name = CStr::from_ptr(path).to_string_lossy().into_owned();
        // r7/G: a library of the system that a live grant names.
        let named = |full: String| if crate::system::is_granted(&key(&full)) { Ok(full) } else { Err(format!("`{name}` is not one of the libraries the grant names ({})", crate::system::granted_names())) };
        match resolve(&name).and_then(named).and_then(|full| CString::new(full).map_err(|e| e.to_string())) {
            Ok(full) => libc::dlopen(full.as_ptr(), flags),
            Err(why) => {
                let why = CString::new(format!("goofi: the system grant opens only a library of the system that the grant names: {why}")).unwrap_or_default();
                REFUSAL.with(|r| r.borrow_mut().0 = Some(why));
                std::ptr::null_mut()
            }
        }
    }

    /// The `dlerror` a node with the system grant calls: the checked `dlopen`'s refusal first.
    ///
    /// # Safety
    /// As for the system's `dlerror`.
    pub unsafe extern "C" fn dlerror() -> *mut c_char {
        let own = REFUSAL.with(|r| {
            let mut r = r.borrow_mut();
            r.1 = r.0.take();
            r.1.as_ref().map(|c| c.as_ptr() as *mut c_char)
        });
        own.unwrap_or_else(|| libc::dlerror())
    }

    /// The checked function to bind for the loader name `name`, if it is one.
    pub fn address(name: &str) -> Option<u64> {
        match name {
            "dlopen" => Some(dlopen as *const () as u64),
            "dlerror" => Some(dlerror as *const () as u64),
            _ => None,
        }
    }
}

/// The handles of one grant's libraries. While the value lives, the checked `dlopen` opens
/// these libraries (r7/G): keep it as long as the image it bound.
pub struct Libraries {
    libs: Vec<(String, *mut c_void)>,
    keys: Vec<String>,
    /// The places a name may bind from, read once at `open`.
    scope: Scope,
}

impl Drop for Libraries {
    fn drop(&mut self) {
        crate::system::revoke(&self.keys);
    }
}

// The handles are process-wide and never closed.
unsafe impl Send for Libraries {}
unsafe impl Sync for Libraries {}

/// Where a lookup in a handle found a name: its address, the file `dladdr` names, and the
/// base of that file's image.
pub(crate) struct Found {
    addr: *mut c_void,
    pub file: String,
    pub base: *mut c_void,
}

impl Libraries {
    /// Open each library `names` lists, by the rule of [`crate::system::check_name`]. An error
    /// names the first library that is not one of the system's. `imports` are the import
    /// records of the bundle's archives: an ELF or a Mach-O archive holds none, and an
    /// undefined symbol of these formats names no library.
    pub fn open(names: &[&str], _imports: &[crate::archive::Import]) -> Result<Libraries, String> {
        let mut libs = Vec::new();
        for name in names {
            let (full, handle) = crate::system::open_once(name, || {
                let full = grants::resolve(name)?;
                let c = CString::new(full.clone()).map_err(|e| e.to_string())?;
                // SAFETY: a plain dlopen of a library of the system; its symbols stay private.
                let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
                if handle.is_null() {
                    // SAFETY: dlerror answers the reason of the failed dlopen above.
                    let why = unsafe { CStr::from_ptr(libc::dlerror()) }.to_string_lossy().into_owned();
                    return Err(format!("`{name}`: {why}"));
                }
                Ok((full, handle as usize))
            })?;
            libs.push((full, handle as *mut c_void));
        }
        let scope = Scope::of(&libs)?;
        let keys: Vec<String> = libs.iter().map(|(full, _)| grants::key(full)).collect();
        crate::system::grant(&keys);
        Ok(Libraries { libs, keys, scope })
    }

    /// The libraries, by their full paths.
    pub fn names(&self) -> Vec<&str> {
        self.libs.iter().map(|l| l.0.as_str()).collect()
    }

    /// Each lookup of the C name `name` in a handle of the grant that answers, in the
    /// grant's order. A lookup in a handle also searches the libraries it depends on, so a
    /// place is not yet a place the name may bind from (`Scope::binds_from`).
    fn places(&self, name: &str) -> Vec<Found> {
        let (bare, version) = name.split_once('@').map_or((name, None), |(b, v)| (b, Some(v.trim_start_matches('@'))));
        let (Ok(c), Ok(v)) = (CString::new(bare), version.map(CString::new).transpose()) else { return Vec::new() };
        let mut out = Vec::new();
        for (_, handle) in &self.libs {
            // SAFETY: a lookup in a handle this value opened; both names are NUL-terminated.
            let addr = unsafe {
                match &v {
                    Some(v) => grants::versioned(*handle, &c, v),
                    None => libc::dlsym(*handle, c.as_ptr()),
                }
            };
            if addr.is_null() {
                continue;
            }
            let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
            // SAFETY: dladdr fills `info` for an address of a loaded library.
            if unsafe { libc::dladdr(addr, &mut info) } == 0 || info.dli_fname.is_null() {
                continue;
            }
            let file = unsafe { CStr::from_ptr(info.dli_fname) }.to_string_lossy().into_owned();
            out.push(Found { addr, file, base: info.dli_fbase });
        }
        out
    }

    /// The address of the C name `name` (decoration removed but an ELF version, `name@V`):
    /// goofi's checked loader for a loader name, else the first answer of a library of the
    /// grant that lies in a library the name may bind from (r8/J: a granted library, or one
    /// that a granted library re-exports).
    pub fn find(&self, name: &str) -> Option<u64> {
        if let Some(addr) = checked::address(name) {
            return Some(addr);
        }
        self.places(name).into_iter().find(|p| self.scope.binds_from(p)).map(|p| p.addr as u64)
    }

    /// r8/J: why `name` does not bind: the text of a refusal, with the library where the
    /// system's loader found the name, when it found it.
    pub fn refusal(&self, name: &str) -> String {
        let head = format!("`{name}` is in none of the libraries the grant names ({})", self.names().join(", "));
        match self.places(name).into_iter().next() {
            Some(p) => format!("{head}; {}", grants::elsewhere(&p.file)),
            None => head,
        }
    }

    /// r8/J: where `name` binds from and why, or why not: one line for `objhost binds`.
    pub fn explain(&self, name: &str) -> String {
        if checked::address(name).is_some() {
            return format!("`{name}` binds to goofi's checked loader");
        }
        match self.places(name).into_iter().find(|p| self.scope.binds_from(p)) {
            Some(p) => format!("`{name}` binds from `{}`, {}", p.file, self.scope.why(&p)),
            None => format!("REFUSED: {}", self.refusal(name)),
        }
    }
}
