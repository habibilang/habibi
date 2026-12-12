//! Mach-O 64 arm64 (`aarch64-apple-darwin`) executable writer.
//!
//! **This code has never been executed on macOS.** Nothing in the development
//! environment can run a Mach-O binary, so correctness is checked structurally:
//! the output is parsed back with `object`, the bind and rebase opcode streams
//! are decoded by a test-side decoder, every code-signature page hash is
//! recomputed, and patched instructions are decoded in the unit tests.
//!
//! What it does:
//! * reads arm64 Mach-O objects (what `cranelift-object` writes) and static
//!   archives, pulling only the archive members that are needed;
//! * resolves symbols (Mach-O names keep their leading underscore);
//! * merges the sections into `__TEXT,{__text,__stubs,__const}` and
//!   `__DATA,{__got,__data,__bss}`; sections with absolute pointers go to `__DATA`;
//! * applies `BRANCH26`, `PAGE21`, `PAGEOFF12`, `GOT_LOAD_PAGE21/PAGEOFF12`,
//!   `POINTER_TO_GOT`, `UNSIGNED` (64-bit), `SUBTRACTOR` and `ADDEND`;
//! * calls to imports go through `__stubs` (`adrp/ldr/br` via a `__got` slot);
//!   imports are bound by dyld from the bind opcodes in `LC_DYLD_INFO_ONLY`, and
//!   pointers to local symbols are rebased (the image is PIE, as arm64 requires);
//! * writes `__PAGEZERO`, `__TEXT`, `__DATA`, `__LINKEDIT`, `LC_SYMTAB`,
//!   `LC_DYSYMTAB`, `LC_LOAD_DYLINKER`, `LC_UUID`, `LC_BUILD_VERSION`, `LC_MAIN`,
//!   `LC_LOAD_DYLIB` and an ad-hoc `LC_CODE_SIGNATURE` (SHA-256 page hashes).
//!
//! Not supported (a clear error is returned): thread-local variables, module
//! initializer sections, common symbols, 32-bit absolute relocations.
//! If more than libSystem is linked, imports are bound with flat lookup.
use crate::{Input, LinkError, LinkOpts};
use object::read::archive::ArchiveFile;
use std::collections::{BTreeMap, HashMap};

const BASE: u64 = 0x1_0000_0000;
const PAGE: u64 = 0x4000; // arm64 macOS page size
const MH_MAGIC_64: u32 = 0xfeed_facf;

fn err<T>(m: impl Into<String>) -> Result<T, LinkError> {
    Err(LinkError::Parse(m.into()))
}
fn rerr<T>(m: impl Into<String>) -> Result<T, LinkError> {
    Err(LinkError::Reloc(m.into()))
}
fn align_up(v: u64, a: u64) -> u64 {
    let a = a.max(1);
    v.div_ceil(a) * a
}

