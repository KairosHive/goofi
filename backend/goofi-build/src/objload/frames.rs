//! DWARF call frame records (`.eh_frame`, `__eh_frame`): the records of a section, what a CIE
//! says of its FDEs' pointers, and an FDE written from a compact unwind encoding.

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

/// The CIE of the FDEs written from compact encodings: version 1, augmentation "zR" with
/// absolute 8-byte addresses, code alignment 1, data alignment -8, return address in x30,
/// and the frame at entry: CFA = sp.
const CIE_A64: [u8; 24] = [
    20, 0, 0, 0, // length
    0, 0, 0, 0, // CIE id
    1, b'z', b'R', 0, // version, augmentation
    1, 0x78, 30, // code alignment, data alignment -8 (SLEB), return address register
    1, 0x00, // augmentation data: the FDE pointer encoding, DW_EH_PE_absptr
    0x0c, 31, 0, // DW_CFA_def_cfa sp, 0
    0, 0, 0, 0, // DW_CFA_nop to 8 bytes
];

/// Append to `buf` an FDE equivalent to ARM64 compact encoding `encoding` for the function at
/// `start` of `len` bytes (and the CIE first, when `buf` is empty); answer the FDE's offset.
/// None for a mode that has no DWARF equivalent here.
///
/// The rules are those of libunwind's `CompactUnwinder_arm64` for the frame mode, and those
/// of the CFI LLVM encodes for the frameless mode (`AArch64AsmBackend`): the pairs it names are
/// saved downward from the frame's top, first register of a pair above the second, in register
/// order X19..X28, then D8..D15.
pub(crate) fn compact_fde(buf: &mut Vec<u8>, encoding: u32, start: u64, len: u32) -> Option<usize> {
    let mut program = Vec::new();
    // The registers the pair bits name, in their order of saving.
    let mut regs: Vec<u8> = Vec::new();
    for (bit, first) in [(0x1, 19), (0x2, 21), (0x4, 23), (0x8, 25), (0x10, 27)] {
        if encoding & bit != 0 {
            regs.extend([first, first + 1]);
        }
    }
    for (bit, first) in [(0x100, 72), (0x200, 74), (0x400, 76), (0x800, 78)] {
        if encoding & bit != 0 {
            regs.extend([first, first + 1]);
        }
    }
    // Unused bits, a personality, an LSDA, a range that is not a function's start: not here.
    if encoding & 0xf000_00e0 != 0 || encoding & 0xf000 != 0 && encoding & 0x0f00_0000 == 0x0400_0000 {
        return None;
    }
    let first = match encoding & 0x0f00_0000 {
        // Frame: CFA = x29 + 16, x30 at CFA-8, x29 at CFA-16, the pairs below.
        0x0400_0000 => {
            program.extend([0x0c, 29, 16, 0x80 | 30, 1, 0x80 | 29, 2]);
            3
        }
        // Frameless: CFA = sp + the stack size; the return address stays in x30.
        0x0200_0000 => {
            let size = 16 * ((encoding >> 12) & 0xfff) as u64;
            program.extend([0x0c, 31]);
            uleb(&mut program, size);
            1
        }
        _ => return None,
    };
    for (i, reg) in regs.iter().enumerate() {
        let factored = first + i as u64;
        if *reg < 64 {
            program.push(0x80 | reg);
        } else {
            // DW_CFA_offset_extended: the register number does not fit the opcode.
            program.extend([0x05, *reg]);
        }
        uleb(&mut program, factored);
    }
    if buf.is_empty() {
        buf.extend(CIE_A64);
    }
    let at = buf.len();
    // length, CIE pointer, pc begin, pc range, augmentation length 0, program, padding.
    let body = 4 + 8 + 8 + 1 + program.len();
    let total = (4 + body).next_multiple_of(8);
    buf.extend(((total - 4) as u32).to_le_bytes());
    buf.extend(((at + 4) as u32).to_le_bytes());
    buf.extend(start.to_le_bytes());
    buf.extend((len as u64).to_le_bytes());
    buf.push(0);
    buf.extend(program);
    buf.resize(at + total, 0);
    Some(at)
}

fn uleb(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}
