//! The objects of an rlib: rustc writes a dependency crate as an archive (its own writer, no
//! linker and no `ar` program) of one object for each codegen unit and its metadata. The loader
//! takes the objects out here, so no tool runs on the user's machine.
//!
//! Formats: the GNU form (`/` symbol table, `//` long names, `/<offset>` and `name/` names) that
//! rustc writes for ELF and COFF targets, and the BSD form (`#1/<len>` names, `__.SYMDEF`) that it
//! writes for Mach-O targets.
//!
//! Windows (r6/C): an archive can also hold import records, the short import format of the PE
//! specification: rustc writes one for each function a `raw-dylib` crate declares (`windows-link`,
//! `windows-sys` 0.60 and later), and an import library (`windows-targets` 0.52) is an archive of
//! them. Each says which DLL a symbol comes from; the loader reads them, as a linker would.

/// Each member whose name ends in `.o`, with its bytes, in archive order. `lib.rmeta` and the
/// symbol tables are skipped.
pub fn objects(bytes: &[u8]) -> Result<Vec<(String, &[u8])>, String> {
    Ok(members(bytes)?.into_iter().filter(|(name, _)| name.ends_with(".o")).collect())
}

/// What a load takes of the files of a bundle.
#[derive(Default)]
pub struct Bundle {
    /// The objects, in the order of the files and of the members of each archive.
    pub objects: Vec<Vec<u8>>,
    /// The import records of the archives, in the same order.
    pub imports: Vec<Import>,
}

/// Read the files of a bundle, in the order of `files`: of an archive (`.rlib`, `.lib`) the
/// members whose names end in `.o` when `objects` and its import records when `imports`, in
/// one walk; any other file whole, as one object. A long read goes on on more than one thread.
/// An error names its file; of two files that fail, the first in the order of `files` is told.
pub fn read_files(files: &[std::path::PathBuf], objects: bool, imports: bool) -> Result<Bundle, String> {
    // A thread pays for itself with about this much to read (the bundle of a node that uses
    // tokio is 1 MiB of objects in 21 archives, and is read faster on one thread).
    const GRAIN: usize = 2 << 20;
    let one = |i: usize, out: &mut Bundle, ahead: &mut Vec<u8>| -> Result<(), String> {
        let f = &files[i];
        let name = f.as_os_str().as_encoded_bytes();
        if name.ends_with(b".rlib") || name.ends_with(b".lib") {
            read(f, objects, imports, out, ahead).map_err(|e| format!("{}: {e}", f.display()))?;
        } else if objects {
            out.objects.push(std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?);
        }
        Ok(())
    };
    let (mut all, mut ahead) = (Bundle::default(), Vec::new());
    all.objects.reserve(files.len());
    // One thread reads until what it has read says that the rest is long: the files behind
    // are taken to hold as much each as the files before.
    let mut bytes = 0;
    for i in 0..files.len() {
        let threads = if bytes < GRAIN { 1 } else { crate::many::threads(files.len() - i, bytes / i * (files.len() - i), GRAIN) };
        if threads > 1 {
            let rest = crate::many::each(files.len() - i, threads, |k| {
                let mut part = Bundle::default();
                one(i + k, &mut part, &mut Vec::new()).map(|()| part)
            });
            for part in rest {
                let part = part?;
                all.objects.extend(part.objects);
                all.imports.extend(part.imports);
            }
            break;
        }
        let (had, records) = (all.objects.len(), all.imports.len());
        one(i, &mut all, &mut ahead)?;
        bytes += all.objects[had..].iter().map(Vec::len).sum::<usize>() + 64 * (all.imports.len() - records);
    }
    Ok(all)
}

/// A file that is read at rising places with jumps between them: each read asks the system
/// for the bytes it wants and, after small members, for the bytes behind them as well (an
/// import library is thousands of records of some tens of bytes: one read for many).
struct Walk<'a> {
    file: std::fs::File,
    /// Where the system reads the file next.
    pos: u64,
    /// `have` bytes of the file from `base`, read with an earlier read. The room is the
    /// caller's, for all the files it reads.
    ahead: &'a mut Vec<u8>,
    have: usize,
    base: u64,
}

