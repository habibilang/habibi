//! These tests link real programs with `habibi-link` and run them. No system linker is used;
//! the objects are written with the `object` crate and the runtime archive is built by cargo.
use habibi_link::{link, Input, LinkOpts, Target};
use object::write::{Object, Relocation, StandardSection, Symbol, SymbolSection};
use object::{
    Architecture, BinaryFormat, Endianness, RelocationFlags, SymbolFlags, SymbolKind, SymbolScope,
};
use std::path::{Path, PathBuf};
use std::process::Command;

const PC32: u32 = 2;
const PLT32: u32 = 4;

/// A tiny x86-64 assembler: bytes plus relocations to named symbols.
struct Asm {
    obj: Object<'static>,
    text: object::write::SectionId,
    code: Vec<u8>,
    relocs: Vec<(u64, String, u32)>,
    funcs: Vec<(String, u64)>,
}

impl Asm {
    fn new() -> Self {
        let mut obj = Object::new(BinaryFormat::Elf, Architecture::X86_64, Endianness::Little);
        let text = obj.section_id(StandardSection::Text);
        Asm {
            obj,
            text,
            code: vec![],
            relocs: vec![],
            funcs: vec![],
        }
    }
    fn func(&mut self, name: &str) {
        while self.code.len() % 16 != 0 {
            self.code.push(0xcc);
        }
        self.funcs.push((name.into(), self.code.len() as u64));
    }
    fn b(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    fn call(&mut self, sym: &str) {
        self.b(&[0xe8]);
        self.relocs
            .push((self.code.len() as u64, sym.into(), PLT32));
        self.b(&[0; 4]);
    }
    /// `lea reg, [rip + sym]`; `modrm_reg` is 0x3d for rdi, 0x35 for rsi.
    fn lea(&mut self, modrm_reg: u8, sym: &str) {
        self.b(&[0x48, 0x8d, modrm_reg]);
        self.relocs.push((self.code.len() as u64, sym.into(), PC32));
        self.b(&[0; 4]);
    }
    fn finish(mut self, rodata: &[(&str, &[u8])]) -> Vec<u8> {
        let text = self.text;
        self.obj.append_section_data(text, &self.code, 16);
        for (name, off) in &self.funcs {
            self.obj.add_symbol(Symbol {
                name: name.clone().into_bytes(),
                value: *off,
                size: 0,
                kind: SymbolKind::Text,
                scope: SymbolScope::Dynamic,
                weak: false,
                section: SymbolSection::Section(text),
                flags: SymbolFlags::None,
            });
        }
        let ro = self.obj.section_id(StandardSection::ReadOnlyData);
        for (name, data) in rodata {
            let off = self.obj.append_section_data(ro, data, 1);
            self.obj.add_symbol(Symbol {
                name: name.as_bytes().to_vec(),
                value: off,
                size: data.len() as u64,
                kind: SymbolKind::Data,
                scope: SymbolScope::Compilation,
                weak: false,
                section: SymbolSection::Section(ro),
                flags: SymbolFlags::None,
            });
        }
        let mut ids = std::collections::HashMap::new();
        for (off, sym, ty) in std::mem::take(&mut self.relocs) {
            let id = *ids.entry(sym.clone()).or_insert_with(|| {
                if let Some(id) = self.obj.symbol_id(sym.as_bytes()) {
                    id
                } else {
                    self.obj.add_symbol(Symbol {
                        name: sym.clone().into_bytes(),
                        value: 0,
                        size: 0,
                        kind: SymbolKind::Unknown,
                        scope: SymbolScope::Unknown,
                        weak: false,
                        section: SymbolSection::Undefined,
                        flags: SymbolFlags::None,
                    })
                }
            });
            self.obj
                .add_relocation(
                    text,
                    Relocation {
                        offset: off,
                        symbol: id,
                        addend: -4,
                        flags: RelocationFlags::Elf {
                            r_type: object::elf::RelocationType(ty),
                        },
                    },
                )
                .unwrap();
        }
        self.obj.write().unwrap()
    }
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `libhabibi_rt.a`, built with the freestanding profile if it is not there yet.
fn runtime() -> Input {
    let lib = workspace().join("target/rt/libhabibi_rt.a");
    if !lib.exists() {
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
        let ok = Command::new(cargo)
            .args(["build", "--profile", "rt", "-p", "habibi-rt-static"])
            .current_dir(workspace())
            .status()
            .unwrap()
            .success();
        assert!(ok, "could not build libhabibi_rt.a");
    }
    Input::from_path(&lib).unwrap()
}

fn out_path(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("habibi-link-tests-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d.join(name)
}

fn run(exe: &Path, zakat: bool) -> (String, String, i32) {
    let mut c = Command::new(exe);
    c.env_clear();
    if zakat {
        c.env("HABIBI_ZAKAT", "1");
    }
    // Executing a file another test thread just wrote can fail with ETXTBSY; retry briefly.
    let mut tries = 0;
    let o = loop {
        match c.output() {
            Ok(o) => break o,
            Err(e) if tries < 20 => {
                tries += 1;
                let _ = e;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(e) => panic!("cannot run {}: {e}", exe.display()),
        }
    };
    (
        String::from_utf8_lossy(&o.stdout).into(),
        String::from_utf8_lossy(&o.stderr).into(),
        o.status.code().unwrap_or(-1),
    )
}

#[test]
fn links_a_hand_made_object_that_calls_libc() {
    // These run hand-written x86-64 code and the host-built runtime.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("skipped: not an x86-64 Linux host");
        return;
    }
    let mut a = Asm::new();
    a.func("main");
    a.b(&[0x48, 0x83, 0xec, 0x08]); // sub rsp, 8
    a.lea(0x3d, "msg");
    a.call("puts");
    a.b(&[0x31, 0xc0, 0x48, 0x83, 0xc4, 0x08, 0xc3]); // xor eax,eax; add rsp,8; ret
    let o = a.finish(&[("msg", b"Salam from habibi-link\0")]);
    let exe = out_path("puts");
    link(
        &[Input::new("puts.o", o)],
        &LinkOpts::new(Target::LinuxAmd64, &exe),
    )
    .unwrap();
    let (out, _, code) = run(&exe, false);
    assert_eq!((out.as_str(), code), ("Salam from habibi-link\n", 0));
}

#[test]
fn links_the_rust_runtime_archive() {
    // These run hand-written x86-64 code and the host-built runtime.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("skipped: not an x86-64 Linux host");
        return;
    }
    let mut a = Asm::new();
    a.func("main");
    a.b(&[0x53]); // push rbx
    a.lea(0x3d, "msg");
    a.b(&[0xbe, 27, 0, 0, 0]); // mov esi, 27
    a.call("hb_str_lit");
    a.b(&[0x48, 0x89, 0xc3, 0x48, 0x89, 0xc7]); // mov rbx,rax; mov rdi,rax
    a.call("hb_println");
    a.b(&[0x48, 0x89, 0xdf]); // mov rdi, rbx
    a.call("hb_release");
    a.call("hb_report");
    a.b(&[0x31, 0xc0, 0x5b, 0xc3]); // xor eax,eax; pop rbx; ret
    let o = a.finish(&[("msg", b"Salam from the Rust runtime")]);
    let exe = out_path("rt");
    link(
        &[Input::new("main.o", o), runtime()],
        &LinkOpts::new(Target::LinuxAmd64, &exe),
    )
    .unwrap();
    let (out, err, code) = run(&exe, true);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Salam from the Rust runtime\n");
    assert_eq!(err, "zakat: 0 live objects\n");
}

#[test]
fn tasks_run_on_real_threads() {
    // These run hand-written x86-64 code and the host-built runtime.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("skipped: not an x86-64 Linux host");
        return;
    }
    let mut a = Asm::new();
    a.func("taskfn"); // task in rdi: slot2 * 2 -> slot0
    a.b(&[0x53, 0x48, 0x89, 0xfb]); // push rbx; mov rbx, rdi
    a.b(&[0xbe, 2, 0, 0, 0, 0x31, 0xd2]); // mov esi,2; xor edx,edx
    a.call("hb_get");
    a.b(&[0x48, 0x01, 0xc0, 0x48, 0x89, 0xc2]); // add rax,rax; mov rdx,rax
    a.b(&[0x48, 0x89, 0xdf, 0x31, 0xf6]); // mov rdi,rbx; xor esi,esi
    a.call("hb_set");
    a.b(&[0x5b, 0xc3]);
    a.func("main");
    a.b(&[0x53]);
    a.b(&[0xbf, 3, 0, 0, 0, 0x31, 0xf6]); // mov edi,3; xor esi,esi
    a.call("hb_alloc_record");
    a.b(&[
        0x48, 0x89, 0xc3, 0x48, 0x89, 0xc7, 0xbe, 2, 0, 0, 0, 0xba, 21, 0, 0, 0,
    ]);
    a.call("hb_set");
    a.b(&[0x48, 0x89, 0xdf]);
    a.lea(0x35, "taskfn");
    a.call("hb_spawn");
    a.b(&[0x48, 0x89, 0xdf]);
    a.call("hb_await");
    a.b(&[0x48, 0x89, 0xdf, 0x31, 0xf6, 0x31, 0xd2]);
    a.call("hb_get");
    a.b(&[0x48, 0x89, 0xc7]);
    a.call("hb_str_from_int");
    a.b(&[0x48, 0x89, 0xc7]);
    a.call("hb_println");
    a.b(&[0x48, 0x89, 0xdf]);
    a.call("hb_release");
    a.b(&[0x31, 0xc0, 0x5b, 0xc3]);
    let o = a.finish(&[]);
    let exe = out_path("tasks");
    link(
        &[Input::new("tasks.o", o), runtime()],
        &LinkOpts::new(Target::LinuxAmd64, &exe),
    )
    .unwrap();
    let (out, err, code) = run(&exe, false);
    assert_eq!((out.as_str(), code), ("42\n", 0), "{err}");
}

#[test]
fn undefined_entry_is_an_error() {
    let mut a = Asm::new();
    a.func("not_main");
    a.b(&[0xc3]);
    let o = a.finish(&[]);
    let r = link(
        &[Input::new("x.o", o)],
        &LinkOpts::new(Target::LinuxAmd64, out_path("none")),
    );
    assert!(matches!(r, Err(habibi_link::LinkError::Undefined(_))));
}

#[test]
fn freebsd_image_is_well_formed_and_windows_rejects_elf() {
    use object::Object as _;
    let mut a = Asm::new();
    a.func("main");
    a.b(&[0xc3]);
    let o = a.finish(&[]);
    let opts = LinkOpts::new(Target::FreebsdAmd64, out_path("bsd"));
    let bytes = habibi_link::link_to_bytes(&[Input::new("x.o", o.clone())], &opts).unwrap();
    assert_eq!(bytes[7], 9, "FreeBSD OSABI");
    let f = object::File::parse(&bytes[..]).unwrap();
    assert_eq!(f.format(), BinaryFormat::Elf);
    assert!(f.entry() >= 0x400000);
    let _ = f.sections().count();
    // an ELF object is not a Windows input
    let r = habibi_link::link_to_bytes(
        &[Input::new("x.o", o)],
        &LinkOpts::new(Target::WindowsAmd64, out_path("w")),
    );
    assert!(matches!(r, Err(habibi_link::LinkError::Parse(_))));
}

#[test]
fn arm64_image_is_well_formed() {
    use object::Object as _;
    let mut obj = Object::new(BinaryFormat::Elf, Architecture::Aarch64, Endianness::Little);
    let text = obj.section_id(StandardSection::Text);
    obj.append_section_data(text, &[0xc0, 0x03, 0x5f, 0xd6], 4); // ret
    obj.add_symbol(Symbol {
        name: b"main".to_vec(),
        value: 0,
        size: 4,
        kind: SymbolKind::Text,
        scope: SymbolScope::Dynamic,
        weak: false,
        section: SymbolSection::Section(text),
        flags: SymbolFlags::None,
    });
    let bytes = habibi_link::link_to_bytes(
        &[Input::new("a.o", obj.write().unwrap())],
        &LinkOpts::new(Target::LinuxArm64, out_path("arm")),
    )
    .unwrap();
    let f = object::File::parse(&bytes[..]).unwrap();
    assert_eq!(f.architecture(), Architecture::Aarch64);
    // A wrong-architecture input is rejected.
    let mut a = Asm::new();
    a.func("main");
    a.b(&[0xc3]);
    let x86 = a.finish(&[]);
    assert!(habibi_link::link_to_bytes(
        &[Input::new("x.o", x86)],
        &LinkOpts::new(Target::LinuxArm64, out_path("arm2"))
    )
    .is_err());
}
