//! ELF64 writer: symbol resolution, layout, relocation and the dynamic section.
//!
//! The output is a non-PIE `ET_EXEC` image at a fixed base address, so every
//! reference to something defined in the program is resolved to a final address
//! here. Only imported C functions and data need the dynamic loader: each import
//! gets a GOT slot (filled by `GLOB_DAT` at load time, with `BIND_NOW`) and a PLT
//! stub that jumps through that slot.
use crate::input::Blob;
use crate::{LinkError, LinkOpts, Target};
use object::{
    Architecture, Object, ObjectSection, ObjectSymbol, RelocationFlags, RelocationTarget,
    SectionFlags, SectionIndex, SymbolSection,
};
use std::collections::{HashMap, HashSet};

type File<'a> = object::File<'a, &'a [u8]>;

const BASE: u64 = 0x40_0000;
const PAGE: u64 = 0x1000;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Text,
    Ro,
    Init,
    Fini,
    Data,
    Bss,
}

/// Where a symbol ended up, before final addresses are known.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Res {
    In(Kind, u64),
    Abs(u64),
    Import(usize),
    Zero,
}

#[derive(Clone, Copy)]
struct Def {
    sec: SectionIndex,
    obj: usize,
    off: u64,
    weak: bool,
}

enum GDef {
    Sec(Def),
    Abs(u64),
    Common { size: u64, align: u64 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Arch {
    X86,
    Arm,
}

mod x86 {
    pub const R_64: u32 = 1;
    pub const R_PC32: u32 = 2;
    pub const R_PLT32: u32 = 4;
    pub const R_GLOB_DAT: u32 = 6;
    pub const R_GOTPCREL: u32 = 9;
    pub const R_32: u32 = 10;
    pub const R_32S: u32 = 11;
    pub const R_PC64: u32 = 24;
    pub const R_GOTPCRELX: u32 = 41;
    pub const R_REX_GOTPCRELX: u32 = 42;
}

mod arm {
    pub const R_ABS64: u32 = 257;
    pub const R_ABS32: u32 = 258;
    pub const R_PREL64: u32 = 260;
    pub const R_PREL32: u32 = 261;
    pub const R_ADR_PREL_LO21: u32 = 274;
    pub const R_ADR_PREL_PG_HI21: u32 = 275;
    pub const R_ADD_ABS_LO12_NC: u32 = 277;
    pub const R_LDST8: u32 = 278;
    pub const R_JUMP26: u32 = 282;
    pub const R_CALL26: u32 = 283;
    pub const R_LDST16: u32 = 284;
    pub const R_LDST32: u32 = 285;
    pub const R_LDST64: u32 = 286;
    pub const R_LDST128: u32 = 299;
    pub const R_ADR_GOT_PAGE: u32 = 311;
    pub const R_LD64_GOT_LO12_NC: u32 = 312;
    pub const R_GLOB_DAT: u32 = 1025;
}

fn align_up(v: u64, a: u64) -> u64 {
    let a = a.max(1);
    v.div_ceil(a) * a
}

fn reloc_err<T>(msg: String) -> Result<T, LinkError> {
    Err(LinkError::Reloc(msg))
}

/// `sh_flags` bits we care about.
const SHF_WRITE: u64 = 1;
const SHF_ALLOC: u64 = 2;
const SHF_EXEC: u64 = 4;
const SHF_GROUP: u64 = 0x200;

const SHF_TLS: u64 = 0x400;

/// `(sh_type, sh_flags)` of an ELF section.
fn type_flags<'a>(s: &object::Section<'a, '_, &'a [u8]>) -> (u32, u64) {
    match s.flags() {
        SectionFlags::Elf { sh_type, sh_flags } => (sh_type.0, sh_flags.0),
        _ => (0, 0),
    }
}

fn flags_of<'a>(s: &object::Section<'a, '_, &'a [u8]>) -> u64 {
    type_flags(s).1
}

struct Placed {
    kind: Kind,
    off: u64,
}

struct Reloc {
    obj: usize,
    kind: Kind,
    /// offset of the patched field within its output section
    at: u64,
    r_type: u32,
    res: Res,
    addend: i64,
}

/// Classify an input section; `None` means it is not loaded.
fn section_kind<'a>(s: &object::Section<'a, '_, &'a [u8]>) -> Result<Option<Kind>, LinkError> {
    let (ty, fl) = type_flags(s);
    if fl & SHF_ALLOC == 0 {
        return Ok(None);
    }
    let name = s.name().unwrap_or("");
    if name.starts_with(".note") || name == ".comment" {
        return Ok(None);
    }
    if s.size() == 0 {
        return Ok(None);
    }
    if fl & SHF_TLS != 0 {
        return Err(LinkError::Unsupported(format!(
            "thread-local section '{name}'"
        )));
    }
    Ok(Some(match ty {
        14 => Kind::Init,
        15 => Kind::Fini,
        16 => return Err(LinkError::Unsupported("DT_PREINIT_ARRAY".into())),
        8 if fl & SHF_WRITE != 0 => Kind::Bss,
        _ if fl & SHF_EXEC != 0 => Kind::Text,
        _ if fl & SHF_WRITE != 0 => Kind::Data,
        _ => Kind::Ro,
    }))
}

struct State<'a> {
    blobs: &'a [Blob],
    files: Vec<File<'a>>,
    live: Vec<bool>,
    globals: HashMap<String, GDef>,
    /// Sections of duplicate COMDAT-style definitions that lost.
    discard: HashSet<(usize, SectionIndex)>,
    provider: HashMap<String, usize>,
    queue: Vec<String>,
}