impl Walk<'_> {
    /// Append the `n` bytes of the file at `at` to `data`. When this must read the file, it
    /// reads `more` bytes behind them too and keeps them, if `n` is less than `more`.
    fn take(&mut self, data: &mut Vec<u8>, mut at: u64, n: u64, more: usize) -> Result<(), String> {
        use std::io::{Read, Seek, SeekFrom};
        let mut left = usize::try_from(n).map_err(|_| "a member too large")?;
        // Into capacity that is not zeroed first: `read_to_end` writes each byte once.
        data.reserve_exact(left);
        if at >= self.base && at - self.base < self.have as u64 {
            let from = (at - self.base) as usize;
            let have = left.min(self.have - from);
            data.extend_from_slice(&self.ahead[from..from + have]);
            at += have as u64;
            left -= have;
        }
        if left == 0 {
            return Ok(());
        }
        if self.pos != at {
            self.file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
            self.pos = at;
        }
        let got = if left < more {
            // One call of the system for all of it, where the file has it.
            let want = left + more;
            if self.ahead.len() < want {
                self.ahead.resize(want, 0);
            }
            let mut got = 0;
            while got < left {
                match self.file.read(&mut self.ahead[got..want]) {
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            (self.base, self.have, self.pos) = (at, got, at + got as u64);
            let got = left.min(got);
            data.extend_from_slice(&self.ahead[..got]);
            got
        } else {
            let got = (&mut self.file).take(left as u64).read_to_end(data).map_err(|e| e.to_string())?;
            self.pos = at + got as u64;
            got
        };
        match got == left {
            true => Ok(()),
            false => Err("an archive member is cut short".into()),
        }
    }
}

/// r8/M, r13/W: what a load takes of the archive file at `path`, in archive order: the same
/// members as [`objects`] and the same records as [`imports`], read without the rest of the
/// file. An rlib is mostly its metadata (`lib.rmeta`, 136 of the 158 MB of the GPU bundle's
/// rlibs), which the loader never reads; this reads the member headers, the long-name table,
/// the objects, and of each other member its first bytes, which say whether it is a record.
/// They go behind what `out` holds. `ahead` is room for the walk.
fn read(path: &std::path::Path, objects: bool, imports: bool, out: &mut Bundle, ahead: &mut Vec<u8>) -> Result<(), String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    let mut file = Walk { file, pos: 0, ahead, have: 0, base: 0 };
    let mut head = Vec::new();
    if file.take(&mut head, 0, 8.min(len), 0).is_err() || head != b"!<arch>\n" {
        return Err("not an archive (no `!<arch>` header)".into());
    }
    // `more`: what a read takes behind the bytes it wants, after a small member.
    let (mut at, mut more, mut long_names) = (8u64, 0usize, Vec::new());
    while at < len {
        head.clear();
        file.take(&mut head, at, 60.min(len - at), more).ok().filter(|_| head.len() == 60).ok_or("an archive member header is cut short")?;
        if &head[58..60] != b"`\n" {
            return Err(format!("a bad archive member header at {:#x}", at - 8));
        }
        let field = |range: std::ops::Range<usize>| std::str::from_utf8(&head[range]).map(str::trim_end).map_err(|e| e.to_string());
        let size: u64 = field(48..58)?.parse().map_err(|_| "a bad archive member size")?;
        let start = at + 60;
        if start.checked_add(size).is_none_or(|end| end > len) {
            return Err("an archive member is cut short".into());
        }
        let raw = field(0..16)?.to_string();
        // The member's name, and where its bytes start in it. None: a table of the archive.
        let named = if let Some(n) = raw.strip_prefix("#1/") {
            let n: u64 = n.parse().map_err(|_| "a bad BSD name length")?;
            if n > size {
                return Err("a BSD name is cut short".into());
            }
            let mut name = Vec::new();
            file.take(&mut name, start, n, more)?;
            Some((String::from_utf8_lossy(&name).trim_end_matches('\0').to_string(), n))
        } else if raw == "//" {
            file.take(&mut long_names, start, size, 0)?;
            None
        } else if raw == "/" || raw == "/SYM64/" || raw.starts_with("__.SYMDEF") || raw == "/<ECSYMBOLS>" || raw == "/<HYBRIDMAP>" {
            None
        } else if let Some(offset) = raw.strip_prefix('/') {
            let offset: usize = offset.parse().map_err(|_| format!("a bad long-name reference `{raw}`"))?;
            let tail = long_names.get(offset..).ok_or("a long name past its table")?;
            let end = tail.iter().position(|b| *b == b'\n' || *b == 0).unwrap_or(tail.len());
            Some((String::from_utf8_lossy(&tail[..end]).trim_end_matches('/').to_string(), 0))
        } else {
            Some((raw.trim_end_matches('/').to_string(), 0))
        };
        // What a load takes of a named member: an object by its name, an import record by its
        // first four bytes.
        if let Some((name, skip)) = named.filter(|(name, _)| !name.is_empty()) {
            let (n, mut data) = (size - skip, Vec::new());
            let object = objects && name.ends_with(".o");
            if object {
                file.take(&mut data, start + skip, n, more)?;
            } else if imports && n >= 20 {
                file.take(&mut data, start + skip, 4, more)?;
                if data == [0, 0, 0xff, 0xff] {
                    file.take(&mut data, start + skip + 4, n - 4, more)?;
                }
            }
            if imports {
                out.imports.extend(short_import(&data)?);
            }
            if object {
                out.objects.push(data);
            }
        }
        // A read behind a small member takes little, and more after each small member more:
        // the bytes behind the one small table of an rlib are its metadata, which is not read.
        more = if size < 4096 { (more * 2).clamp(1 << 12, 1 << 16) } else { 0 };
        at = start + size + (size & 1);
    }
    Ok(())
}