// ------------------------------------------------------------------ SHA-256

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for chunk in msg.chunks(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let ch = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7]
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let maj = (v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]);
            let t2 = s0.wrapping_add(maj);
            v = [
                t1.wrapping_add(t2),
                v[0],
                v[1],
                v[2],
                v[3].wrapping_add(t1),
                v[4],
                v[5],
                v[6],
            ];
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    let mut out = [0u8; 32];
    for i in 0..8 {
        out[4 * i..4 * i + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

// ------------------------------------------------------------- object files

struct Sect {
    segname: String,
    sectname: String,
    addr: u64,
    size: u64,
    offset: u32,
    align: u32,
    reloff: u32,
    nreloc: u32,
    flags: u32,
}

struct Sym {
    name: String,
    n_type: u8,
    n_sect: u8,
    n_desc: u16,
    value: u64,
}

struct Obj {
    name: String,
    data: Vec<u8>,
    secs: Vec<Sect>,
    syms: Vec<Sym>,
}

fn u32_at(d: &[u8], o: usize) -> Result<u32, LinkError> {
    d.get(o..o + 4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| LinkError::Parse("truncated Mach-O".into()))
}
fn u64_at(d: &[u8], o: usize) -> Result<u64, LinkError> {
    d.get(o..o + 8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .ok_or_else(|| LinkError::Parse("truncated Mach-O".into()))
}
fn cstr(d: &[u8], o: usize) -> String {
    let s = d.get(o..).unwrap_or(&[]);
    let end = s.iter().position(|&b| b == 0).unwrap_or(s.len());
    String::from_utf8_lossy(&s[..end]).into_owned()
}
fn fixed(d: &[u8], o: usize) -> String {
    cstr(&d[o..o + 16], 0)
}

fn parse_obj(name: String, data: Vec<u8>) -> Result<Obj, LinkError> {
    if u32_at(&data, 0)? != MH_MAGIC_64 {
        return err(format!("{name}: not a 64-bit little-endian Mach-O object"));
    }
    if u32_at(&data, 4)? != 0x0100_000c {
        return err(format!("{name}: not an arm64 object"));
    }
    if u32_at(&data, 12)? != 1 {
        return err(format!("{name}: not a relocatable object (MH_OBJECT)"));
    }
    let ncmds = u32_at(&data, 16)?;
    let mut off = 32usize;
    let (mut secs, mut syms) = (Vec::new(), Vec::new());
    for _ in 0..ncmds {
        let cmd = u32_at(&data, off)?;
        let size = u32_at(&data, off + 4)? as usize;
        match cmd {
            0x19 => {
                let n = u32_at(&data, off + 64)? as usize;
                for i in 0..n {
                    let s = off + 72 + i * 80;
                    if s + 80 > data.len() {
                        return err(format!("{name}: truncated section table"));
                    }
                    secs.push(Sect {
                        sectname: fixed(&data, s),
                        segname: fixed(&data, s + 16),
                        addr: u64_at(&data, s + 32)?,
                        size: u64_at(&data, s + 40)?,
                        offset: u32_at(&data, s + 48)?,
                        align: u32_at(&data, s + 52)?,
                        reloff: u32_at(&data, s + 56)?,
                        nreloc: u32_at(&data, s + 60)?,
                        flags: u32_at(&data, s + 64)?,
                    });
                }
            }
            2 => {
                let (symoff, nsyms, stroff) = (
                    u32_at(&data, off + 8)? as usize,
                    u32_at(&data, off + 12)? as usize,
                    u32_at(&data, off + 16)? as usize,
                );
                for i in 0..nsyms {
                    let e = symoff + i * 16;
                    if e + 16 > data.len() {
                        return err(format!("{name}: truncated symbol table"));
                    }
                    syms.push(Sym {
                        name: cstr(&data, stroff + u32_at(&data, e)? as usize),
                        n_type: data[e + 4],
                        n_sect: data[e + 5],
                        n_desc: u16::from_le_bytes([data[e + 6], data[e + 7]]),
                        value: u64_at(&data, e + 8)?,
                    });
                }
            }
            _ => {}
        }
        off += size;
    }
    Ok(Obj {
        name,
        data,
        secs,
        syms,
    })
}

fn is_defined_ext(s: &Sym) -> bool {
    s.n_type & 0xe0 == 0 && s.n_type & 1 != 0 && s.n_type & 0x0e == 0x0e
}
fn is_undef(s: &Sym) -> bool {
    s.n_type & 0xe0 == 0 && s.n_type & 0x0e == 0 && s.n_type & 1 != 0 && s.value == 0
}

/// Pick every direct object plus the archive members needed to define undefined symbols.
fn select(inputs: &[Input], entry: &str) -> Result<Vec<Obj>, LinkError> {
    let mut chosen = Vec::new();
    let mut pool: Vec<Obj> = Vec::new();
    for i in inputs {
        if i.bytes.starts_with(b"!<arch>\n") {
            let ar = ArchiveFile::parse(&i.bytes[..])
                .map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
            for m in ar.members() {
                let m = m.map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
                let data = m
                    .data(&i.bytes[..])
                    .map_err(|e| LinkError::Parse(format!("{}: {e}", i.name)))?;
                // Skips the symbol index and any non-Mach-O member.
                if data.len() > 4 && u32_at(data, 0)? == MH_MAGIC_64 {
                    pool.push(parse_obj(
                        format!("{}({})", i.name, String::from_utf8_lossy(m.name())),
                        data.to_vec(),
                    )?);
                }
            }
        } else {
            chosen.push(parse_obj(i.name.clone(), i.bytes.clone())?);
        }
    }
    let mut defined: HashMap<String, ()> = HashMap::new();
    let mut want: Vec<String> = vec![format!("_{entry}")];
    let note = |o: &Obj, defined: &mut HashMap<String, ()>, want: &mut Vec<String>| {
        for s in &o.syms {
            if is_defined_ext(s) {
                defined.insert(s.name.clone(), ());
            } else if is_undef(s) {
                want.push(s.name.clone());
            }
        }
    };
    for o in &chosen {
        note(o, &mut defined, &mut want);
    }
    loop {
        let mut grew = false;
        let mut idx = 0;
        while idx < pool.len() {
            let needed = want.iter().any(|w| {
                !defined.contains_key(w)
                    && pool[idx]
                        .syms
                        .iter()
                        .any(|s| is_defined_ext(s) && &s.name == w)
            });
            if needed {
                let o = pool.remove(idx);
                note(&o, &mut defined, &mut want);
                chosen.push(o);
                grew = true;
            } else {
                idx += 1;
            }
        }
        if !grew {
            break;
        }
    }
    Ok(chosen)
}

// ------------------------------------------------------------ relocations

#[derive(Clone, Copy, PartialEq, Debug)]
enum RK {
    Branch26,
    Page21,
    PageOff12,
    GotPage21,
    GotPageOff12,
    PtrToGot,
    Abs64,
    Sub, // Abs value = B - A (+ in-place addend)
}

#[derive(Clone, Debug)]
enum Tgt {
    Def { obj: usize, sect: usize, off: i64 },
    Import(String),
    Abs(u64),
}

#[derive(Clone)]
struct Rel {
    kind: RK,
    obj: usize,
    sect: usize,
    at: u64, // offset within the section
    tgt: Tgt,
    addend: i64,
    sub: Option<Tgt>,
    length: u8,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Class {
    Text,
    Const,
    Data,
    Bss,
    Skip,
}

fn classify(s: &Sect, has_abs: bool) -> Result<Class, LinkError> {
    let ty = s.flags & 0xff;
    let instr = s.flags & 0x8000_0400 != 0;
    if s.sectname == "__eh_frame"
        || s.sectname == "__compact_unwind"
        || s.sectname == "__unwind_info"
        || s.segname == "__DWARF"
        || s.sectname.starts_with("__debug")
    {
        return Ok(Class::Skip);
    }
    match ty {
        0x1 | 0xc => return Ok(Class::Bss),
        0x6 | 0x7 | 0x9 | 0xa | 0x11 | 0x12 | 0x13 if s.size > 0 => {
            return Err(LinkError::Unsupported(format!(
                "section {},{} (type {ty:#x}): thread-locals, initializers and pointer sections are not supported",
                s.segname, s.sectname
            )))
        }
        _ => {}
    }
    if instr {
        if has_abs {
            return Err(LinkError::Unsupported(format!(
                "absolute pointers inside code section {}",
                s.sectname
            )));
        }
        return Ok(Class::Text);
    }
    if has_abs || s.segname.starts_with("__DATA") {
        return Ok(Class::Data);
    }
    Ok(Class::Const)
}

struct Linker<'a> {
    objs: &'a [Obj],
    globals: HashMap<String, (usize, usize, i64)>,
    class: Vec<Vec<Class>>,
    place: Vec<Vec<u64>>, // offset inside the class buffer
    rels: Vec<Rel>,
}

impl Linker<'_> {
    fn resolve(&self, o: usize, si: usize) -> Result<Tgt, LinkError> {
        let s = self.objs[o].syms.get(si).ok_or_else(|| {
            LinkError::Reloc(format!("{}: bad symbol index {si}", self.objs[o].name))
        })?;
        if s.n_type & 0xe0 != 0 {
            return rerr(format!(
                "{}: debug symbol used by a relocation",
                self.objs[o].name
            ));
        }
        match s.n_type & 0x0e {
            0x0e => {
                let sec = s.n_sect as usize - 1;
                Ok(Tgt::Def {
                    obj: o,
                    sect: sec,
                    off: s.value as i64 - self.objs[o].secs[sec].addr as i64,
                })
            }
            0x02 => Ok(Tgt::Abs(s.value)),
            0 => {
                if s.value != 0 {
                    return Err(LinkError::Unsupported(format!(
                        "common symbol '{}'",
                        s.name
                    )));
                }
                Ok(match self.globals.get(&s.name) {
                    Some(&(obj, sect, off)) => Tgt::Def { obj, sect, off },
                    None => Tgt::Import(s.name.clone()),
                })
            }
            _ => rerr(format!(
                "unsupported symbol type {:#x} for '{}'",
                s.n_type, s.name
            )),
        }
    }

    /// Decode every relocation into a normalized list.
    fn normalize(&mut self) -> Result<(), LinkError> {
        let mut rels = Vec::new();
        for (o, ob) in self.objs.iter().enumerate() {
            for (si, s) in ob.secs.iter().enumerate() {
                if self.class[o][si] == Class::Skip {
                    continue;
                }
                let mut pending: i64 = 0;
                let raw: Vec<(u32, u32)> = (0..s.nreloc as usize)
                    .map(|i| {
                        let e = s.reloff as usize + i * 8;
                        Ok((u32_at(&ob.data, e)?, u32_at(&ob.data, e + 4)?))
                    })
                    .collect::<Result<_, LinkError>>()?;
                let info = |w: u32| {
                    (
                        (w & 0xff_ffff) as usize,
                        (w >> 24) & 1 != 0,
                        ((w >> 25) & 3) as u8,
                        (w >> 27) & 1 != 0,
                        (w >> 28) & 0xf,
                    )
                };
                let mut i = 0;
                while i < raw.len() {
                    let (addr, w) = raw[i];
                    if addr & 0x8000_0000 != 0 {
                        return rerr(format!(
                            "{}: scattered relocations are not used on arm64",
                            ob.name
                        ));
                    }
                    let (symnum, _pcrel, length, ext, ty) = info(w);
                    let at = addr as u64;
                    let inplace = |len: u8| -> Result<i64, LinkError> {
                        let p = s.offset as usize + at as usize;
                        Ok(if len == 3 {
                            u64_at(&ob.data, p)? as i64
                        } else {
                            u32_at(&ob.data, p)? as i32 as i64
                        })
                    };
                    let target = |this: &Linker,
                                  symnum: usize,
                                  ext: bool|
                     -> Result<Tgt, LinkError> {
                        if ext {
                            this.resolve(o, symnum)
                        } else {
                            let sec = symnum.checked_sub(1).filter(|&x| x < ob.secs.len());
                            match sec {
                                Some(sec) => Ok(Tgt::Def {
                                    obj: o,
                                    sect: sec,
                                    off: 0,
                                }),
                                None => rerr(format!("{}: bad section ordinal {symnum}", ob.name)),
                            }
                        }
                    };
                    let mk = |kind, tgt, addend, sub, length| Rel {
                        kind,
                        obj: o,
                        sect: si,
                        at,
                        tgt,
                        addend,
                        sub,
                        length,
                    };
                    match ty {
                        10 => {
                            pending = ((symnum as i64) << 40) >> 40;
                        }
                        1 => {
                            let Some(&(a2, w2)) = raw.get(i + 1) else {
                                return rerr("SUBTRACTOR without a partner");
                            };
                            let (n2, _, l2, e2, t2) = info(w2);
                            if a2 != addr || t2 != 0 || !ext {
                                return rerr(format!("{}: malformed SUBTRACTOR pair", ob.name));
                            }
                            let a = target(self, symnum, true)?;
                            let b = target(self, n2, e2)?;
                            let mut add = inplace(l2)?;
                            if !e2 {
                                // In-place value is an address in the object's own space.
                                if let Tgt::Def { obj, sect, .. } = b {
                                    let sec_addr = self.objs[obj].secs[sect].addr as i64;
                                    rels.push(mk(
                                        RK::Sub,
                                        Tgt::Def {
                                            obj,
                                            sect,
                                            off: add - sec_addr,
                                        },
                                        0,
                                        Some(a),
                                        l2,
                                    ));
                                    i += 2;
                                    continue;
                                }
                            }
                            if l2 != 2 && l2 != 3 {
                                return rerr("bad SUBTRACTOR length");
                            }
                            if !e2 {
                                add = 0;
                            }
                            rels.push(mk(RK::Sub, b, add, Some(a), l2));
                            i += 1;
                        }
                        0 => {
                            if length != 3 {
                                return Err(LinkError::Unsupported(format!(
                                    "{}: 32-bit absolute relocation (not valid in a PIE executable)",
                                    ob.name
                                )));
                            }
                            let v = inplace(3)?;
                            if ext {
                                rels.push(mk(RK::Abs64, target(self, symnum, true)?, v, None, 3));
                            } else {
                                let sec = symnum.checked_sub(1).filter(|&x| x < ob.secs.len());
                                let Some(sec) = sec else {
                                    return rerr("bad section ordinal");
                                };
                                let off = v - ob.secs[sec].addr as i64;
                                rels.push(mk(
                                    RK::Abs64,
                                    Tgt::Def {
                                        obj: o,
                                        sect: sec,
                                        off,
                                    },
                                    0,
                                    None,
                                    3,
                                ));
                            }
                        }
                        2 | 3 | 4 | 5 | 6 | 7 => {
                            if !ext {
                                return Err(LinkError::Unsupported(format!(
                                    "{}: section-relative relocation type {ty}",
                                    ob.name
                                )));
                            }
                            let kind = match ty {
                                2 => RK::Branch26,
                                3 => RK::Page21,
                                4 => RK::PageOff12,
                                5 => RK::GotPage21,
                                6 => RK::GotPageOff12,
                                _ => RK::PtrToGot,
                            };
                            let addend = std::mem::take(&mut pending);
                            rels.push(mk(kind, target(self, symnum, true)?, addend, None, length));
                        }
                        8 | 9 => {
                            return Err(LinkError::Unsupported(
                                "thread-local variable access".into(),
                            ))
                        }
                        other => {
                            return rerr(format!(
                                "{}: unknown arm64 relocation type {other}",
                                ob.name
                            ))
                        }
                    }
                    i += 1;
                }
            }
        }
        self.rels = rels;
        Ok(())
    }
}

// ------------------------------------------------------------- the linker

#[derive(Default)]
struct Out {
    text: Vec<u8>,
    konst: Vec<u8>,
    data: Vec<u8>,
    #[allow(dead_code)]
    bss: u64,
    text_align: u64,
    const_align: u64,
    data_align: u64,
    bss_align: u64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum GotKey {
    Import(String),
    Def(usize, usize, i64),
}

fn uleb(v: u64, out: &mut Vec<u8>) {
    let mut v = v;
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}
fn sleb(mut v: i64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        let done = (v == 0 && b & 0x40 == 0) || (v == -1 && b & 0x40 != 0);
        out.push(if done { b } else { b | 0x80 });
        if done {
            return;
        }
    }
}

fn name16(s: &str) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[..s.len()].copy_from_slice(s.as_bytes());
    b
}

struct SectOut {
    sect: &'static str,
    seg: &'static str,
    addr: u64,
    size: u64,
    off: u32,
    align: u32,
    flags: u32,
    r1: u32,
    r2: u32,
}

fn put_u32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn put_u64(v: &mut Vec<u8>, x: u64) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn pad_to(v: &mut Vec<u8>, n: usize) {
    if v.len() < n {
        v.resize(n, 0);
    }
}

pub fn link(inputs: &[Input], opts: &LinkOpts) -> Result<Vec<u8>, LinkError> {
    if opts.entry.starts_with('_') {
        return Err(LinkError::Unsupported(
            "entry symbol names must be given without the leading underscore".into(),
        ));
    }
    let objs = select(inputs, &opts.entry)?;

    // Global symbol table.
    let mut globals: HashMap<String, (usize, usize, i64)> = HashMap::new();
    for (o, ob) in objs.iter().enumerate() {
        for s in ob.syms.iter().filter(|s| is_defined_ext(s)) {
            let sec = s.n_sect as usize - 1;
            if sec >= ob.secs.len() {
                return err(format!(
                    "{}: symbol '{}' in a missing section",
                    ob.name, s.name
                ));
            }
            let entry = (o, sec, s.value as i64 - ob.secs[sec].addr as i64);
            if globals.contains_key(&s.name) && s.n_desc & 0x80 == 0 {
                if objs[globals[&s.name].0]
                    .syms
                    .iter()
                    .any(|t| t.name == s.name && t.n_desc & 0x80 == 0 && is_defined_ext(t))
                {
                    return Err(LinkError::Duplicate(s.name.clone()));
                }
            }
            globals.entry(s.name.clone()).or_insert(entry);
        }
    }
    let main_name = format!("_{}", opts.entry);
    if !globals.contains_key(&main_name) {
        return Err(LinkError::Undefined(vec![main_name]));
    }

    // Class of each section (needs a peek at the relocations for absolute pointers).
    let mut class: Vec<Vec<Class>> = Vec::new();
    for ob in &objs {
        let mut v = Vec::new();
        for s in &ob.secs {
            let mut has_abs = false;
            for i in 0..s.nreloc as usize {
                let e = s.reloff as usize + i * 8;
                let w = u32_at(&ob.data, e + 4)?;
                if (w >> 28) & 0xf == 0 && (w >> 25) & 3 == 3 {
                    has_abs = true;
                }
            }
            v.push(classify(s, has_abs)?);
        }
        class.push(v);
    }

    // Place sections inside their output sections.
    let mut out = Out {
        text_align: 4,
        const_align: 1,
        data_align: 8,
        bss_align: 1,
        ..Default::default()
    };
    let mut place: Vec<Vec<u64>> = Vec::new();
    let mut sizes = [0u64; 4];
    for (o, ob) in objs.iter().enumerate() {
        let mut v = Vec::new();
        for (si, s) in ob.secs.iter().enumerate() {
            let c = class[o][si];
            let a = 1u64 << s.align.min(15);
            let (idx, al) = match c {
                Class::Text => (0, &mut out.text_align),
                Class::Const => (1, &mut out.const_align),
                Class::Data => (2, &mut out.data_align),
                Class::Bss => (3, &mut out.bss_align),
                Class::Skip => {
                    v.push(0);
                    continue;
                }
            };
            *al = (*al).max(a);
            let at = align_up(sizes[idx], a);
            v.push(at);
            sizes[idx] = at + s.size;
        }
        place.push(v);
    }

    let mut lk = Linker {
        objs: &objs,
        globals,
        class,
        place,
        rels: Vec::new(),
    };
    lk.normalize()?;

    // Which imports need stubs and which targets need GOT slots.
    let mut imports: Vec<String> = Vec::new();
    let mut import_ix: HashMap<String, usize> = HashMap::new();
    let mut add_import = |n: &str, imports: &mut Vec<String>| -> usize {
        *import_ix.entry(n.to_string()).or_insert_with(|| {
            imports.push(n.to_string());
            imports.len() - 1
        })
    };
    let mut stubs: Vec<usize> = Vec::new(); // import indexes
    let mut stub_of: HashMap<usize, usize> = HashMap::new();
    let mut got_keys: Vec<GotKey> = Vec::new();
    let mut got_ix: HashMap<GotKey, usize> = HashMap::new();
    let mut want_got = |k: GotKey, got_keys: &mut Vec<GotKey>| -> usize {
        *got_ix.entry(k.clone()).or_insert_with(|| {
            got_keys.push(k);
            got_keys.len() - 1
        })
    };
    for r in &lk.rels {
        for t in std::iter::once(&r.tgt).chain(r.sub.iter()) {
            if let Tgt::Import(n) = t {
                add_import(n, &mut imports);
            }
        }
        match (&r.kind, &r.tgt) {
            (RK::Branch26, Tgt::Import(n)) => {
                let ix = add_import(n, &mut imports);
                if !stub_of.contains_key(&ix) {
                    stub_of.insert(ix, stubs.len());
                    stubs.push(ix);
                }
                want_got(GotKey::Import(n.clone()), &mut got_keys);
            }
            (RK::GotPage21 | RK::GotPageOff12 | RK::PtrToGot, Tgt::Import(n)) => {
                want_got(GotKey::Import(n.clone()), &mut got_keys);
            }
            (RK::GotPage21 | RK::GotPageOff12 | RK::PtrToGot, Tgt::Def { obj, sect, off }) => {
                want_got(GotKey::Def(*obj, *sect, *off), &mut got_keys);
            }
            (RK::GotPage21 | RK::GotPageOff12 | RK::PtrToGot, Tgt::Abs(_)) => {
                return rerr("GOT slot for an absolute symbol")
            }
            (RK::Page21 | RK::PageOff12, Tgt::Import(n)) => {
                return rerr(format!(
                    "'{n}' is imported but accessed without the GOT (PAGE21/PAGEOFF12)"
                ));
            }
            _ => {}
        }
    }
    if let Some(r) = lk
        .rels
        .iter()
        .find(|r| matches!(r.kind, RK::Sub) && matches!(r.tgt, Tgt::Import(_)))
    {
        let _ = r;
        return rerr("SUBTRACTOR against an imported symbol");
    }

    // Libraries.
    let mut libs: Vec<String> = vec!["/usr/lib/libSystem.B.dylib".into()];
    for l in &opts.needed_libs {
        let f = habibi_ir::lir::library_file(l, "macos");
        if !libs.contains(&f) {
            libs.push(f);
        }
    }
    let flat = libs.len() > 1;

    // Section list and load-command size.
    let has_const = sizes[1] > 0;
    let has_data = sizes[2] > 0;
    let has_bss = sizes[3] > 0;
    let has_got = !got_keys.is_empty();
    let has_stubs = !stubs.is_empty();
    let n_text_sects = 1 + has_stubs as usize + has_const as usize;
    let n_data_sects = has_got as usize + has_data as usize + has_bss as usize;
    let ident = opts
        .output
        .file_name()
        .map_or("a.out".to_string(), |s| s.to_string_lossy().into_owned());
    let dylinker = b"/usr/lib/dyld\0";
    let lc_sizes = {
        let seg = |n: usize| 72 + 80 * n;
        let dylib = |p: &str| align_up(24 + p.len() as u64 + 1, 8) as usize;
        seg(0) + seg(n_text_sects) + if n_data_sects > 0 { seg(n_data_sects) } else { seg(0) } + seg(0) // pagezero, text, data, linkedit
            + 48 + 24 + 80 + align_up(12 + dylinker.len() as u64, 8) as usize + 24 + 24 + 24
            + libs.iter().map(|l| dylib(l)).sum::<usize>()
            + 16
    };
    let header_end = 32 + lc_sizes as u64;

    // ---- addresses
    let text_addr = BASE + align_up(header_end, 16);
    let stubs_addr = align_up(text_addr + sizes[0], 4);
    let stubs_size = stubs.len() as u64 * 12;
    let const_addr = align_up(stubs_addr + stubs_size, out.const_align);
    let text_end = const_addr + sizes[1];
    let text_filesize = align_up(text_end - BASE, PAGE);
    let data_vm = BASE + text_filesize;
    let got_addr = data_vm;
    let got_size = got_keys.len() as u64 * 8;
    let data_addr = align_up(got_addr + got_size, out.data_align);
    let bss_addr = align_up(data_addr + sizes[2], out.bss_align);
    let data_filled_end = data_addr + sizes[2];
    let data_end = if has_bss {
        bss_addr + sizes[3]
    } else {
        data_filled_end.max(got_addr + got_size)
    };
    let data_filesize = if n_data_sects > 0 {
        align_up(data_filled_end.max(got_addr + got_size) - data_vm, PAGE)
    } else {
        0
    };
    let data_vmsize = if n_data_sects > 0 {
        align_up(data_end - data_vm, PAGE).max(data_filesize)
    } else {
        0
    };
    let linkedit_vm = data_vm + data_vmsize;
    let linkedit_off = text_filesize + data_filesize;

    let base_of = |c: Class| match c {
        Class::Text => text_addr,
        Class::Const => const_addr,
        Class::Data => data_addr,
        Class::Bss => bss_addr,
        Class::Skip => 0,
    };
    let sec_addr = |lk: &Linker, o: usize, s: usize| -> Result<u64, LinkError> {
        let c = lk.class[o][s];
        if c == Class::Skip {
            return rerr(format!(
                "{}: a relocation refers to dropped section {}",
                lk.objs[o].name, lk.objs[o].secs[s].sectname
            ));
        }
        Ok(base_of(c) + lk.place[o][s])
    };
    let tgt_addr = |lk: &Linker, t: &Tgt| -> Result<u64, LinkError> {
        match t {
            Tgt::Def { obj, sect, off } => Ok((sec_addr(lk, *obj, *sect)? as i64 + off) as u64),
            Tgt::Abs(v) => Ok(*v),
            Tgt::Import(n) => rerr(format!("'{n}' is imported, no static address")),
        }
    };

    // ---- section contents
    out.text = vec![0; sizes[0] as usize];
    out.konst = vec![0; sizes[1] as usize];
    out.data = vec![0; sizes[2] as usize];
    for (o, ob) in objs.iter().enumerate() {
        for (si, s) in ob.secs.iter().enumerate() {
            let (buf, at) = match lk.class[o][si] {
                Class::Text => (&mut out.text, lk.place[o][si]),
                Class::Const => (&mut out.konst, lk.place[o][si]),
                Class::Data => (&mut out.data, lk.place[o][si]),
                _ => continue,
            };
            let src = ob
                .data
                .get(s.offset as usize..(s.offset as u64 + s.size) as usize)
                .ok_or_else(|| {
                    LinkError::Parse(format!("{}: section data out of range", ob.name))
                })?;
            buf[at as usize..at as usize + src.len()].copy_from_slice(src);
        }
    }
    let mut got = vec![0u8; got_size as usize];
    let mut stub_bytes = vec![0u8; stubs_size as usize];
    let got_slot = |k: &GotKey| got_addr + got_ix[k] as u64 * 8;

    let mut rebases: Vec<u64> = Vec::new();
    // (address, import name, addend)
    let mut binds: Vec<(u64, String, i64)> = Vec::new();

    // GOT contents.
    for (i, k) in got_keys.iter().enumerate() {
        match k {
            GotKey::Import(n) => binds.push((got_addr + i as u64 * 8, n.clone(), 0)),
            GotKey::Def(o, s, off) => {
                let a = (sec_addr(&lk, *o, *s)? as i64 + off) as u64;
                got[i * 8..i * 8 + 8].copy_from_slice(&a.to_le_bytes());
                rebases.push(got_addr + i as u64 * 8);
            }
        }
    }
    // Stubs: adrp x16, slot@PAGE ; ldr x16, [x16, slot@PAGEOFF] ; br x16
    for (i, &ix) in stubs.iter().enumerate() {
        let pc = stubs_addr + i as u64 * 12;
        let slot = got_slot(&GotKey::Import(imports[ix].clone()));
        let words = [
            adrp(16, pc, slot)?,
            0xf940_0210 | ((((slot & 0xfff) >> 3) as u32) << 10),
            0xd61f_0200,
        ];
        for (j, w) in words.iter().enumerate() {
            stub_bytes[i * 12 + j * 4..i * 12 + j * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
    }

    // Apply relocations.
    for r in &lk.rels {
        let c = lk.class[r.obj][r.sect];
        let loc = sec_addr(&lk, r.obj, r.sect)? + r.at;
        let buf_at = (lk.place[r.obj][r.sect] + r.at) as usize;
        let name = &objs[r.obj].name;
        let buf: &mut Vec<u8> = match c {
            Class::Text => &mut out.text,
            Class::Const => &mut out.konst,
            Class::Data => &mut out.data,
            _ => {
                return rerr(format!(
                    "{name}: relocation inside a zero-fill or dropped section"
                ))
            }
        };
        let rd32 = |b: &Vec<u8>| u32::from_le_bytes(b[buf_at..buf_at + 4].try_into().unwrap());
        match r.kind {
            RK::Branch26 => {
                let target = match &r.tgt {
                    Tgt::Import(n) => stubs_addr + stub_of[&import_ix[n]] as u64 * 12,
                    t => tgt_addr(&lk, t)?,
                };
                let target = (target as i64 + r.addend) as u64;
                let delta = target as i64 - loc as i64;
                if delta % 4 != 0 || !(-(1 << 27)..(1 << 27)).contains(&delta) {
                    return rerr(format!("{name}: branch out of range ({delta})"));
                }
                let insn = rd32(buf);
                if insn & 0x7c00_0000 != 0x1400_0000 {
                    return rerr(format!(
                        "{name}: BRANCH26 on a non-branch instruction {insn:#x}"
                    ));
                }
                let w = (insn & 0xfc00_0000) | ((delta >> 2) as u32 & 0x03ff_ffff);
                buf[buf_at..buf_at + 4].copy_from_slice(&w.to_le_bytes());
            }
            RK::Page21 | RK::GotPage21 => {
                let target = if r.kind == RK::GotPage21 {
                    got_slot(&gotkey(&r.tgt))
                } else {
                    (tgt_addr(&lk, &r.tgt)? as i64 + r.addend) as u64
                };
                let insn = rd32(buf);
                if insn & 0x9f00_0000 != 0x9000_0000 {
                    return rerr(format!(
                        "{name}: PAGE21 on a non-ADRP instruction {insn:#x}"
                    ));
                }
                let w = adrp((insn & 0x1f) as u32, loc, target)?;
                buf[buf_at..buf_at + 4].copy_from_slice(&w.to_le_bytes());
            }
            RK::PageOff12 | RK::GotPageOff12 => {
                let target = if r.kind == RK::GotPageOff12 {
                    got_slot(&gotkey(&r.tgt))
                } else {
                    (tgt_addr(&lk, &r.tgt)? as i64 + r.addend) as u64
                };
                let insn = rd32(buf);
                let lo = (target & 0xfff) as u32;
                let imm = if insn & 0x7f80_0000 == 0x1100_0000 {
                    if r.kind == RK::GotPageOff12 {
                        return rerr(format!("{name}: GOT_LOAD_PAGEOFF12 on an ADD"));
                    }
                    lo // ADD immediate, unscaled
                } else if insn & 0x3b00_0000 == 0x3900_0000 {
                    // Load/store unsigned offset: the immediate is scaled by the access size.
                    let mut shift = insn >> 30;
                    if insn & 0x0480_0000 == 0x0480_0000 {
                        shift = 4; // 128-bit vector access
                    }
                    if lo & ((1 << shift) - 1) != 0 {
                        return rerr(format!(
                            "{name}: misaligned target for a {}-byte access",
                            1 << shift
                        ));
                    }
                    lo >> shift
                } else {
                    return rerr(format!(
                        "{name}: PAGEOFF12 on an unexpected instruction {insn:#x}"
                    ));
                };
                let w = (insn & !(0xfff << 10)) | (imm << 10);
                buf[buf_at..buf_at + 4].copy_from_slice(&w.to_le_bytes());
            }
            RK::PtrToGot => {
                let slot = got_slot(&gotkey(&r.tgt)) as i64;
                let v = (slot + r.addend - loc as i64) as i32;
                buf[buf_at..buf_at + 4].copy_from_slice(&v.to_le_bytes());
            }
            RK::Abs64 => match &r.tgt {
                Tgt::Import(n) => {
                    binds.push((loc, n.clone(), r.addend));
                    buf[buf_at..buf_at + 8].fill(0);
                }
                t => {
                    let v = (tgt_addr(&lk, t)? as i64 + r.addend) as u64;
                    buf[buf_at..buf_at + 8].copy_from_slice(&v.to_le_bytes());
                    if !matches!(t, Tgt::Abs(_)) {
                        rebases.push(loc);
                    }
                }
            },
            RK::Sub => {
                let a = tgt_addr(&lk, r.sub.as_ref().unwrap())? as i64;
                let b = tgt_addr(&lk, &r.tgt)? as i64;
                let v = b + r.addend - a;
                if r.length == 3 {
                    buf[buf_at..buf_at + 8].copy_from_slice(&v.to_le_bytes());
                } else {
                    let v32 = i32::try_from(v).map_err(|_| {
                        LinkError::Reloc(format!("{name}: SUBTRACTOR difference out of range"))
                    })?;
                    buf[buf_at..buf_at + 4].copy_from_slice(&v32.to_le_bytes());
                }
            }
        }
    }

    // ---- symbols, indirect table
    let mut extdefs: BTreeMap<String, u64> = BTreeMap::new();
    for (n, &(o, s, off)) in &lk.globals {
        if lk.class[o][s] != Class::Skip {
            extdefs.insert(n.clone(), (sec_addr(&lk, o, s)? as i64 + off) as u64);
        }
    }
    let main_addr = extdefs[&main_name];
    // Output section ordinals (1-based), in file order.
    let ord_text = 1u8;
    let ord_of_addr = |a: u64| -> u8 {
        // Which output section contains this address?
        let mut ord = ord_text;
        let mut n = 1u8;
        let mut spans: Vec<(u64, u64)> = vec![(text_addr, sizes[0])];
        if has_stubs {
            spans.push((stubs_addr, stubs_size));
        }
        if has_const {
            spans.push((const_addr, sizes[1]));
        }
        if has_got {
            spans.push((got_addr, got_size));
        }
        if has_data {
            spans.push((data_addr, sizes[2]));
        }
        if has_bss {
            spans.push((bss_addr, sizes[3]));
        }
        for (s, z) in spans {
            if a >= s && a < s + z.max(1) {
                ord = n;
            }
            n += 1;
        }
        ord
    };

    let mut strtab = b" \0".to_vec();
    let mut symtab: Vec<u8> = Vec::new();
    let mut nsyms = 0u32;
    let add_sym = |nsyms: &mut u32,
                   name: &str,
                   ty: u8,
                   sect: u8,
                   desc: u16,
                   value: u64,
                   symtab: &mut Vec<u8>,
                   strtab: &mut Vec<u8>| {
        put_u32(symtab, strtab.len() as u32);
        strtab.extend_from_slice(name.as_bytes());
        strtab.push(0);
        symtab.push(ty);
        symtab.push(sect);
        symtab.extend_from_slice(&desc.to_le_bytes());
        put_u64(symtab, value);
        *nsyms += 1;
    };
    add_sym(
        &mut nsyms,
        "__mh_execute_header",
        0x0f,
        1,
        0x10,
        BASE,
        &mut symtab,
        &mut strtab,
    );
    let mut n_extdef = 1u32;
    for (n, &a) in &extdefs {
        add_sym(
            &mut nsyms,
            n,
            0x0f,
            ord_of_addr(a),
            0,
            a,
            &mut symtab,
            &mut strtab,
        );
        n_extdef += 1;
    }
    let first_undef = nsyms;
    for n in &imports {
        let desc: u16 = if flat { 0xfe00 } else { 1 << 8 };
        add_sym(&mut nsyms, n, 0x01, 0, desc, 0, &mut symtab, &mut strtab);
    }
    while strtab.len() % 8 != 0 {
        strtab.push(0);
    }
    // Indirect symbol table: stubs first, then GOT slots.
    let mut indirect: Vec<u32> = Vec::new();
    let sym_index = |n: &String| first_undef + import_ix[n] as u32;
    let stubs_r1 = indirect.len() as u32;
    for &ix in &stubs {
        indirect.push(first_undef + ix as u32);
    }
    let got_r1 = indirect.len() as u32;
    for k in &got_keys {
        indirect.push(match k {
            GotKey::Import(n) => sym_index(n),
            GotKey::Def(..) => 0x8000_0000,
        });
    }

    // ---- rebase and bind streams
    let seg_of = |a: u64| -> Result<(u8, u64), LinkError> {
        if a >= data_vm && a < data_vm + data_vmsize.max(1) {
            Ok((2, a - data_vm))
        } else {
            rerr(format!(
                "pointer at {a:#x} lies outside the writable segment"
            ))
        }
    };
    rebases.sort_unstable();
    rebases.dedup();
    let mut rebase = Vec::new();
    rebase.push(0x10 | 1); // REBASE_OPCODE_SET_TYPE_IMM, pointer
    for &a in &rebases {
        let (seg, off) = seg_of(a)?;
        rebase.push(0x20 | seg);
        uleb(off, &mut rebase);
        rebase.push(0x50 | 1); // DO_REBASE_IMM_TIMES 1
    }
    rebase.push(0);
    while rebase.len() % 8 != 0 {
        rebase.push(0);
    }
    binds.sort_by_key(|b| b.0);
    let mut bind = Vec::new();
    for (a, n, add) in &binds {
        let (seg, off) = seg_of(*a)?;
        if flat {
            bind.push(0x30 | 0x0e); // BIND_OPCODE_SET_DYLIB_SPECIAL_IMM, -2 (flat lookup)
        } else {
            bind.push(0x10 | 1); // dylib ordinal 1
        }
        bind.push(0x40); // SET_SYMBOL_TRAILING_FLAGS_IMM
        bind.extend_from_slice(n.as_bytes());
        bind.push(0);
        bind.push(0x50 | 1); // SET_TYPE_IMM pointer
        if *add != 0 {
            bind.push(0x60);
            sleb(*add, &mut bind);
        }
        bind.push(0x70 | seg);
        uleb(off, &mut bind);
        bind.push(0x90); // DO_BIND
    }
    bind.push(0);
    while bind.len() % 8 != 0 {
        bind.push(0);
    }
    // Export trie: `__mh_execute_header` and the entry symbol.
    let export = {
        let mut ent = Vec::new();
        uleb(main_addr - BASE, &mut ent);
        let node_c = {
            let mut v = vec![(1 + ent.len()) as u8, 0];
            v.extend_from_slice(&ent);
            v.push(0);
            v
        };
        let node_b = vec![2u8, 0, 0, 0];
        let label_b = b"_mh_execute_header\0";
        let label_c = [opts.entry.as_bytes(), b"\0"].concat();
        let len_a = 2 + label_b.len() + 1 + label_c.len() + 1;
        let off_a = 5u64;
        let off_b = off_a + len_a as u64;
        let off_c = off_b + node_b.len() as u64;
        let mut v = vec![0u8, 1, b'_', 0, off_a as u8];
        v.extend_from_slice(&[0, 2]);
        v.extend_from_slice(label_b);
        v.push(off_b as u8);
        v.extend_from_slice(&label_c);
        v.push(off_c as u8);
        v.extend_from_slice(&node_b);
        v.extend_from_slice(&node_c);
        while v.len() % 8 != 0 {
            v.push(0);
        }
        v
    };

    // ---- __LINKEDIT layout
    let mut le_off = linkedit_off;
    let mut next = |len: usize, align: u64| -> u64 {
        le_off = align_up(le_off, align);
        let o = le_off;
        le_off += len as u64;
        o
    };
    let rebase_off = next(rebase.len(), 8);
    let bind_off = next(bind.len(), 8);
    let export_off = next(export.len(), 8);
    let sym_off = next(symtab.len(), 8);
    let ind_off = next(indirect.len() * 4, 4);
    let str_off = next(strtab.len(), 8);
    let sig_off = align_up(le_off, 16);
    let n_pages = (sig_off as usize).div_ceil(4096);
    let sig_ident = [ident.as_bytes(), b"\0"].concat();
    let cd_len = 88 + sig_ident.len() + 32 * n_pages;
    let sig_len = 20 + cd_len;
    let file_len = sig_off + sig_len as u64;
    let linkedit_size = file_len - linkedit_off;
    let linkedit_vmsize = align_up(linkedit_size, PAGE);

    // ---- load commands
    let mut lc: Vec<u8> = Vec::new();
    let mut ncmds = 0u32;
    let mut seg_cmd = |lc: &mut Vec<u8>,
                       name: &str,
                       vmaddr: u64,
                       vmsize: u64,
                       fileoff: u64,
                       filesize: u64,
                       prot: u32,
                       sects: &[SectOut]| {
        put_u32(lc, 0x19);
        put_u32(lc, (72 + 80 * sects.len()) as u32);
        lc.extend_from_slice(&name16(name));
        put_u64(lc, vmaddr);
        put_u64(lc, vmsize);
        put_u64(lc, fileoff);
        put_u64(lc, filesize);
        put_u32(lc, prot); // maxprot
        put_u32(lc, prot); // initprot
        put_u32(lc, sects.len() as u32);
        put_u32(lc, 0);
        for s in sects {
            lc.extend_from_slice(&name16(s.sect));
            lc.extend_from_slice(&name16(s.seg));
            put_u64(lc, s.addr);
            put_u64(lc, s.size);
            put_u32(lc, s.off);
            put_u32(lc, s.align);
            put_u32(lc, 0);
            put_u32(lc, 0);
            put_u32(lc, s.flags);
            put_u32(lc, s.r1);
            put_u32(lc, s.r2);
            put_u32(lc, 0);
        }
        ncmds += 1;
    };
    let log2 = |a: u64| a.max(1).trailing_zeros();
    let file_off = |a: u64| (a - BASE) as u32;
    seg_cmd(&mut lc, "__PAGEZERO", 0, BASE, 0, 0, 0, &[]);
    let mut ts = vec![SectOut {
        sect: "__text",
        seg: "__TEXT",
        addr: text_addr,
        size: sizes[0],
        off: file_off(text_addr),
        align: log2(out.text_align),
        flags: 0x8000_0400,
        r1: 0,
        r2: 0,
    }];
    if has_stubs {
        ts.push(SectOut {
            sect: "__stubs",
            seg: "__TEXT",
            addr: stubs_addr,
            size: stubs_size,
            off: file_off(stubs_addr),
            align: 2,
            flags: 0x8000_0408,
            r1: stubs_r1,
            r2: 12,
        });
    }
    if has_const {
        ts.push(SectOut {
            sect: "__const",
            seg: "__TEXT",
            addr: const_addr,
            size: sizes[1],
            off: file_off(const_addr),
            align: log2(out.const_align),
            flags: 0,
            r1: 0,
            r2: 0,
        });
    }
    seg_cmd(
        &mut lc,
        "__TEXT",
        BASE,
        text_filesize,
        0,
        text_filesize,
        5,
        &ts,
    );
    let mut ds = Vec::new();
    if has_got {
        ds.push(SectOut {
            sect: "__got",
            seg: "__DATA",
            addr: got_addr,
            size: got_size,
            off: (got_addr - BASE) as u32,
            align: 3,
            flags: 6,
            r1: got_r1,
            r2: 0,
        });
    }
    if has_data {
        ds.push(SectOut {
            sect: "__data",
            seg: "__DATA",
            addr: data_addr,
            size: sizes[2],
            off: (data_addr - BASE) as u32,
            align: log2(out.data_align),
            flags: 0,
            r1: 0,
            r2: 0,
        });
    }
    if has_bss {
        ds.push(SectOut {
            sect: "__bss",
            seg: "__DATA",
            addr: bss_addr,
            size: sizes[3],
            off: 0,
            align: log2(out.bss_align),
            flags: 1,
            r1: 0,
            r2: 0,
        });
    }
    seg_cmd(
        &mut lc,
        "__DATA",
        data_vm,
        data_vmsize,
        text_filesize,
        data_filesize,
        3,
        &ds,
    );
    seg_cmd(
        &mut lc,
        "__LINKEDIT",
        linkedit_vm,
        linkedit_vmsize,
        linkedit_off,
        linkedit_size,
        1,
        &[],
    );
    // LC_DYLD_INFO_ONLY
    put_u32(&mut lc, 0x8000_0022);
    put_u32(&mut lc, 48);
    for (o, s) in [
        (rebase_off, rebase.len()),
        (bind_off, bind.len()),
        (0, 0),
        (0, 0),
        (export_off, export.len()),
    ] {
        put_u32(&mut lc, if s == 0 { 0 } else { o as u32 });
        put_u32(&mut lc, s as u32);
    }
    ncmds += 1;
    // LC_SYMTAB
    put_u32(&mut lc, 2);
    put_u32(&mut lc, 24);
    put_u32(&mut lc, sym_off as u32);
    put_u32(&mut lc, nsyms);
    put_u32(&mut lc, str_off as u32);
    put_u32(&mut lc, strtab.len() as u32);
    ncmds += 1;
    // LC_DYSYMTAB
    put_u32(&mut lc, 0xb);
    put_u32(&mut lc, 80);
    for v in [
        0,
        0,
        0,
        n_extdef,
        first_undef,
        imports.len() as u32,
        0,
        0,
        0,
        0,
        0,
        0,
        ind_off as u32,
        indirect.len() as u32,
        0,
        0,
        0,
        0,
    ] {
        put_u32(&mut lc, v);
    }
    ncmds += 1;
    // LC_LOAD_DYLINKER
    put_u32(&mut lc, 0xe);
    put_u32(&mut lc, align_up(12 + dylinker.len() as u64, 8) as u32);
    put_u32(&mut lc, 12);
    lc.extend_from_slice(dylinker);
    {
        let n = lc.len();
        pad_to(&mut lc, align_up(n as u64, 8) as usize);
    }
    ncmds += 1;
    // LC_UUID: derived from the inputs, so builds are reproducible.
    let mut seed = Vec::new();
    for i in inputs {
        seed.extend_from_slice(&sha256(&i.bytes));
    }
    let uuid = sha256(&seed);
    put_u32(&mut lc, 0x1b);
    put_u32(&mut lc, 24);
    lc.extend_from_slice(&uuid[..16]);
    ncmds += 1;
    // LC_BUILD_VERSION: macOS, minos 11.0, sdk 11.0, no tools.
    for v in [0x32, 24, 1, 0x000b_0000, 0x000b_0000, 0] {
        put_u32(&mut lc, v);
    }
    ncmds += 1;
    // LC_MAIN
    put_u32(&mut lc, 0x8000_0028);
    put_u32(&mut lc, 24);
    put_u64(&mut lc, main_addr - BASE);
    put_u64(&mut lc, 0);
    ncmds += 1;
    for l in &libs {
        let size = align_up(24 + l.len() as u64 + 1, 8) as usize;
        put_u32(&mut lc, 0xc);
        put_u32(&mut lc, size as u32);
        put_u32(&mut lc, 24);
        put_u32(&mut lc, 2);
        put_u32(&mut lc, 0x0001_0000);
        put_u32(&mut lc, 0x0001_0000);
        lc.extend_from_slice(l.as_bytes());
        {
            let n = lc.len();
            pad_to(&mut lc, n.div_ceil(8) * 8);
        }
        ncmds += 1;
    }
    // LC_CODE_SIGNATURE
    for v in [0x1d, 16, sig_off as u32, sig_len as u32] {
        put_u32(&mut lc, v);
    }
    ncmds += 1;
    debug_assert_eq!(lc.len(), lc_sizes, "load command size estimate");
    if lc.len() != lc_sizes {
        return Err(LinkError::Unsupported(format!(
            "internal error: load commands are {} bytes, expected {lc_sizes}",
            lc.len()
        )));
    }

    // ---- assemble the file
    let mut f: Vec<u8> = Vec::with_capacity(file_len as usize);
    put_u32(&mut f, MH_MAGIC_64);
    put_u32(&mut f, 0x0100_000c);
    put_u32(&mut f, 0);
    put_u32(&mut f, 2); // MH_EXECUTE
    put_u32(&mut f, ncmds);
    put_u32(&mut f, lc.len() as u32);
    put_u32(&mut f, 0x0020_0085); // NOUNDEFS | DYLDLINK | TWOLEVEL | PIE
    put_u32(&mut f, 0);
    f.extend_from_slice(&lc);
    let put_at = |f: &mut Vec<u8>, off: u64, bytes: &[u8]| {
        let o = off as usize;
        pad_to(f, o + bytes.len());
        f[o..o + bytes.len()].copy_from_slice(bytes);
    };
    put_at(&mut f, text_addr - BASE, &out.text);
    put_at(&mut f, stubs_addr - BASE, &stub_bytes);
    put_at(&mut f, const_addr - BASE, &out.konst);
    put_at(&mut f, got_addr - BASE, &got);
    put_at(&mut f, data_addr - BASE, &out.data);
    put_at(&mut f, rebase_off, &rebase);
    put_at(&mut f, bind_off, &bind);
    put_at(&mut f, export_off, &export);
    put_at(&mut f, sym_off, &symtab);
    let ind_bytes: Vec<u8> = indirect.iter().flat_map(|v| v.to_le_bytes()).collect();
    put_at(&mut f, ind_off, &ind_bytes);
    put_at(&mut f, str_off, &strtab);
    pad_to(&mut f, sig_off as usize);

    // ---- ad-hoc code signature (what `codesign -s -` produces)
    let be32 = |v: u32| v.to_be_bytes();
    let be64 = |v: u64| v.to_be_bytes();
    let mut cd = Vec::new();
    cd.extend_from_slice(&be32(0xfade_0c02));
    cd.extend_from_slice(&be32(cd_len as u32));
    cd.extend_from_slice(&be32(0x0002_0400));
    cd.extend_from_slice(&be32(0x0002_0002)); // adhoc | linker-signed
    cd.extend_from_slice(&be32((88 + sig_ident.len()) as u32)); // hashOffset
    cd.extend_from_slice(&be32(88)); // identOffset
    cd.extend_from_slice(&be32(0)); // nSpecialSlots
    cd.extend_from_slice(&be32(n_pages as u32));
    cd.extend_from_slice(&be32(sig_off as u32)); // codeLimit
    cd.extend_from_slice(&[32, 2, 0, 12]); // hashSize, SHA-256, platform, log2(page size)
    cd.extend_from_slice(&be32(0)); // spare2
    cd.extend_from_slice(&be32(0)); // scatterOffset
    cd.extend_from_slice(&be32(0)); // teamOffset
    cd.extend_from_slice(&be32(0)); // spare3
    cd.extend_from_slice(&be64(0)); // codeLimit64
    cd.extend_from_slice(&be64(0)); // execSegBase
    cd.extend_from_slice(&be64(text_filesize)); // execSegLimit
    cd.extend_from_slice(&be64(1)); // execSegFlags: main binary
    cd.extend_from_slice(&sig_ident);
    for page in f.chunks(4096) {
        cd.extend_from_slice(&sha256(page));
    }
    debug_assert_eq!(cd.len(), cd_len);
    f.extend_from_slice(&be32(0xfade_0cc0));
    f.extend_from_slice(&be32(sig_len as u32));
    f.extend_from_slice(&be32(1));
    f.extend_from_slice(&be32(0)); // CSSLOT_CODEDIRECTORY
    f.extend_from_slice(&be32(20));
    f.extend_from_slice(&cd);
    Ok(f)
}

fn gotkey(t: &Tgt) -> GotKey {
    match t {
        Tgt::Import(n) => GotKey::Import(n.clone()),
        Tgt::Def { obj, sect, off } => GotKey::Def(*obj, *sect, *off),
        Tgt::Abs(_) => GotKey::Import(String::new()),
    }
}

/// `ADRP xd, target` placed at `pc`.
fn adrp(rd: u32, pc: u64, target: u64) -> Result<u32, LinkError> {
    let pages = (target as i64 >> 12) - (pc as i64 >> 12);
    if !(-(1 << 20)..(1 << 20)).contains(&pages) {
        return rerr(format!("ADRP out of range ({pages} pages)"));
    }
    let imm = pages as u32 & 0x1f_ffff;
    Ok(0x9000_0000 | ((imm & 3) << 29) | ((imm >> 2) << 5) | rd)
}