impl<'a> State<'a> {
    fn in_group(&self, obj: usize, sec: SectionIndex) -> bool {
        self.files[obj]
            .section_by_index(sec)
            .map(|s| flags_of(&s) & SHF_GROUP != 0)
            .unwrap_or(false)
    }

    fn activate(&mut self, i: usize) -> Result<(), LinkError> {
        self.live[i] = true;
        let mut defs = Vec::new();
        let mut undef = Vec::new();
        for sym in self.files[i].symbols() {
            if sym.is_local() {
                continue;
            }
            let name = sym
                .name()
                .map_err(|e| LinkError::Parse(e.to_string()))?
                .to_string();
            if name.is_empty() {
                continue;
            }
            match sym.section() {
                SymbolSection::Undefined => {
                    if !sym.is_weak() {
                        undef.push(name);
                    }
                }
                SymbolSection::Section(s) => defs.push((
                    name,
                    GDef::Sec(Def {
                        obj: i,
                        sec: s,
                        off: sym.address(),
                        weak: sym.is_weak(),
                    }),
                )),
                SymbolSection::Absolute => defs.push((name, GDef::Abs(sym.address()))),
                SymbolSection::Common => defs.push((
                    name,
                    GDef::Common {
                        size: sym.size(),
                        align: sym.address().max(1),
                    },
                )),
                _ => {}
            }
        }
        for (name, new) in defs {
            match (self.globals.get(&name), &new) {
                (None, _) => {
                    self.globals.insert(name, new);
                }
                (Some(GDef::Sec(old)), GDef::Sec(n)) => {
                    let (old, n) = (*old, *n);
                    if old.weak && !n.weak {
                        self.discard.insert((old.obj, old.sec));
                        self.globals.insert(name, new);
                    } else if n.weak {
                        // keep the existing one
                    } else if self.in_group(old.obj, old.sec) || self.in_group(n.obj, n.sec) {
                        self.discard.insert((n.obj, n.sec));
                    } else {
                        return Err(LinkError::Duplicate(name));
                    }
                }
                (Some(GDef::Common { .. }), GDef::Sec(_)) => {
                    self.globals.insert(name, new);
                }
                (Some(_), GDef::Common { .. }) => {}
                (Some(_), _) => return Err(LinkError::Duplicate(name)),
            }
        }
        self.queue.extend(undef);
        Ok(())
    }
}

struct Imports {
    names: Vec<String>,
    index: HashMap<String, usize>,
}

impl Imports {
    fn get(&mut self, name: &str) -> usize {
        if let Some(&i) = self.index.get(name) {
            return i;
        }
        self.names.push(name.to_string());
        self.index.insert(name.to_string(), self.names.len() - 1);
        self.names.len() - 1
    }
}