/// Every named member, with its bytes, in archive order; the symbol and long-name tables are
/// left out.
pub fn members(bytes: &[u8]) -> Result<Vec<(String, &[u8])>, String> {
    let body = bytes.strip_prefix(b"!<arch>\n").ok_or("not an archive (no `!<arch>` header)")?;
    let mut at = 0usize;
    let mut long_names: &[u8] = &[];
    let mut out = Vec::new();
    while at < body.len() {
        let head = body.get(at..at + 60).ok_or("an archive member header is cut short")?;
        if &head[58..60] != b"`\n" {
            return Err(format!("a bad archive member header at {at:#x}"));
        }
        let field = |range: std::ops::Range<usize>| std::str::from_utf8(&head[range]).map(str::trim_end).map_err(|e| e.to_string());
        let size: usize = field(48..58)?.parse().map_err(|_| "a bad archive member size")?;
        let start = at + 60;
        let data = body.get(start..start.checked_add(size).ok_or("size overflow")?).ok_or("an archive member is cut short")?;
        let raw = field(0..16)?;
        let (name, data) = if let Some(len) = raw.strip_prefix("#1/") {
            // BSD: the name is the first `len` bytes of the data.
            let len: usize = len.parse().map_err(|_| "a bad BSD name length")?;
            let name = data.get(..len).ok_or("a BSD name is cut short")?;
            (String::from_utf8_lossy(name).trim_end_matches('\0').to_string(), &data[len..])
        } else if raw == "//" {
            long_names = data;
            (String::new(), data)
        } else if raw == "/" || raw == "/SYM64/" || raw.starts_with("__.SYMDEF") || raw == "/<ECSYMBOLS>" || raw == "/<HYBRIDMAP>" {
            (String::new(), data)
        } else if let Some(offset) = raw.strip_prefix('/') {
            let offset: usize = offset.parse().map_err(|_| format!("a bad long-name reference `{raw}`"))?;
            let tail = long_names.get(offset..).ok_or("a long name past its table")?;
            let end = tail.iter().position(|b| *b == b'\n' || *b == 0).unwrap_or(tail.len());
            (String::from_utf8_lossy(&tail[..end]).trim_end_matches('/').to_string(), data)
        } else {
            (raw.trim_end_matches('/').to_string(), data)
        };
        if !name.is_empty() {
            out.push((name, data));
        }
        // Members start on an even offset.
        at = start + size + (size & 1);
    }
    Ok(out)
}

