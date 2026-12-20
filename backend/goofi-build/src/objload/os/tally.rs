//! What Linux and Windows share: a refusal of a checked version is written once (macOS has no
//! checked version of a bounded name).

use goofi_supervisor::sync::Mutex;

/// The refusals written so far.
static WRITTEN: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The most refusals with different texts that are written: a node decides the text (a name it
/// looks up, a call number), so the list has a bound.
const KEPT: usize = 64;

/// Write a refusal to the standard error, the first time it happens.
pub(crate) fn refuse(why: String) {
    let mut written = WRITTEN.lock();
    if written.len() > KEPT || written.contains(&why) {
        return;
    }
    if written.len() == KEPT {
        eprintln!("goofi: more refusals of the checked names follow; they are not written");
        written.push(String::new());
        return;
    }
    eprintln!("goofi: {why}");
    written.push(why);
}
