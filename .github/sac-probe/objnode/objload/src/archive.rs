//! The objects of an rlib: rustc writes a dependency crate as an archive (its own writer, no
//! linker and no `ar` program) of one object for each codegen unit and its metadata. The loader
//! takes the objects out here, so no tool runs on the user's machine.
//!
//! Formats: the GNU form (`/` symbol table, `//` long names, `/<offset>` and `name/` names) that
//! rustc writes for ELF and COFF targets, and the BSD form (`#1/<len>` names, `__.SYMDEF`) that it
//! writes for Mach-O targets.

/// Each member whose name ends in `.o`, with its bytes, in archive order. `lib.rmeta` and the
/// symbol tables are skipped.
pub fn objects(bytes: &[u8]) -> Result<Vec<(String, &[u8])>, String> {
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
        } else if raw == "/" || raw == "/SYM64/" || raw.starts_with("__.SYMDEF") {
            (String::new(), data)
        } else if let Some(offset) = raw.strip_prefix('/') {
            let offset: usize = offset.parse().map_err(|_| format!("a bad long-name reference `{raw}`"))?;
            let tail = long_names.get(offset..).ok_or("a long name past its table")?;
            let end = tail.iter().position(|b| *b == b'\n' || *b == 0).unwrap_or(tail.len());
            (String::from_utf8_lossy(&tail[..end]).trim_end_matches('/').to_string(), data)
        } else {
            (raw.trim_end_matches('/').to_string(), data)
        };
        if name.ends_with(".o") {
            out.push((name, data));
        }
        // Members start on an even offset.
        at = start + size + (size & 1);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::objects;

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
        assert!(objects(b"not an archive").is_err());
        assert!(objects(&gnu[..gnu.len() - 3]).is_err());
    }
}