/// Where Windows takes the symbol of an import record from its DLL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Export {
    Name(String),
    Ordinal(u16),
}

/// One import record: the symbol an object names (`__imp_` removed), the DLL that has it, and the
/// export to look up there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    pub symbol: String,
    pub dll: String,
    pub export: Export,
}

/// The import record a member holds, if it is one (PE specification, "Import Library Format":
/// `Sig1` 0, `Sig2` 0xFFFF, version, machine, time stamp, size of the strings, ordinal or hint,
/// type; then the symbol and the DLL, each ending in NUL; for the name type `EXPORTAS` the export
/// name after them).
pub fn short_import(member: &[u8]) -> Result<Option<Import>, String> {
    if member.len() < 20 || member[..4] != [0, 0, 0xff, 0xff] {
        return Ok(None);
    }
    let u16_at = |at: usize| u16::from_le_bytes([member[at], member[at + 1]]);
    let size = u32::from_le_bytes(member[12..16].try_into().unwrap()) as usize;
    let (hint, kind) = (u16_at(16), u16_at(18));
    let strings = member.get(20..20 + size).ok_or("an import record is cut short")?;
    let mut parts = strings.split(|b| *b == 0).map(|p| std::str::from_utf8(p).map_err(|e| e.to_string()));
    let symbol = parts.next().ok_or("an import record has no symbol")??.to_string();
    let dll = parts.next().ok_or("an import record has no DLL")??.to_string();
    if symbol.is_empty() || dll.is_empty() {
        return Err("an import record has an empty symbol or DLL".into());
    }
    let bare = || symbol.trim_start_matches(['?', '@', '_']).to_string();
    let export = match (kind >> 2) & 7 {
        0 => Export::Ordinal(hint),
        1 => Export::Name(symbol.clone()),
        2 => Export::Name(bare()),
        3 => Export::Name(bare().split('@').next().unwrap_or_default().to_string()),
        4 => Export::Name(parts.next().ok_or("an import record of type EXPORTAS has no export name")??.to_string()),
        other => return Err(format!("an import record has name type {other}")),
    };
    Ok(Some(Import { symbol, dll, export }))
}

/// The import records of an archive (an rlib of a `raw-dylib` crate, or an import library).
pub fn imports(bytes: &[u8]) -> Result<Vec<Import>, String> {
    members(bytes)?.into_iter().filter_map(|(_, data)| short_import(data).transpose()).collect()
}

#[cfg(test)]
mod tests {
    use super::{imports, objects, short_import, Export, Import};

