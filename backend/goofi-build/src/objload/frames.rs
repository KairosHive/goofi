//! DWARF call frame records (`.eh_frame`, `__eh_frame`): the records of a section, and what a
//! CIE says of its FDEs' pointers.

use crate::objload::Bytes;

/// One record: where it starts, its whole length (with the length word), and for an FDE the
/// offset of its CIE.
pub(crate) struct Record {
    pub start: usize,
    pub len: usize,
    pub cie: Option<usize>,
}

/// The records of one section, or why it is not the plain form this loader reads (a 64-bit
/// length, a record past the end, an FDE whose CIE is not before it).
pub(crate) fn records(bytes: &[u8]) -> Result<Vec<Record>, String> {
    let b = Bytes(bytes);
    let (mut off, mut out) = (0, Vec::new());
    while off + 4 <= bytes.len() {
        let len = b.u32(off)? as usize;
        if len == 0 {
            break;
        }
        if len == 0xffff_ffff || off + 4 + len > bytes.len() || len < 4 {
            return Err("a call frame record that does not fit its section".into());
        }
        let id = b.u32(off + 4)? as usize;
        let cie = if id == 0 { None } else { Some((off + 4).checked_sub(id).ok_or("an FDE with a bad CIE pointer")?) };
        out.push(Record { start: off, len: 4 + len, cie });
        off += 4 + len;
    }
    // Every FDE names a CIE of this section.
    if out.iter().any(|r| r.cie.is_some_and(|c| !out.iter().any(|q| q.start == c && q.cie.is_none()))) {
        return Err("an FDE that names no CIE of its section".into());
    }
    Ok(out)
}

/// What a CIE says of its FDEs: whether the augmentation has 'z', whether the function
/// pointers are 8 bytes wide, and the width of the LSDA pointers when they have one.
#[derive(Clone, Copy)]
pub(crate) struct Cie {
    z: bool,
    wide: bool,
    lsda: Option<bool>,
}

/// Read a CIE (the record from its length word) whose pointers are pc-relative.
pub(crate) fn cie(rec: &[u8]) -> Result<Cie, String> {
    let byte = |p: usize| rec.get(p).copied().ok_or("a cut CIE");
    let leb = |mut p: usize| -> Result<usize, String> {
        while byte(p)? & 0x80 != 0 {
            p += 1;
        }
        Ok(p + 1)
    };
    let aug_end = 9 + rec.get(9..).ok_or("a cut CIE")?.iter().position(|b| *b == 0).ok_or("a CIE without augmentation end")?;
    let aug = &rec[9..aug_end];
    // Code and data alignment, then the return address register (one byte in version 1).
    let mut p = leb(leb(aug_end + 1)?)?;
    p = if byte(8)? == 1 { p + 1 } else { leb(p)? };
    let (mut lsda, mut fde) = (None, None);
    if aug.first() == Some(&b'z') {
        p = leb(p)?;
        for c in &aug[1..] {
            match c {
                b'P' => p += 1 + if byte(p)? & 0x0f == 0x0b { 4 } else { 8 },
                b'L' => {
                    lsda = Some(byte(p)?);
                    p += 1;
                }
                b'R' => {
                    fde = Some(byte(p)?);
                    p += 1;
                }
                _ => {}
            }
        }
    }
    // pc-relative, as 8 bytes (0x10: what LLVM writes for Darwin) or 4 (0x1b).
    let wide = |e: u8| match e & 0x7f {
        0x10 => Ok(true),
        0x1b => Ok(false),
        _ => Err(format!("a call frame pointer encoding {e:#x}, not pc-relative")),
    };
    Ok(Cie { z: aug.first() == Some(&b'z'), wide: wide(fde.unwrap_or(0x10))?, lsda: lsda.map(wide).transpose()? })
}

/// The pointers of the FDE `rec` of `data` under `cie`: the function's, and the LSDA's when it
/// has one that is not null. Each is (offset in the section, 8 bytes wide).
pub(crate) fn pointers(data: &[u8], rec: &Record, cie: &Cie) -> ((usize, bool), Option<(usize, bool)>) {
    let func = (rec.start + 8, cie.wide);
    if let (true, Some(lw)) = (cie.z, cie.lsda) {
        let aug = rec.start + 8 + if cie.wide { 16 } else { 8 };
        if data.get(aug).is_some_and(|n| *n as usize >= if lw { 8 } else { 4 }) && read(data, aug + 1, lw).is_some_and(|v| v != 0) {
            return (func, Some((aug + 1, lw)));
        }
    }
    (func, None)
}

/// The pc-relative pointer at `at` of `data`.
pub(crate) fn read(data: &[u8], at: usize, wide: bool) -> Option<i64> {
    Some(if wide { i64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?) } else { i32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as i64 })
}
