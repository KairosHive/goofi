//! What Linux and Windows share: the count of the refusals of their checked versions (macOS has
//! no checked version of a bounded name).

/// The refusals of the checked versions so far, each with the number of times it happened, in
/// the order of the first time.
static REFUSALS: std::sync::Mutex<Vec<(String, u64)>> = std::sync::Mutex::new(Vec::new());

/// The refusals of the checked versions in this process so far, each with its count.
pub(crate) fn refusals() -> Vec<(String, u64)> {
    REFUSALS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The most refusals with different texts that are kept: a node decides the text (a name it
/// looks up, a call number), so the list has a bound.
const KEPT: usize = 64;

/// Record a refusal; write it to the standard error the first time. After [`KEPT`] different
/// refusals a new one is counted in the last entry and not written.
pub(crate) fn refuse(why: String) {
    let mut list = REFUSALS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(at) = list.iter().position(|(w, _)| *w == why) {
        list[at].1 += 1;
    } else if list.len() < KEPT {
        eprintln!("goofi: {why}");
        list.push((why, 1));
    } else if list.len() == KEPT {
        eprintln!("goofi: more refusals of the checked names follow; they are counted and not written");
        list.push(("more refusals of the checked names".into(), 1));
    } else {
        list[KEPT].1 += 1;
    }
}
