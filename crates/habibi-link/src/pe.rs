//! PE32+ (Windows x86-64) executable writer.
//!
//! Inputs are COFF objects and archives of them. The image has a fixed base (no ASLR), so no
//! base relocations are written. Imports go through a normal `.idata` import directory; calls to
//! an undefined function `f` are routed through a `jmp [__imp_f]` thunk.
//!
//! Which DLL an imported name comes from is decided by a simple rule, since the linker sees only
//! symbol names: `WSA*` and the BSD socket calls come from `ws2_32.dll`, names starting with an
//! uppercase letter (the Win32 API) from `kernel32.dll`, and everything else (C functions such
//! as `puts` or `cos`) from the first library in `LinkOpts::needed_libs` that maps to a DLL
//! other than the system ones, falling back to `msvcrt.dll`.
//!
//! Verified by running the output under Wine. Never run on real Windows.
use crate::{Input, LinkError, LinkOpts};
use object::read::archive::ArchiveFile;
use object::{
    Object, ObjectSection, ObjectSymbol, RelocationFlags, RelocationTarget, SectionFlags,
    SymbolSection,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const IMAGE_BASE: u64 = 0x1_4000_0000;
const SECTION_ALIGN: u64 = 0x1000;
const FILE_ALIGN: u64 = 0x200;

const SCN_CODE: u32 = 0x20;
const SCN_INIT: u32 = 0x40;
const SCN_UNINIT: u32 = 0x80;
const SCN_COMDAT: u32 = 0x1000;
const SCN_REMOVE: u32 = 0x800;
const SCN_WRITE: u32 = 0x8000_0000;

fn align(v: u64, a: u64) -> u64 {
    v.div_ceil(a) * a
}

struct Blob {
    name: String,
    data: Vec<u8>,
    direct: bool,
}

fn is_coff(d: &[u8]) -> bool {
    d.len() > 20 && d[0] == 0x64 && d[1] == 0x86
}

fn expand(inputs: &[Input]) -> Result<Vec<Blob>, LinkError> {
    let mut out = Vec::new();
    for i in inputs {
        if i.bytes.starts_with(b"!<arch>\n") {
            let ar = ArchiveFile::parse(&i.bytes[..])
                .map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
            for m in ar.members() {
                let m = m.map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
                let data = m
                    .data(&i.bytes[..])
                    .map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
                if is_coff(data) {
                    out.push(Blob {
                        name: format!("{}({})", i.name, String::from_utf8_lossy(m.name())),
                        data: data.to_vec(),
                        direct: false,
                    });
                }
            }
        } else if is_coff(&i.bytes) {
            out.push(Blob {
                name: i.name.clone(),
                data: i.bytes.clone(),
                direct: true,
            });
        } else {
            return Err(LinkError::Parse(format!(
                "{}: not an x86-64 COFF object or archive",
                i.name
            )));
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Text,
    Rdata,
    Data,
    Bss,
}

fn classify(name: &str, flags: u32) -> Option<Class> {
    let base = name.split('$').next().unwrap_or(name);
    if flags & SCN_REMOVE != 0
        || base.starts_with(".debug")
        || base == ".drectve"
        || base == ".llvm_addrsig"
        || base == ".pdata"
        || base == ".xdata"
        || base == ".sxdata"
    {
        return None;
    }
    Some(if flags & SCN_CODE != 0 {
        Class::Text
    } else if flags & SCN_UNINIT != 0 && flags & SCN_INIT == 0 {
        Class::Bss
    } else if flags & SCN_WRITE != 0 {
        Class::Data
    } else {
        Class::Rdata
    })
}

fn section_align(flags: u32) -> u64 {
    match (flags >> 20) & 0xf {
        0 => 16,
        n => 1u64 << (n - 1),
    }
}

/// One loaded section.
struct Placed {
    blob: usize,
    index: object::SectionIndex,
    class: Class,
    align: u64,
    size: u64,
    /// Offset inside its class's output section.
    offset: u64,
}

/// What a symbol name resolves to.
#[derive(Clone)]
enum Def {
    /// (placed section index, offset in section)
    Section(usize, u64),
    Common(u64, u64),
}

fn known_system_dll(name: &str) -> Option<&'static str> {
    const SOCKETS: &[&str] = &[
        "socket",
        "bind",
        "listen",
        "accept",
        "getsockname",
        "recv",
        "send",
        "closesocket",
        "setsockopt",
        "connect",
        "ntohs",
        "htons",
        "select",
        "ioctlsocket",
    ];
    if name.starts_with("WSA") || SOCKETS.contains(&name) {
        Some("ws2_32.dll")
    } else if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
        Some("kernel32.dll")
    } else {
        None
    }
}

pub fn link(inputs: &[Input], opts: &LinkOpts) -> Result<Vec<u8>, LinkError> {
    let blobs = expand(inputs)?;
    let files: Vec<object::File> = blobs
        .iter()
        .map(|b| {
            object::File::parse(&b.data[..])
                .map_err(|e| LinkError::Parse(format!("{}: {e}", b.name)))
        })
        .collect::<Result<_, _>>()?;

    // ---- which members to load: every direct object, plus archive members that define something needed
    let mut loaded: Vec<usize> = (0..blobs.len()).filter(|&i| blobs[i].direct).collect();
    let mut in_set: BTreeSet<usize> = loaded.iter().copied().collect();
    let defines = |f: &object::File| -> Vec<String> {
        f.symbols()
            .filter(|s| s.is_global() && !s.is_undefined())
            .filter_map(|s| s.name().ok().map(str::to_string))
            .collect()
    };
    let undefined_of = |f: &object::File| -> Vec<String> {
        f.symbols()
            .filter(|s| s.is_undefined() && !s.is_weak())
            .filter_map(|s| s.name().ok().map(str::to_string))
            .collect()
    };
    let mut provider: HashMap<String, usize> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        if !blobs[i].direct {
            for n in defines(f) {
                provider.entry(n).or_insert(i);
            }
        }
    }
    let mut defined: BTreeSet<String> = BTreeSet::new();
    let mut work: Vec<String> = vec![opts.entry.clone()];
    for &i in &loaded {
        defined.extend(defines(&files[i]));
        work.extend(undefined_of(&files[i]));
    }
    while let Some(n) = work.pop() {
        if defined.contains(&n) {
            continue;
        }
        if let Some(&m) = provider.get(&n) {
            if in_set.insert(m) {
                loaded.push(m);
                defined.extend(defines(&files[m]));
                work.extend(undefined_of(&files[m]));
            }
        }
    }
    loaded.sort_unstable();

    // ---- sections and symbols
    let mut placed: Vec<Placed> = Vec::new();
    let mut section_of: HashMap<(usize, object::SectionIndex), usize> = HashMap::new();
    let mut globals: HashMap<String, Def> = HashMap::new();
    for &bi in &loaded {
        let f = &files[bi];
        for sec in f.sections() {
            let SectionFlags::Coff { characteristics } = sec.flags() else {
                continue;
            };
            let characteristics = characteristics.0;
            let name = sec.name().unwrap_or("");
            let Some(class) = classify(name, characteristics) else {
                continue;
            };
            if characteristics & SCN_COMDAT != 0 {
                // Keep the first copy of a COMDAT: skip when its main symbol is already defined.
                let main = f
                    .symbols()
                    .find(|s| s.is_global() && s.section() == SymbolSection::Section(sec.index()));
                if let Some(m) = main.and_then(|s| s.name().ok().map(str::to_string)) {
                    if globals.contains_key(&m) {
                        continue;
                    }
                }
            }
            let idx = placed.len();
            placed.push(Placed {
                blob: bi,
                index: sec.index(),
                class,
                align: section_align(characteristics),
                size: sec.size(),
                offset: 0,
            });
            section_of.insert((bi, sec.index()), idx);
        }
        for s in f.symbols() {
            if !s.is_global() || s.is_undefined() && !matches!(s.section(), SymbolSection::Common) {
                continue;
            }
            let Ok(name) = s.name() else { continue };
            match s.section() {
                SymbolSection::Section(si) => {
                    if let Some(&p) = section_of.get(&(bi, si)) {
                        globals
                            .entry(name.to_string())
                            .or_insert(Def::Section(p, s.address()));
                    }
                }
                SymbolSection::Common => {
                    globals
                        .entry(name.to_string())
                        .or_insert(Def::Common(s.size(), 16));
                }
                _ => {}
            }
        }
    }

    // ---- imports: names that are still undefined
    let mut imports: BTreeMap<String, ()> = BTreeMap::new();
    let mut direct_refs: BTreeSet<String> = BTreeSet::new();
    for &bi in &loaded {
        for s in files[bi].symbols() {
            if !s.is_undefined() || matches!(s.section(), SymbolSection::Common) {
                continue;
            }
            let Ok(name) = s.name() else { continue };
            if let Some(real) = name.strip_prefix("__imp_") {
                if !globals.contains_key(real) {
                    imports.insert(real.to_string(), ());
                }
            } else if !globals.contains_key(name)
                && !matches!(name, "__main" | "__chkstk" | "___chkstk_ms" | "_fltused")
                && !s.is_weak()
            {
                imports.insert(name.to_string(), ());
                direct_refs.insert(name.to_string());
            }
        }
    }
    // Runtime functions are never DLL imports: a missing one is a link error.
    let runtime_missing: Vec<String> = imports
        .keys()
        .filter(|n| n.starts_with("hb_"))
        .cloned()
        .collect();
    if !runtime_missing.is_empty() {
        return Err(LinkError::Undefined(runtime_missing));
    }
    imports.insert("ExitProcess".into(), ());
    if !globals.contains_key(&opts.entry) {
        return Err(LinkError::Undefined(vec![opts.entry.clone()]));
    }

    // The DLL for each import.
    let fallback = opts
        .needed_libs
        .iter()
        .map(|l| habibi_ir::lir::library_file(l, "windows"))
        .find(|d| !matches!(d.as_str(), "kernel32.dll" | "ws2_32.dll"))
        .unwrap_or_else(|| "msvcrt.dll".to_string());
    let mut by_dll: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for name in imports.keys() {
        let dll = known_system_dll(name)
            .map(str::to_string)
            .unwrap_or_else(|| fallback.clone());
        by_dll.entry(dll).or_default().push(name.clone());
    }

    // ---- layout
    let mut sizes = BTreeMap::new();
    for class in [Class::Text, Class::Rdata, Class::Data, Class::Bss] {
        let mut off = 0u64;
        for p in placed.iter_mut().filter(|p| p.class == class) {
            off = align(off, p.align.max(1));
            p.offset = off;
            off += p.size;
        }
        sizes.insert(class as u8, off);
    }
    let size_of = |c: Class| sizes[&(c as u8)];
    // commons go to the end of bss
    let mut bss = size_of(Class::Bss);
    let mut common_off: HashMap<String, u64> = HashMap::new();
    for (n, d) in &globals {
        if let Def::Common(sz, al) = d {
            bss = align(bss, *al);
            common_off.insert(n.clone(), bss);
            bss += sz;
        }
    }

    // generated code
    let need_chkstk = !globals.contains_key("__chkstk") && !globals.contains_key("___chkstk_ms");
    let need_main_stub = !globals.contains_key("__main");
    let user_text = size_of(Class::Text);
    let mut stub_off = align(user_text, 16);
    let mut late: HashMap<String, u64> = HashMap::new(); // name -> offset inside .text
    let thunk_names: Vec<String> = imports
        .keys()
        .filter(|n| direct_refs.contains(*n))
        .cloned()
        .collect();
    let mut thunk_at: HashMap<String, u64> = HashMap::new();
    for n in &thunk_names {
        thunk_at.insert(n.clone(), stub_off);
        stub_off += 8;
    }
    let entry_off = stub_off;
    stub_off += 24;
    let chkstk_off = stub_off;
    if need_chkstk {
        late.insert("__chkstk".into(), chkstk_off);
        late.insert("___chkstk_ms".into(), chkstk_off);
        stub_off += 64;
    }
    let main_stub_off = stub_off;
    if need_main_stub {
        late.insert("__main".into(), main_stub_off);
    }
    // `_fltused` only has to exist (the compiler emits it when floating point is used).
    late.insert("_fltused".into(), main_stub_off);
    stub_off += 16;
    let text_size = stub_off;

    let text_rva = SECTION_ALIGN;
    let rdata_rva = text_rva + align(text_size, SECTION_ALIGN);
    let rdata_size = size_of(Class::Rdata).max(1);

    // .idata layout (relative to its start)
    let ndll = by_dll.len() as u64;
    let mut idata_len = (ndll + 1) * 20;
    struct DllLayout {
        name: String,
        ilt: u64,
        iat: u64,
        name_off: u64,
        hints: Vec<(String, u64)>,
    }
    let mut layouts = Vec::new();
    for (dll, names) in &by_dll {
        let n = names.len() as u64 + 1;
        let ilt = idata_len;
        idata_len += n * 8;
        let iat = idata_len;
        idata_len += n * 8;
        let name_off = idata_len;
        idata_len += dll.len() as u64 + 1;
        idata_len = align(idata_len, 2);
        let mut hints = Vec::new();
        for nm in names {
            hints.push((nm.clone(), idata_len));
            idata_len += 2 + nm.len() as u64 + 1;
            idata_len = align(idata_len, 2);
        }
        layouts.push(DllLayout {
            name: dll.clone(),
            ilt,
            iat,
            name_off,
            hints,
        });
    }
    let idata_rva = rdata_rva + align(rdata_size, SECTION_ALIGN);
    let data_rva = idata_rva + align(idata_len, SECTION_ALIGN);
    let data_raw = size_of(Class::Data);
    let data_virtual =
        align(data_raw, 16) + (bss - size_of(Class::Bss)).max(0) + size_of(Class::Bss);
    // bss lives after the initialized data inside the same section
    let bss_base = align(data_raw, 16);
    let data_virtual = data_virtual.max(bss_base + bss).max(1);

    let iat_va = |name: &str| -> Option<u64> {
        for l in &layouts {
            if let Some(i) = l.hints.iter().position(|(n, _)| n == name) {
                return Some(IMAGE_BASE + idata_rva + l.iat + i as u64 * 8);
            }
        }
        None
    };

    let section_va = |p: usize| -> u64 {
        let pl = &placed[p];
        IMAGE_BASE
            + match pl.class {
                Class::Text => text_rva,
                Class::Rdata => rdata_rva,
                Class::Data => data_rva,
                Class::Bss => data_rva + bss_base,
            }
            + pl.offset
    };

    // ---- resolve a symbol to a virtual address
    let global_va = |name: &str| -> Option<u64> {
        if let Some(d) = globals.get(name) {
            return Some(match d {
                Def::Section(p, off) => section_va(*p) + off,
                Def::Common(..) => IMAGE_BASE + data_rva + bss_base + common_off[name],
            });
        }
        if let Some(&o) = late.get(name) {
            return Some(IMAGE_BASE + text_rva + o);
        }
        if let Some(real) = name.strip_prefix("__imp_") {
            return iat_va(real);
        }
        thunk_at.get(name).map(|&o| IMAGE_BASE + text_rva + o)
    };

    // ---- build section contents
    let mut text = vec![0xccu8; text_size as usize];
    let mut rdata = vec![0u8; rdata_size as usize];
    let mut data = vec![0u8; data_virtual as usize];
    let mut missing: BTreeSet<String> = BTreeSet::new();
    for (pi, p) in placed.iter().enumerate() {
        if p.class == Class::Bss {
            continue;
        }
        let f = &files[p.blob];
        let sec = f
            .section_by_index(p.index)
            .map_err(|e| LinkError::Parse(e.to_string()))?;
        let bytes = sec.data().map_err(|e| LinkError::Parse(e.to_string()))?;
        let (buf, base) = match p.class {
            Class::Text => (&mut text, 0),
            Class::Rdata => (&mut rdata, 0),
            _ => (&mut data, 0),
        };
        let at = (base + p.offset) as usize;
        buf[at..at + bytes.len()].copy_from_slice(bytes);

        let here = section_va(pi);
        for (off, rel) in sec.relocations() {
            let RelocationFlags::Coff { typ } = rel.flags() else {
                continue;
            };
            let typ = typ.0;
            let RelocationTarget::Symbol(si) = rel.target() else {
                return Err(LinkError::Reloc("relocation without a symbol".into()));
            };
            let sym = f
                .symbol_by_index(si)
                .map_err(|e| LinkError::Parse(e.to_string()))?;
            let name = sym.name().unwrap_or("");
            let target = match sym.section() {
                SymbolSection::Section(ts) if !sym.is_global() || sym.is_definition() => {
                    match section_of.get(&(p.blob, ts)) {
                        Some(&tp) => Some(section_va(tp) + sym.address()),
                        None => global_va(name),
                    }
                }
                SymbolSection::Absolute => Some(sym.address()),
                _ => global_va(name),
            };
            let Some(s) = target else {
                if sym.is_weak() {
                    continue;
                }
                missing.insert(name.to_string());
                continue;
            };
            let field = at + off as usize;
            let pva = here + off;
            let get32 =
                |b: &Vec<u8>| i32::from_le_bytes(b[field..field + 4].try_into().unwrap()) as i64;
            match typ {
                1 => {
                    let a = i64::from_le_bytes(buf[field..field + 8].try_into().unwrap());
                    buf[field..field + 8].copy_from_slice(&((s as i64 + a) as u64).to_le_bytes());
                }
                2 => {
                    let v = s as i64 + get32(buf);
                    let v32 = u32::try_from(v).map_err(|_| {
                        LinkError::Reloc(format!("{name}: absolute 32-bit address out of range"))
                    })?;
                    buf[field..field + 4].copy_from_slice(&v32.to_le_bytes());
                }
                3 => {
                    let v = (s as i64 - IMAGE_BASE as i64 + get32(buf)) as u32;
                    buf[field..field + 4].copy_from_slice(&v.to_le_bytes());
                }
                4..=9 => {
                    let extra = (typ - 4) as i64;
                    let v = s as i64 + get32(buf) - (pva as i64 + 4 + extra);
                    let v32 = i32::try_from(v).map_err(|_| {
                        LinkError::Reloc(format!("{name}: relative reference out of range"))
                    })?;
                    buf[field..field + 4].copy_from_slice(&v32.to_le_bytes());
                }
                other => {
                    return Err(LinkError::Reloc(format!(
                        "unsupported COFF relocation type {other} against {name}"
                    )))
                }
            }
        }
    }
    if !missing.is_empty() {
        return Err(LinkError::Undefined(missing.into_iter().collect()));
    }

    // thunks: jmp [rip + disp32]
    for n in &thunk_names {
        let at = thunk_at[n];
        let pva = IMAGE_BASE + text_rva + at;
        let slot = iat_va(n).expect("every thunk name is imported");
        let disp = (slot as i64 - (pva as i64 + 6)) as i32;
        text[at as usize..at as usize + 2].copy_from_slice(&[0xff, 0x25]);
        text[at as usize + 2..at as usize + 6].copy_from_slice(&disp.to_le_bytes());
    }
    // entry: sub rsp,40 ; call main ; mov ecx,eax ; call [ExitProcess]
    {
        let at = entry_off as usize;
        let mut code = vec![
            0x48, 0x83, 0xec, 0x28, 0xe8, 0, 0, 0, 0, 0x89, 0xc1, 0xff, 0x15, 0, 0, 0, 0,
        ];
        let call_pva = IMAGE_BASE + text_rva + entry_off + 4;
        let main_va = global_va(&opts.entry).expect("checked above");
        code[5..9]
            .copy_from_slice(&((main_va as i64 - (call_pva as i64 + 5)) as i32).to_le_bytes());
        let ex_pva = IMAGE_BASE + text_rva + entry_off + 11;
        let slot = iat_va("ExitProcess").expect("added above");
        code[13..17].copy_from_slice(&((slot as i64 - (ex_pva as i64 + 6)) as i32).to_le_bytes());
        text[at..at + code.len()].copy_from_slice(&code);
    }
    if need_chkstk {
        let code: &[u8] = &[
            0x51, 0x50, 0x48, 0x3d, 0x00, 0x10, 0x00, 0x00, 0x48, 0x8d, 0x4c, 0x24, 0x18, 0x72,
            0x18, 0x48, 0x81, 0xe9, 0x00, 0x10, 0x00, 0x00, 0x48, 0x85, 0x09, 0x48, 0x2d, 0x00,
            0x10, 0x00, 0x00, 0x48, 0x3d, 0x00, 0x10, 0x00, 0x00, 0x77, 0xe8, 0x48, 0x29, 0xc1,
            0x48, 0x85, 0x09, 0x58, 0x59, 0xc3,
        ];
        text[chkstk_off as usize..chkstk_off as usize + code.len()].copy_from_slice(code);
    }
    text[main_stub_off as usize] = 0xc3;

    // ---- .idata
    let mut idata = vec![0u8; idata_len as usize];
    for (d, l) in layouts.iter().enumerate() {
        let desc = d * 20;
        let put =
            |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put(&mut idata, desc, (idata_rva + l.ilt) as u32);
        put(&mut idata, desc + 12, (idata_rva + l.name_off) as u32);
        put(&mut idata, desc + 16, (idata_rva + l.iat) as u32);
        idata[l.name_off as usize..l.name_off as usize + l.name.len()]
            .copy_from_slice(l.name.as_bytes());
        for (i, (nm, hint_off)) in l.hints.iter().enumerate() {
            let entry = (idata_rva + hint_off).to_le_bytes();
            for table in [l.ilt, l.iat] {
                let at = (table + i as u64 * 8) as usize;
                idata[at..at + 8].copy_from_slice(&entry);
            }
            idata[*hint_off as usize + 2..*hint_off as usize + 2 + nm.len()]
                .copy_from_slice(nm.as_bytes());
        }
    }
    let import_dir = (idata_rva, (ndll + 1) * 20);
    let iat_start = layouts.first().map_or(0, |l| l.iat);
    let iat_end = layouts
        .last()
        .map_or(0, |l| l.iat + (l.hints.len() as u64 + 1) * 8);

    // ---- headers and file layout
    let headers_size = 0x400u64;
    let mut sections: Vec<(&str, u32, u64, &[u8], u64)> = Vec::new(); // name, flags, rva, raw, virtual size
    sections.push((".text", 0x6000_0020, text_rva, &text, text.len() as u64));
    sections.push((".rdata", 0x4000_0040, rdata_rva, &rdata, rdata.len() as u64));
    sections.push((".idata", 0xc000_0040, idata_rva, &idata, idata.len() as u64));
    let data_raw_len = align(data_raw.max(1), 16).min(data.len() as u64) as usize;
    sections.push((
        ".data",
        0xc000_0040,
        data_rva,
        &data[..data_raw_len],
        data_virtual,
    ));

    let image_size = data_rva + align(data_virtual, SECTION_ALIGN);
    let mut out = vec![0u8; headers_size as usize];
    out[0..2].copy_from_slice(b"MZ");
    out[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
    let mut h = Vec::new();
    h.extend_from_slice(b"PE\0\0");
    h.extend_from_slice(&0x8664u16.to_le_bytes());
    h.extend_from_slice(&(sections.len() as u16).to_le_bytes());
    h.extend_from_slice(&[0; 12]); // timestamp, symbol table (none)
    h.extend_from_slice(&240u16.to_le_bytes());
    h.extend_from_slice(&0x0023u16.to_le_bytes()); // EXECUTABLE | LARGE_ADDRESS_AWARE | RELOCS_STRIPPED
                                                   // optional header
    h.extend_from_slice(&0x20bu16.to_le_bytes());
    h.extend_from_slice(&[14, 0]);
    h.extend_from_slice(&(text.len() as u32).to_le_bytes());
    h.extend_from_slice(&((rdata.len() + data_raw_len) as u32).to_le_bytes());
    h.extend_from_slice(&(bss as u32).to_le_bytes());
    let entry_rva = (text_rva + entry_off) as u32;
    h.extend_from_slice(&entry_rva.to_le_bytes());
    h.extend_from_slice(&(text_rva as u32).to_le_bytes());
    h.extend_from_slice(&IMAGE_BASE.to_le_bytes());
    h.extend_from_slice(&(SECTION_ALIGN as u32).to_le_bytes());
    h.extend_from_slice(&(FILE_ALIGN as u32).to_le_bytes());
    h.extend_from_slice(&[6, 0, 0, 0, 0, 0, 0, 0, 6, 0, 0, 0]); // OS 6.0, image 0.0, subsystem 6.0
    h.extend_from_slice(&0u32.to_le_bytes());
    h.extend_from_slice(&(image_size as u32).to_le_bytes());
    h.extend_from_slice(&(headers_size as u32).to_le_bytes());
    h.extend_from_slice(&0u32.to_le_bytes()); // checksum
    h.extend_from_slice(&3u16.to_le_bytes()); // console subsystem
    h.extend_from_slice(&0x0100u16.to_le_bytes()); // NX_COMPAT, no ASLR
    for v in [0x100000u64, 0x1000, 0x100000, 0x1000] {
        h.extend_from_slice(&v.to_le_bytes());
    }
    h.extend_from_slice(&0u32.to_le_bytes());
    h.extend_from_slice(&16u32.to_le_bytes());
    for i in 0..16 {
        let (rva, size) = match i {
            1 => (import_dir.0 as u32, import_dir.1 as u32),
            12 => ((idata_rva + iat_start) as u32, (iat_end - iat_start) as u32),
            _ => (0, 0),
        };
        h.extend_from_slice(&rva.to_le_bytes());
        h.extend_from_slice(&size.to_le_bytes());
    }
    let mut file_off = headers_size;
    let mut bodies: Vec<(u64, &[u8])> = Vec::new();
    for (name, flags, rva, raw, vsize) in &sections {
        let raw_size = align(raw.len() as u64, FILE_ALIGN);
        let mut hdr = [0u8; 40];
        hdr[..name.len()].copy_from_slice(name.as_bytes());
        hdr[8..12].copy_from_slice(&(*vsize as u32).to_le_bytes());
        hdr[12..16].copy_from_slice(&(*rva as u32).to_le_bytes());
        hdr[16..20].copy_from_slice(&(raw_size as u32).to_le_bytes());
        hdr[20..24].copy_from_slice(&(file_off as u32).to_le_bytes());
        hdr[36..40].copy_from_slice(&flags.to_le_bytes());
        h.extend_from_slice(&hdr);
        bodies.push((file_off, raw));
        file_off += raw_size;
    }
    out[0x40..0x40 + h.len()].copy_from_slice(&h);
    out.resize(file_off as usize, 0);
    for (off, raw) in bodies {
        out[off as usize..off as usize + raw.len()].copy_from_slice(raw);
    }
    Ok(out)
}