pub fn link(blobs: &[Blob], opts: &LinkOpts) -> Result<Vec<u8>, LinkError> {
    let arch = match opts.target {
        Target::LinuxArm64 => Arch::Arm,
        _ => Arch::X86,
    };
    let freebsd = opts.target == Target::FreebsdAmd64;

    // ---- parse and check inputs
    let mut files = Vec::new();
    for b in blobs {
        let f =
            File::parse(&b.data[..]).map_err(|e| LinkError::Parse(format!("{}: {e}", b.name)))?;
        let ok = match (arch, f.architecture()) {
            (Arch::X86, Architecture::X86_64) | (Arch::Arm, Architecture::Aarch64) => true,
            _ => false,
        };
        if !ok {
            return Err(LinkError::Parse(format!(
                "{}: object is for {:?}, not for this target",
                b.name,
                f.architecture()
            )));
        }
        files.push(f);
    }
    let n = files.len();
    let mut st = State {
        blobs,
        files,
        live: vec![false; n],
        globals: HashMap::new(),
        discard: HashSet::new(),
        provider: HashMap::new(),
        queue: vec![],
    };

    // ---- which archive member defines which symbol
    for i in 0..n {
        if blobs[i].direct {
            continue;
        }
        for sym in st.files[i].symbols() {
            if sym.is_local() || sym.is_undefined() || sym.name().map_or(true, |n| n.is_empty()) {
                continue;
            }
            let name = sym.name().unwrap().to_string();
            let strong = !sym.is_weak();
            match st.provider.get(&name) {
                Some(_) if !strong => {}
                Some(&p) if blobs_weak(&st.files[p], &name) && strong => {
                    st.provider.insert(name, i);
                }
                Some(_) => {}
                None => {
                    st.provider.insert(name, i);
                }
            }
        }
    }

    // ---- pull in what is needed
    for i in 0..n {
        if blobs[i].direct {
            st.activate(i)?;
        }
    }
    st.queue.push(opts.entry.clone());
    while let Some(name) = st.queue.pop() {
        if st.globals.contains_key(&name) {
            continue;
        }
        if let Some(&p) = st.provider.get(&name) {
            if !st.live[p] {
                st.activate(p)?;
            }
        }
    }
    if !st.globals.contains_key(&opts.entry) {
        return Err(LinkError::Undefined(vec![opts.entry.clone()]));
    }

    // ---- place sections
    let mut size = HashMap::<Kind, u64>::new();
    let mut align = HashMap::<Kind, u64>::new();
    let mut placed: HashMap<(usize, SectionIndex), Placed> = HashMap::new();
    let mut order: Vec<(usize, SectionIndex)> = Vec::new();
    for i in 0..n {
        if !st.live[i] {
            continue;
        }
        for s in st.files[i].sections() {
            if st.discard.contains(&(i, s.index())) {
                continue;
            }
            let Some(kind) = section_kind(&s)? else {
                continue;
            };
            let a = s.align().max(1);
            let off = align_up(*size.get(&kind).unwrap_or(&0), a);
            size.insert(kind, off + s.size());
            let e = align.entry(kind).or_insert(1);
            *e = (*e).max(a);
            placed.insert((i, s.index()), Placed { kind, off });
            order.push((i, s.index()));
        }
    }

    // ---- resolve every relocation target (this decides imports and GOT slots)
    let mut imports = Imports {
        names: vec![],
        index: HashMap::new(),
    };
    let mut commons: HashMap<String, u64> = HashMap::new();
    let mut relocs: Vec<Reloc> = Vec::new();

    // An import for the C runtime start code.
    let start_import = match (arch, freebsd) {
        (_, false) => imports.get("__libc_start_main"),
        (_, true) => imports.get("exit"),
    };

    let resolve = |st: &State,
                   obj: usize,
                   target: RelocationTarget,
                   imports: &mut Imports,
                   commons: &mut HashMap<String, u64>,
                   size: &mut HashMap<Kind, u64>,
                   align: &mut HashMap<Kind, u64>|
     -> Result<Res, LinkError> {
        let sym = match target {
            RelocationTarget::Symbol(idx) => st.files[obj]
                .symbol_by_index(idx)
                .map_err(|e| LinkError::Parse(e.to_string()))?,
            RelocationTarget::Section(si) => {
                return match placed.get(&(obj, si)) {
                    Some(p) => Ok(Res::In(p.kind, p.off)),
                    None => reloc_err(format!(
                        "{}: relocation against a discarded section",
                        st.blobs[obj].name
                    )),
                }
            }
            RelocationTarget::Absolute => return Ok(Res::Abs(0)),
            _ => return reloc_err("unknown relocation target".into()),
        };
        if sym.is_local() {
            return match sym.section() {
                SymbolSection::Section(s) => match placed.get(&(obj, s)) {
                    Some(p) => Ok(Res::In(p.kind, p.off + sym.address())),
                    None => reloc_err(format!(
                        "{}: symbol in a section that is not loaded",
                        st.blobs[obj].name
                    )),
                },
                SymbolSection::Absolute => Ok(Res::Abs(sym.address())),
                _ => reloc_err(format!("{}: unresolvable local symbol", st.blobs[obj].name)),
            };
        }
        let name = sym.name().map_err(|e| LinkError::Parse(e.to_string()))?;
        match st.globals.get(name) {
            Some(GDef::Sec(d)) => match placed.get(&(d.obj, d.sec)) {
                Some(p) => Ok(Res::In(p.kind, p.off + d.off)),
                None => reloc_err(format!("'{name}' lives in a section that is not loaded")),
            },
            Some(GDef::Abs(a)) => Ok(Res::Abs(*a)),
            Some(GDef::Common {
                size: sz,
                align: al,
            }) => {
                if let Some(&o) = commons.get(name) {
                    return Ok(Res::In(Kind::Bss, o));
                }
                let o = align_up(*size.get(&Kind::Bss).unwrap_or(&0), *al);
                size.insert(Kind::Bss, o + sz);
                let e = align.entry(Kind::Bss).or_insert(1);
                *e = (*e).max(*al);
                commons.insert(name.to_string(), o);
                Ok(Res::In(Kind::Bss, o))
            }
            None if sym.is_weak() && sym.is_undefined() => Ok(Res::Zero),
            None => Ok(Res::Import(imports.get(name))),
        }
    };

    for &(obj, sec) in &order {
        let p = &placed[&(obj, sec)];
        let (kind, base) = (p.kind, p.off);
        let s = st.files[obj]
            .section_by_index(sec)
            .map_err(|e| LinkError::Parse(e.to_string()))?;
        for (off, r) in s.relocations() {
            let RelocationFlags::Elf { r_type } = r.flags() else {
                return reloc_err("non-ELF relocation".into());
            };
            let r_type = r_type.0;
            if r_type == 0 {
                continue;
            }
            let res = resolve(
                &st,
                obj,
                r.target(),
                &mut imports,
                &mut commons,
                &mut size,
                &mut align,
            )?;
            relocs.push(Reloc {
                obj,
                kind,
                at: base + off,
                r_type,
                res,
                addend: r.addend(),
            });
        }
    }
    let entry_res = {
        let Some(GDef::Sec(d)) = st.globals.get(&opts.entry) else {
            return Err(LinkError::Unsupported("entry must be a function".into()));
        };
        let p = placed
            .get(&(d.obj, d.sec))
            .ok_or_else(|| LinkError::Unsupported("entry section not loaded".into()))?;
        Res::In(p.kind, p.off + d.off)
    };

    // ---- GOT slots: one per import, plus one per defined symbol used through the GOT
    let mut got_of: HashMap<Res, usize> = HashMap::new();
    let mut got: Vec<Res> = Vec::new();
    for i in 0..imports.names.len() {
        got_of.insert(Res::Import(i), got.len());
        got.push(Res::Import(i));
    }
    let uses_got = |t: u32| match arch {
        Arch::X86 => matches!(t, x86::R_GOTPCREL | x86::R_GOTPCRELX | x86::R_REX_GOTPCRELX),
        Arch::Arm => matches!(t, arm::R_ADR_GOT_PAGE | arm::R_LD64_GOT_LO12_NC),
    };
    for r in &relocs {
        if uses_got(r.r_type) && !got_of.contains_key(&r.res) {
            got_of.insert(r.res, got.len());
            got.push(r.res);
        }
    }
    // Data relocations against imports become dynamic relocations.
    let abs64 = if arch == Arch::X86 {
        x86::R_64
    } else {
        arm::R_ABS64
    };
    let dyn_abs: Vec<usize> = (0..relocs.len())
        .filter(|&i| relocs[i].r_type == abs64 && matches!(relocs[i].res, Res::Import(_)))
        .collect();

    // ---- dynamic strings, needed libraries
    let os = opts.target.os();
    if std::env::var_os("HABIBI_LINK_TRACE").is_some() {
        eprintln!(
            "habibi-link: {} imports: {}",
            imports.names.len(),
            imports.names.join(" ")
        );
    }
    // A libc never exports compiler-runtime or Rust-mangled names. Importing one means the runtime
    // library needs a helper that no object provides, and the loader would stop the program at
    // start (exit 127) without saying why. Say it here instead.
    let bogus: Vec<String> = imports
        .names
        .iter()
        .filter(|n| {
            n.starts_with("_R")
                || n.starts_with("__aarch64_")
                || n.starts_with("__compilerrt")
                || n.contains("compiler_builtins")
        })
        .cloned()
        .collect();
    if !bogus.is_empty() {
        return Err(LinkError::Undefined(bogus));
    }
    let mut libs: Vec<String> = Vec::new();
    let mut stems = opts.needed_libs.clone();
    stems.push("c".into());
    for s in &stems {
        let f = habibi_ir::lir::library_file(s, os);
        if !libs.contains(&f) {
            libs.push(f);
        }
    }
    if os == "linux" && imports.names.iter().any(|n| n.starts_with("pthread_")) {
        // Older glibc keeps pthreads in libpthread; newer ships an empty stub of it.
        libs.push("libpthread.so.0".into());
    }
    if os == "freebsd" && imports.names.iter().any(|n| n.starts_with("pthread_")) {
        // FreeBSD keeps the real pthread functions in libthr, not libc.
        libs.push("libthr.so.3".into());
    }
    let mut dynstr = vec![0u8];
    let mut add_str = |s: &str| -> u32 {
        let o = dynstr.len() as u32;
        dynstr.extend_from_slice(s.as_bytes());
        dynstr.push(0);
        o
    };
    let lib_off: Vec<u32> = libs.iter().map(|l| add_str(l)).collect();
    let imp_off: Vec<u32> = imports.names.iter().map(|n| add_str(n)).collect();
    // FreeBSD's libc expects the executable itself to define `environ` (crt1 does that there).
    let environ_name = if freebsd {
        Some(add_str("environ"))
    } else {
        None
    };
    let progname_name = if freebsd {
        Some(add_str("__progname"))
    } else {
        None
    };

    let interp: &[u8] = match (freebsd, arch) {
        (true, _) => b"/libexec/ld-elf.so.1\0",
        (_, Arch::X86) => b"/lib64/ld-linux-x86-64.so.2\0",
        (_, Arch::Arm) => b"/lib/ld-linux-aarch64.so.1\0",
    };

    // ---- layout of the read/execute segment
    let nphdr = 6u64;
    let mut off = 64 + 56 * nphdr;
    let interp_off = off;
    off += interp.len() as u64;
    off = align_up(off, 8);
    let dynsym_off = off;
    let nsym = imports.names.len() as u64 + 1 + 2 * freebsd as u64;
    off += 24 * nsym;
    let dynstr_off = off;
    off += dynstr.len() as u64;
    off = align_up(off, 8);
    let hash_off = off;
    let nbucket = nsym.div_ceil(2).max(1);
    off += 4 * (2 + nbucket + nsym);
    off = align_up(off, 8);
    let rela_off = off;
    let nrela = imports.names.len() as u64 + dyn_abs.len() as u64;
    off += 24 * nrela;
    off = align_up(off, 16);
    let plt_stride: u64 = if arch == Arch::X86 { 8 } else { 16 };
    let plt_off = off;
    off += plt_stride * imports.names.len() as u64;
    off = align_up(off, 16);
    let start_off = off;
    off += 96;
    let sz = |k: Kind| *size.get(&k).unwrap_or(&0);
    let al = |k: Kind| *align.get(&k).unwrap_or(&1);
    off = align_up(off, al(Kind::Text));
    let text_off = off;
    off += sz(Kind::Text);
    off = align_up(off, al(Kind::Ro));
    let ro_off = off;
    off += sz(Kind::Ro);
    let rx_end = off;

    // ---- read/write segment
    let rw_off = align_up(rx_end, 16);
    let rw_vaddr = align_up(BASE + rx_end, PAGE) + (rw_off & (PAGE - 1));
    let mut roff = 0u64; // relative to rw start
    roff = align_up(roff, al(Kind::Init).max(8));
    let init_r = roff;
    roff += sz(Kind::Init);
    roff = align_up(roff, al(Kind::Fini).max(8));
    let fini_r = roff;
    roff += sz(Kind::Fini);
    roff = align_up(roff, 16);
    let dyn_r = roff;
    let ndyn = libs.len() as u64 + 14;
    roff += 16 * ndyn;
    roff = align_up(roff, 8);
    let got_r = roff;
    roff += 8 * got.len() as u64;
    roff = align_up(roff, 8);
    let environ_r = roff;
    let progname_r = roff + 8;
    if freebsd {
        roff += 16;
    }
    roff = align_up(roff, al(Kind::Data));
    let data_r = roff;
    roff += sz(Kind::Data);
    let filesz = roff;
    roff = align_up(roff, al(Kind::Bss));
    let bss_r = roff;
    roff += sz(Kind::Bss);
    let memsz = roff;

    let v = |o: u64| BASE + o; // vaddr of a file offset in the RX segment
    let w = |r: u64| rw_vaddr + r; // vaddr of an offset in the RW segment
    let kind_base = |k: Kind| -> u64 {
        match k {
            Kind::Text => v(text_off),
            Kind::Ro => v(ro_off),
            Kind::Init => w(init_r),
            Kind::Fini => w(fini_r),
            Kind::Data => w(data_r),
            Kind::Bss => w(bss_r),
        }
    };
    let plt_addr = |i: usize| v(plt_off) + plt_stride * i as u64;
    let got_addr = |i: usize| w(got_r) + 8 * i as u64;
    let addr_of = |res: Res| -> u64 {
        match res {
            Res::In(k, o) => kind_base(k) + o,
            Res::Abs(a) => a,
            Res::Zero => 0,
            Res::Import(i) => plt_addr(i),
        }
    };

    // ---- output image
    let total = (rw_off + filesz) as usize;
    let mut img = vec![0u8; total];
    // Section contents.
    let place_at = |k: Kind| -> usize {
        match k {
            Kind::Text => text_off as usize,
            Kind::Ro => ro_off as usize,
            Kind::Init => (rw_off + init_r) as usize,
            Kind::Fini => (rw_off + fini_r) as usize,
            Kind::Data => (rw_off + data_r) as usize,
            Kind::Bss => usize::MAX,
        }
    };
    for &(obj, sec) in &order {
        let p = &placed[&(obj, sec)];
        if p.kind == Kind::Bss {
            continue;
        }
        let s = st.files[obj].section_by_index(sec).unwrap();
        let data = s.data().map_err(|e| LinkError::Parse(e.to_string()))?;
        let at = place_at(p.kind) + p.off as usize;
        img[at..at + data.len()].copy_from_slice(data);
    }

    // ---- apply relocations
    let mut dyn_relas: Vec<(u64, u64, i64)> = Vec::new(); // (offset, info, addend)
    for (i, r) in relocs.iter().enumerate() {
        let name = &st.blobs[r.obj].name;
        if r.kind == Kind::Bss {
            return reloc_err(format!("{name}: relocation inside .bss"));
        }
        let p = kind_base(r.kind) + r.at;
        let pos = place_at(r.kind) + r.at as usize;
        let a = r.addend;
        let s_final = addr_of(r.res);
        let s = s_final as i64;
        let pi = p as i64;
        let gslot = |res: Res| got_addr(got_of[&res]) as i64;
        let put32 = |img: &mut Vec<u8>, v: i64, signed: bool| -> Result<(), LinkError> {
            let ok = if signed {
                i32::try_from(v).is_ok()
            } else {
                u32::try_from(v).is_ok()
            };
            if !ok {
                return reloc_err(format!(
                    "{name}: value {v:#x} does not fit in 32 bits (type {})",
                    r.r_type
                ));
            }
            img[pos..pos + 4].copy_from_slice(&(v as u32).to_le_bytes());
            Ok(())
        };
        match arch {
            Arch::X86 => match r.r_type {
                x86::R_64 => {
                    if let Res::Import(imp) = r.res {
                        dyn_relas.push((p, ((imp as u64 + 1) << 32) | x86::R_64 as u64, a));
                        let _ = i;
                    } else {
                        img[pos..pos + 8].copy_from_slice(&((s + a) as u64).to_le_bytes());
                    }
                }
                x86::R_PC32 | x86::R_PLT32 => put32(&mut img, s + a - pi, true)?,
                x86::R_PC64 => {
                    img[pos..pos + 8].copy_from_slice(&((s + a - pi) as u64).to_le_bytes())
                }
                x86::R_GOTPCREL | x86::R_GOTPCRELX | x86::R_REX_GOTPCRELX => {
                    put32(&mut img, gslot(r.res) + a - pi, true)?
                }
                x86::R_32 => {
                    if matches!(r.res, Res::Import(_)) {
                        return reloc_err(format!(
                            "{name}: absolute 32-bit reference to an imported symbol"
                        ));
                    }
                    put32(&mut img, s + a, false)?
                }
                x86::R_32S => {
                    if matches!(r.res, Res::Import(_)) {
                        return reloc_err(format!(
                            "{name}: absolute 32-bit reference to an imported symbol"
                        ));
                    }
                    put32(&mut img, s + a, true)?
                }
                t => return reloc_err(format!("{name}: unsupported x86-64 relocation type {t}")),
            },
            Arch::Arm => {
                let word = u32::from_le_bytes(img[pos..pos + 4].try_into().unwrap());
                let set =
                    |img: &mut Vec<u8>, w: u32| img[pos..pos + 4].copy_from_slice(&w.to_le_bytes());
                let page = |x: i64| x & !0xfff;
                let adrp = |word: u32, target: i64| -> Result<u32, LinkError> {
                    let d = (page(target) - page(pi)) >> 12;
                    if !(-(1 << 20)..(1 << 20)).contains(&d) {
                        return reloc_err(format!("{name}: adrp out of range"));
                    }
                    let d = d as u32 & 0x1f_ffff;
                    Ok((word & !((3 << 29) | (0x7ffff << 5))) | ((d & 3) << 29) | ((d >> 2) << 5))
                };
                let lo12 = |word: u32, target: i64, shift: u32| -> Result<u32, LinkError> {
                    let l = (target & 0xfff) as u32;
                    if l & ((1 << shift) - 1) != 0 {
                        return reloc_err(format!("{name}: misaligned low-12 relocation"));
                    }
                    Ok((word & !(0xfff << 10)) | ((l >> shift) << 10))
                };
                match r.r_type {
                    arm::R_ABS64 => {
                        if let Res::Import(imp) = r.res {
                            dyn_relas.push((p, ((imp as u64 + 1) << 32) | arm::R_ABS64 as u64, a));
                        } else {
                            img[pos..pos + 8].copy_from_slice(&((s + a) as u64).to_le_bytes());
                        }
                    }
                    arm::R_ABS32 => put32(&mut img, s + a, false)?,
                    arm::R_PREL32 => put32(&mut img, s + a - pi, true)?,
                    arm::R_PREL64 => {
                        img[pos..pos + 8].copy_from_slice(&((s + a - pi) as u64).to_le_bytes())
                    }
                    arm::R_CALL26 | arm::R_JUMP26 => {
                        let d = s + a - pi;
                        if d % 4 != 0 || !(-(1 << 27)..(1 << 27)).contains(&d) {
                            return reloc_err(format!("{name}: branch target out of range"));
                        }
                        set(
                            &mut img,
                            (word & 0xfc00_0000) | ((d >> 2) as u32 & 0x03ff_ffff),
                        );
                    }
                    arm::R_ADR_PREL_PG_HI21 => set(&mut img, adrp(word, s + a)?),
                    arm::R_ADR_PREL_LO21 => {
                        let d = s + a - pi;
                        if !(-(1 << 20)..(1 << 20)).contains(&d) {
                            return reloc_err(format!("{name}: adr out of range"));
                        }
                        let d = d as u32 & 0x1f_ffff;
                        set(
                            &mut img,
                            (word & !((3 << 29) | (0x7ffff << 5)))
                                | ((d & 3) << 29)
                                | ((d >> 2) << 5),
                        );
                    }
                    arm::R_ADD_ABS_LO12_NC => set(&mut img, lo12(word, s + a, 0)?),
                    arm::R_LDST8 => set(&mut img, lo12(word, s + a, 0)?),
                    arm::R_LDST16 => set(&mut img, lo12(word, s + a, 1)?),
                    arm::R_LDST32 => set(&mut img, lo12(word, s + a, 2)?),
                    arm::R_LDST64 => set(&mut img, lo12(word, s + a, 3)?),
                    arm::R_LDST128 => set(&mut img, lo12(word, s + a, 4)?),
                    arm::R_ADR_GOT_PAGE => set(&mut img, adrp(word, gslot(r.res) + a)?),
                    arm::R_LD64_GOT_LO12_NC => set(&mut img, lo12(word, gslot(r.res) + a, 3)?),
                    t => {
                        return reloc_err(format!(
                            "{name}: unsupported aarch64 relocation type {t}"
                        ))
                    }
                }
            }
        }
    }

    // ---- GOT contents, PLT stubs, start stub
    let glob_dat = if arch == Arch::X86 {
        x86::R_GLOB_DAT
    } else {
        arm::R_GLOB_DAT
    };
    let mut relas: Vec<(u64, u64, i64)> = Vec::new();
    for (gi, g) in got.iter().enumerate() {
        match g {
            Res::Import(i) => {
                relas.push((got_addr(gi), ((*i as u64 + 1) << 32) | glob_dat as u64, 0))
            }
            other => {
                let at = (rw_off + got_r) as usize + 8 * gi;
                img[at..at + 8].copy_from_slice(&addr_of(*other).to_le_bytes());
            }
        }
    }
    relas.extend(dyn_relas);
    assert_eq!(relas.len() as u64, nrela);

    for i in 0..imports.names.len() {
        let at = (plt_off + plt_stride * i as u64) as usize;
        let stub = plt_addr(i);
        let slot = got_addr(got_of[&Res::Import(i)]);
        match arch {
            Arch::X86 => {
                let d = slot as i64 - (stub as i64 + 6);
                img[at..at + 2].copy_from_slice(&[0xff, 0x25]);
                img[at + 2..at + 6].copy_from_slice(&(d as i32).to_le_bytes());
                img[at + 6..at + 8].copy_from_slice(&[0xcc, 0xcc]);
            }
            Arch::Arm => {
                let ins = [
                    adrp_word(16, stub, slot),
                    0xf940_0211 | ((((slot & 0xfff) >> 3) as u32) << 10),
                    0xd61f_0220,
                    0xd503_201f,
                ];
                for (k, w) in ins.iter().enumerate() {
                    img[at + 4 * k..at + 4 * k + 4].copy_from_slice(&w.to_le_bytes());
                }
            }
        }
    }

    let entry_addr = addr_of(entry_res);
    let start_addr = v(start_off);
    let start_slot = got_addr(got_of[&Res::Import(start_import)]);
    let code: Vec<u8> = match (arch, freebsd) {
        (Arch::X86, false) => {
            let mut c = vec![
                0x31, 0xed, // xor ebp, ebp
                0x49, 0x89, 0xd1, // mov r9, rdx (rtld_fini)
                0x5e, // pop rsi (argc)
                0x48, 0x89, 0xe2, // mov rdx, rsp (argv)
                0x48, 0x83, 0xe4, 0xf0, // and rsp, -16
                0x50, // push rax
                0x54, // push rsp (stack_end)
                0x45, 0x31, 0xc0, // xor r8d, r8d (fini)
                0x31, 0xc9, // xor ecx, ecx (init)
                0x48, 0xc7, 0xc7, // mov rdi, main
            ];
            c.extend_from_slice(&(entry_addr as u32).to_le_bytes());
            c.extend_from_slice(&[0xff, 0x15]);
            let next = start_addr + c.len() as u64 + 4;
            c.extend_from_slice(&((start_slot as i64 - next as i64) as i32).to_le_bytes());
            c.push(0xf4);
            c
        }
        (Arch::X86, true) => {
            // FreeBSD enters with %rdi = pointer to argc. Set environ, call main, exit(result).
            let env_cell = w(environ_r);
            let prog_cell = w(progname_r);
            let mut c = vec![
                0x49, 0x89, 0xfc, // mov r12, rdi
                0x48, 0x83, 0xe4,
                0xf0, // and rsp, -16 (the ABI wants 16-byte alignment at every call)
                0x49, 0x8b, 0x3c, 0x24, // mov rdi, [r12]
                0x49, 0x8d, 0x74, 0x24, 0x08, // lea rsi, [r12+8]
                0x48, 0x8d, 0x54, 0xfe, 0x08, // lea rdx, [rsi+rdi*8+8]
                0x48, 0x8b, 0x06, // mov rax, [rsi]  (argv[0])
                0x48, 0x8d, 0x0d, // lea rcx, [rip+__progname]
            ];
            let next = start_addr + c.len() as u64 + 4;
            c.extend_from_slice(&((prog_cell as i64 - next as i64) as i32).to_le_bytes());
            c.extend_from_slice(&[0x48, 0x89, 0x01]); // mov [rcx], rax
            c.extend_from_slice(&[0x48, 0x8d, 0x05]); // lea rax, [rip+environ]
            let next = start_addr + c.len() as u64 + 4;
            c.extend_from_slice(&((env_cell as i64 - next as i64) as i32).to_le_bytes());
            c.extend_from_slice(&[0x48, 0x89, 0x10]); // mov [rax], rdx
            c.push(0xe8);
            let next = start_addr + c.len() as u64 + 4;
            c.extend_from_slice(&((entry_addr as i64 - next as i64) as i32).to_le_bytes());
            c.extend_from_slice(&[0x89, 0xc7]); // mov edi, eax
            c.extend_from_slice(&[0xff, 0x15]);
            let next = start_addr + c.len() as u64 + 4;
            c.extend_from_slice(&((start_slot as i64 - next as i64) as i32).to_le_bytes());
            c.push(0xf4);
            c
        }
        (Arch::Arm, _) => {
            let mut words: Vec<u32> = vec![
                0xd280_001d,                                                 // mov x29, #0
                0xd280_001e,                                                 // mov x30, #0
                0xaa00_03e5, // mov x5, x0 (rtld_fini)
                0xf940_03e1, // ldr x1, [sp] (argc)
                0x9100_23e2, // add x2, sp, #8 (argv)
                0x9100_03e6, // mov x6, sp (stack_end)
                0x927c_eccf, // and sp, x6, #-16
                0xd280_0003, // mov x3, #0 (init)
                0xd280_0004, // mov x4, #0 (fini)
                0xd280_0000 | (((entry_addr & 0xffff) as u32) << 5), // movz x0, #lo16(main)
                0xf2a0_0000 | ((((entry_addr >> 16) & 0xffff) as u32) << 5), // movk x0, #hi16(main), lsl 16
            ];
            let here = start_addr + 4 * words.len() as u64;
            words.push(adrp_word(7, here, start_slot));
            words.push(0xf940_00e7 | ((((start_slot & 0xfff) >> 3) as u32) << 10)); // ldr x7, [x7, #lo12]
            words.push(0xd63f_00e0); // blr x7
            words.push(0xd420_0000); // brk #0
            words.iter().flat_map(|w| w.to_le_bytes()).collect()
        }
    };
    assert!(code.len() <= 96);
    img[start_off as usize..start_off as usize + code.len()].copy_from_slice(&code);

    // ---- dynamic symbols, hash, rela, dynamic section
    let put64 =
        |img: &mut Vec<u8>, at: usize, v: u64| img[at..at + 8].copy_from_slice(&v.to_le_bytes());
    let put32f =
        |img: &mut Vec<u8>, at: usize, v: u32| img[at..at + 4].copy_from_slice(&v.to_le_bytes());
    for (i, o) in imp_off.iter().enumerate() {
        let at = dynsym_off as usize + 24 * (i + 1);
        put32f(&mut img, at, *o);
        img[at + 4] = 0x10; // STB_GLOBAL, STT_NOTYPE
    }
    if let Some(name) = environ_name {
        let at = dynsym_off as usize + 24 * (imports.names.len() + 1);
        put32f(&mut img, at, name);
        img[at + 4] = 0x11; // STB_GLOBAL, STT_OBJECT
        img[at + 6..at + 8].copy_from_slice(&0xfff1u16.to_le_bytes()); // SHN_ABS: a defined symbol
        put64(&mut img, at + 8, w(environ_r));
        put64(&mut img, at + 16, 8);
    }
    if let Some(name) = progname_name {
        let at = dynsym_off as usize + 24 * (imports.names.len() + 2);
        put32f(&mut img, at, name);
        img[at + 4] = 0x11;
        img[at + 6..at + 8].copy_from_slice(&0xfff1u16.to_le_bytes());
        put64(&mut img, at + 8, w(progname_r));
        put64(&mut img, at + 16, 8);
    }
    img[dynstr_off as usize..dynstr_off as usize + dynstr.len()].copy_from_slice(&dynstr);
    {
        let at = hash_off as usize;
        let mut buckets = vec![0u32; nbucket as usize];
        let mut chain = vec![0u32; nsym as usize];
        let mut hashed: Vec<&str> = imports.names.iter().map(|n| n.as_str()).collect();
        if freebsd {
            hashed.push("environ");
            hashed.push("__progname");
        }
        for (i, name) in hashed.iter().enumerate() {
            let idx = i as u32 + 1;
            let b = (elf_hash(name.as_bytes()) as u64 % nbucket) as usize;
            chain[idx as usize] = buckets[b];
            buckets[b] = idx;
        }
        put32f(&mut img, at, nbucket as u32);
        put32f(&mut img, at + 4, nsym as u32);
        for (i, b) in buckets.iter().enumerate() {
            put32f(&mut img, at + 8 + 4 * i, *b);
        }
        for (i, c) in chain.iter().enumerate() {
            put32f(&mut img, at + 8 + 4 * nbucket as usize + 4 * i, *c);
        }
    }
    for (i, (o, info, add)) in relas.iter().enumerate() {
        let at = rela_off as usize + 24 * i;
        put64(&mut img, at, *o);
        put64(&mut img, at + 8, *info);
        put64(&mut img, at + 16, *add as u64);
    }
    let mut dynv: Vec<(u64, u64)> = Vec::new();
    for o in &lib_off {
        dynv.push((1, *o as u64));
    }
    dynv.extend_from_slice(&[
        (4, v(hash_off)),
        (5, v(dynstr_off)),
        (6, v(dynsym_off)),
        (10, dynstr.len() as u64),
        (11, 24),
        (7, v(rela_off)),
        (8, 24 * nrela),
        (9, 24),
        (30, 8),          // DT_FLAGS = DF_BIND_NOW
        (0x6fff_fffb, 1), // DT_FLAGS_1 = DF_1_NOW
    ]);
    if sz(Kind::Init) > 0 {
        dynv.push((25, w(init_r)));
        dynv.push((27, sz(Kind::Init)));
    }
    if sz(Kind::Fini) > 0 {
        dynv.push((26, w(fini_r)));
        dynv.push((28, sz(Kind::Fini)));
    }
    dynv.push((0, 0));
    assert!(dynv.len() as u64 <= ndyn, "dynamic section overflow");
    for (i, (t, val)) in dynv.iter().enumerate() {
        let at = (rw_off + dyn_r) as usize + 16 * i;
        put64(&mut img, at, *t);
        put64(&mut img, at + 8, *val);
    }

    // ---- ELF header and program headers
    let osabi = if freebsd { 9 } else { 0 };
    let mut hdr = Vec::with_capacity(64);
    hdr.extend_from_slice(&[
        0x7f, b'E', b'L', b'F', 2, 1, 1, osabi, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    hdr.extend_from_slice(&2u16.to_le_bytes()); // ET_EXEC
    hdr.extend_from_slice(&(if arch == Arch::X86 { 62u16 } else { 183u16 }).to_le_bytes());
    hdr.extend_from_slice(&1u32.to_le_bytes());
    hdr.extend_from_slice(&start_addr.to_le_bytes());
    hdr.extend_from_slice(&64u64.to_le_bytes()); // e_phoff
    hdr.extend_from_slice(&0u64.to_le_bytes()); // e_shoff
    hdr.extend_from_slice(&0u32.to_le_bytes()); // e_flags
    hdr.extend_from_slice(&64u16.to_le_bytes());
    hdr.extend_from_slice(&56u16.to_le_bytes());
    hdr.extend_from_slice(&(nphdr as u16).to_le_bytes());
    hdr.extend_from_slice(&64u16.to_le_bytes()); // e_shentsize
    hdr.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
    hdr.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx
    img[..64].copy_from_slice(&hdr);

    let ph = |t: u32, flags: u32, off: u64, va: u64, filesz: u64, memsz: u64, al: u64| -> Vec<u8> {
        let mut p = Vec::with_capacity(56);
        p.extend_from_slice(&t.to_le_bytes());
        p.extend_from_slice(&flags.to_le_bytes());
        for x in [off, va, va, filesz, memsz, al] {
            p.extend_from_slice(&x.to_le_bytes());
        }
        p
    };
    let phdrs = [
        ph(6, 4, 64, v(64), 56 * nphdr, 56 * nphdr, 8), // PT_PHDR
        ph(
            3,
            4,
            interp_off,
            v(interp_off),
            interp.len() as u64,
            interp.len() as u64,
            1,
        ), // PT_INTERP
        ph(1, 5, 0, BASE, rx_end, rx_end, PAGE),        // PT_LOAD R+X
        ph(1, 6, rw_off, rw_vaddr, filesz, memsz, PAGE), // PT_LOAD R+W
        ph(2, 6, rw_off + dyn_r, w(dyn_r), 16 * ndyn, 16 * ndyn, 8), // PT_DYNAMIC
        ph(0x6474_e551, 6, 0, 0, 0, 0, 16),             // PT_GNU_STACK (no exec)
    ];
    for (i, p) in phdrs.iter().enumerate() {
        img[64 + 56 * i..64 + 56 * (i + 1)].copy_from_slice(p);
    }
    img[interp_off as usize..interp_off as usize + interp.len()].copy_from_slice(interp);
    Ok(img)
}

fn blobs_weak(f: &File<'_>, name: &str) -> bool {
    f.symbols()
        .any(|s| !s.is_local() && !s.is_undefined() && s.is_weak() && s.name() == Ok(name))
}

/// `adrp xN, page(target)` encoded at address `at`.
fn adrp_word(rd: u32, at: u64, target: u64) -> u32 {
    let d = (((target & !0xfff) as i64 - (at & !0xfff) as i64) >> 12) as u32 & 0x1f_ffff;
    0x9000_0000 | ((d & 3) << 29) | ((d >> 2) << 5) | rd
}

fn elf_hash(name: &[u8]) -> u32 {
    let mut h: u32 = 0;
    for &c in name {
        h = (h << 4).wrapping_add(c as u32);
        let g = h & 0xf000_0000;
        if g != 0 {
            h ^= g >> 24;
        }
        h &= !g;
    }
    h
}