    fn member(name: &str, data: &[u8]) -> Vec<u8> {
        let mut m = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 644, data.len()).into_bytes();
        m.extend_from_slice(data);
        if data.len() % 2 == 1 {
            m.push(b'\n');
        }
        m
    }

    #[test]
    fn gnu_and_bsd() {
        // GNU: a symbol table, a long-name table, a long name, a short name, the metadata.
        let long = b"zdep-local.zdep.0123456789abcdef-cgu.00.rcgu.o/\n";
        let mut gnu = b"!<arch>\n".to_vec();
        gnu.extend(member("/", b"\0\0\0\0"));
        gnu.extend(member("//", long));
        gnu.extend(member("/0", b"OBJ0"));
        gnu.extend(member("a.o/", b"OBJ1x"));
        gnu.extend(member("lib.rmeta/", b"META"));
        let got = objects(&gnu).unwrap();
        assert_eq!(got.iter().map(|(n, d)| (n.as_str(), *d)).collect::<Vec<_>>(), vec![("zdep-local.zdep.0123456789abcdef-cgu.00.rcgu.o", &b"OBJ0"[..]), ("a.o", &b"OBJ1x"[..])]);
        // BSD (Mach-O targets): the name leads the data.
        let mut bsd = b"!<arch>\n".to_vec();
        bsd.extend(member("__.SYMDEF", b"\0\0\0\0"));
        bsd.extend(member("#1/12", b"zdep.0.o\0\0\0\0OBJ2"));
        let got = objects(&bsd).unwrap();
        assert_eq!(got, vec![("zdep.0.o".to_string(), &b"OBJ2"[..])]);
        // r8/M: `read_files` reads the same members from a file, the metadata unread.
        for (name, archive) in [("gnu", &gnu), ("bsd", &bsd)] {
            let path = std::env::temp_dir().join(format!("objload-r8m-{}-{name}.rlib", std::process::id()));
            std::fs::write(&path, archive).unwrap();
            let read = super::read_files(std::slice::from_ref(&path), true, true);
            std::fs::remove_file(&path).unwrap();
            assert_eq!(read.unwrap().objects, objects(archive).unwrap().into_iter().map(|(_, d)| d.to_vec()).collect::<Vec<_>>(), "{name}");
        }
        assert!(objects(b"not an archive").is_err());
        assert!(objects(&gnu[..gnu.len() - 3]).is_err());
    }

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn import_records() {
        // rustc 1.97 for x86_64-pc-windows-msvc, `windows-sys` 0.61 (`raw-dylib`): the member
        // `ws2_32.dll` of its rlib that declares `closesocket`.
        let raw_dylib = hex("0000ffff00006486000000001700000000000400636c6f7365736f636b6574007773325f33322e646c6c00");
        let want = Import { symbol: "closesocket".into(), dll: "ws2_32.dll".into(), export: Export::Name("closesocket".into()) };
        assert_eq!(short_import(&raw_dylib).unwrap(), Some(want.clone()));
        // `windows-targets` 0.52, its import library `windows.0.52.0.lib`: `midiInGetNumDevs`
        // of winmm.dll, with a hint.
        let import_lib = hex("0000ffff00006486000000001b000000350004006d696469496e4765744e756d446576730077696e6d6d2e646c6c00");
        assert_eq!(short_import(&import_lib).unwrap().map(|i| (i.dll, i.export)), Some(("winmm.dll".into(), Export::Name("midiInGetNumDevs".into()))));
        // The same record by ordinal 0x35 (name type 0), and cut short.
        let mut by_ordinal = import_lib.clone();
        by_ordinal[18] = 0;
        assert_eq!(short_import(&by_ordinal).unwrap().map(|i| i.export), Some(Export::Ordinal(0x35)));
        assert!(short_import(&import_lib[..30]).is_err());
        // A COFF object is not a record.
        assert_eq!(short_import(&hex("6486020000000000a1000000070000000000")).unwrap(), None);
        // In an archive, beside an object and the metadata.
        let mut lib = b"!<arch>\n".to_vec();
        lib.extend(member("/", b"\0\0\0\0"));
        lib.extend(member("ws2_32.dll/", &raw_dylib));
        lib.extend(member("a.o/", b"OBJ1x"));
        lib.extend(member("lib.rmeta/", b"META"));
        assert_eq!(imports(&lib).unwrap(), vec![want.clone()]);
        assert_eq!(objects(&lib).unwrap().len(), 1);
        // r13/W: one walk of the file gives the same objects and the same records, and with
        // many files the order of the files; a file that fails is told by its name. The files
        // are 12 MB: the first seven are read on one thread and the rest on more than one.
        let dir = std::env::temp_dir().join(format!("objload-r13w-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<std::path::PathBuf> = (0..40).map(|i| dir.join(format!("{i:02}.rlib"))).collect();
        let object = |i: usize| vec![i as u8; 300_000 + i];
        for (i, f) in files.iter().enumerate() {
            let mut one = lib.clone();
            one.extend(member("b.o/", &object(i)));
            std::fs::write(f, one).unwrap();
        }
        let both = super::read_files(&files, true, true).unwrap();
        assert_eq!(both.imports, vec![want; 40]);
        assert!(both.objects == (0..40).flat_map(|i| [b"OBJ1x".to_vec(), object(i)]).collect::<Vec<_>>());
        let records = super::read_files(&files, false, true).unwrap();
        assert_eq!((records.objects.len(), records.imports.len()), (0, 40));
        assert_eq!(super::read_files(&files, true, false).unwrap().imports, vec![]);
        // Of two files that fail on the threads, the first in the order is told; and a file
        // before them.
        std::fs::write(&files[35], b"not an archive").unwrap();
        std::fs::write(&files[31], &lib[..lib.len() - 3]).unwrap();
        for _ in 0..20 {
            assert_eq!(super::read_files(&files, true, true).err(), Some(format!("{}: an archive member is cut short", files[31].display())));
        }
        std::fs::write(&files[3], b"not an archive").unwrap();
        assert_eq!(super::read_files(&files, true, true).err(), Some(format!("{}: not an archive (no `!<arch>` header)", files[3].display())));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The walk reads small members many at a time and large ones each alone: the answer is
    /// that of the whole file in memory, wherever a read ends.
    #[test]
    fn a_walk_is_the_whole_file() {
        let record = |i: usize| {
            let strings = format!("symbol_{i}\0lib{}.dll\0", i % 7);
            let mut r = hex("0000ffff0000648600000000");
            r.extend((strings.len() as u32).to_le_bytes());
            r.extend([0, 0, 4, 0]);
            r.extend(strings.bytes());
            r
        };
        let big = |n: usize, k: usize| (0..n).map(|i| (i * k % 251) as u8).collect::<Vec<u8>>();
        let mut lib = b"!<arch>\n".to_vec();
        lib.extend(member("/", &big(70_000, 3)));
        lib.extend(member("//", b"a-long-name-of-an-object.rcgu.o/\n"));
        for i in 0..3000 {
            lib.extend(member(&format!("lib{}.dll/", i % 7), &record(i)));
            match i {
                500 => lib.extend(member("/0", &big(100_001, 5))),
                1500 => lib.extend(member("lib.rmeta/", &big(200_000, 7))),
                1501 => lib.extend(member("small.o/", b"OBJ")),
                2000 => lib.extend(member("mid.o/", &big(5000, 11))),
                _ => {}
            }
        }
        lib.extend(member("last.o/", &big(66_000, 13)));
        let path = std::env::temp_dir().join(format!("objload-r13w-walk-{}.lib", std::process::id()));
        std::fs::write(&path, &lib).unwrap();
        let both = super::read_files(std::slice::from_ref(&path), true, true).unwrap();
        assert_eq!(both.objects, objects(&lib).unwrap().into_iter().map(|(_, d)| d.to_vec()).collect::<Vec<_>>());
        assert_eq!(both.objects.len(), 4);
        assert_eq!(both.imports, imports(&lib).unwrap());
        assert_eq!(both.imports.len(), 3000);
        assert_eq!(super::read_files(std::slice::from_ref(&path), false, true).unwrap().imports, both.imports);
        assert_eq!(super::read_files(std::slice::from_ref(&path), true, false).unwrap().objects, both.objects);
        // A file cut short is an error, wherever it is cut; the header alone is an archive of
        // no member. The reader of the whole file says the same of each.
        for (cut, bad) in [(5, true), (8, false), (30, true), (68, true), (70_100, true), (80_000, true), (200_000, true), (lib.len() - 66_001, true), (lib.len() - 1, true)] {
            std::fs::write(&path, &lib[..cut]).unwrap();
            assert_eq!(super::read_files(std::slice::from_ref(&path), true, true).is_err(), bad, "cut at {cut}");
            assert_eq!(objects(&lib[..cut]).is_err(), bad, "the whole file, cut at {cut}");
        }
        std::fs::remove_file(&path).unwrap();
    }
}
