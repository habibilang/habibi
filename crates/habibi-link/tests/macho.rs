//! Mach-O arm64 output. There is no Mac in the test environment, so these tests check the
//! file the way dyld and the kernel would read it: load commands, segment layout, the entry
//! point, and the ad-hoc code signature (every page hash is recomputed). When `llvm-objdump`
//! is installed it must also parse the image and see the same rebase and bind records.
//! `fixtures/macos_hello.o` is real compiler output (zig cc), source next to it.
//! CI runs the same program for real on a macOS runner.
use habibi_link::{link_to_bytes, Input, LinkOpts, Target};
use object::{Object, ObjectSection, ObjectSegment};
use sha2::{Digest, Sha256};
use std::process::Command;

fn image() -> Vec<u8> {
    let inputs = [Input::new(
        "macos_hello.o",
        include_bytes!("fixtures/macos_hello.o").to_vec(),
    )];
    link_to_bytes(&inputs, &LinkOpts::new(Target::MacosArm64, "out"))
        .unwrap_or_else(|e| panic!("{e}"))
}

fn be32(b: &[u8], o: usize) -> u32 {
    u32::from_be_bytes(b[o..o + 4].try_into().unwrap())
}
fn le32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn le64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

/// (command, offset of the command) for every load command.
fn load_commands(b: &[u8]) -> Vec<(u32, usize)> {
    assert_eq!(le32(b, 0), 0xfeed_facf, "MH_MAGIC_64");
    let (n, mut off) = (le32(b, 16) as usize, 32);
    let mut v = vec![];
    for _ in 0..n {
        let (cmd, size) = (le32(b, off), le32(b, off + 4) as usize);
        assert!(
            size >= 8 && size % 8 == 0,
            "load command sizes are multiples of 8"
        );
        v.push((cmd, off));
        off += size;
    }
    assert!(
        off <= 32 + le32(b, 20) as usize,
        "commands fit in sizeofcmds"
    );
    v
}

#[test]
fn header_and_segments() {
    let b = image();
    let f = object::File::parse(&b[..]).unwrap();
    assert_eq!(f.format(), object::BinaryFormat::MachO);
    assert_eq!(f.architecture(), object::Architecture::Aarch64);
    assert_eq!(le32(&b, 4), 0x0100_000c, "CPU_TYPE_ARM64");
    assert_eq!(le32(&b, 12), 2, "MH_EXECUTE");
    let names: Vec<_> = f
        .segments()
        .map(|s| s.name().unwrap().unwrap().to_string())
        .collect();
    assert_eq!(names, ["__PAGEZERO", "__TEXT", "__DATA", "__LINKEDIT"]);
    for s in f.segments().skip(1) {
        assert_eq!(s.address() % 0x4000, 0, "arm64 pages are 16 KiB");
        let (off, size) = s.file_range();
        assert_eq!(off % 0x4000, 0);
        assert!(off + size <= b.len() as u64);
    }
    // Sections nest inside their segment and never overlap.
    let mut spans: Vec<(u64, u64)> = f
        .sections()
        .filter(|s| s.size() > 0)
        .map(|s| (s.address(), s.address() + s.size()))
        .collect();
    spans.sort();
    assert!(spans.windows(2).all(|w| w[0].1 <= w[1].0), "{spans:x?}");
}

#[test]
fn entry_point_is_inside_text_and_libsystem_is_loaded() {
    let b = image();
    let lcs = load_commands(&b);
    let (_, main) = *lcs
        .iter()
        .find(|(c, _)| *c == 0x8000_0028)
        .expect("LC_MAIN");
    let entryoff = le64(&b, main + 8);
    let f = object::File::parse(&b[..]).unwrap();
    let text = f.section_by_name("__text").expect("__text");
    let (toff, tsize) = text.file_range().unwrap();
    assert!(
        entryoff >= toff && entryoff < toff + tsize,
        "entry {entryoff:#x} not in __text"
    );
    assert_eq!(entryoff % 4, 0);
    assert!(lcs.iter().any(|(c, _)| *c == 0xe), "LC_LOAD_DYLINKER");
    let dylib = lcs.iter().find(|(c, _)| *c == 0xc).expect("LC_LOAD_DYLIB");
    let name_off = le32(&b, dylib.1 + 8) as usize;
    let name = &b[dylib.1 + name_off..];
    assert!(name.starts_with(b"/usr/lib/libSystem.B.dylib\0"));
    assert!(
        lcs.iter().any(|(c, _)| *c == 0x32),
        "LC_BUILD_VERSION (dyld refuses images without a platform)"
    );
}

#[test]
fn the_ad_hoc_signature_matches_the_file() {
    let b = image();
    let lcs = load_commands(&b);
    let (_, sig) = *lcs
        .iter()
        .find(|(c, _)| *c == 0x1d)
        .expect("LC_CODE_SIGNATURE: arm64 macOS refuses unsigned code");
    let (dataoff, datasize) = (le32(&b, sig + 8) as usize, le32(&b, sig + 12) as usize);
    assert_eq!(
        dataoff + datasize,
        b.len(),
        "the signature is the last thing in the file"
    );
    let blob = &b[dataoff..];
    assert_eq!(be32(blob, 0), 0xfade_0cc0, "SuperBlob");
    assert_eq!(be32(blob, 4) as usize, datasize);
    let cd_off = be32(blob, 16) as usize; // first (and only) index entry: the CodeDirectory
    let cd = &blob[cd_off..];
    assert_eq!(be32(cd, 0), 0xfade_0c02, "CodeDirectory");
    let (hash_off, n_code, code_limit) = (
        be32(cd, 16) as usize,
        be32(cd, 28) as usize,
        be32(cd, 32) as usize,
    );
    let (hash_size, hash_type, page_log2) = (cd[36], cd[37], cd[39]);
    assert_eq!((hash_size, hash_type), (32, 2), "SHA-256");
    assert_eq!(
        code_limit, dataoff,
        "the signature covers everything before itself"
    );
    let page = 1usize << page_log2;
    assert_eq!(n_code, code_limit.div_ceil(page));
    for i in 0..n_code {
        let chunk = &b[i * page..((i + 1) * page).min(code_limit)];
        let want = Sha256::digest(chunk);
        assert_eq!(
            &cd[hash_off + i * 32..hash_off + (i + 1) * 32],
            &want[..],
            "page {i}"
        );
    }
}

#[test]
fn llvm_objdump_agrees_about_rebases_and_binds() {
    let Ok(_) = Command::new("llvm-objdump").arg("--version").output() else {
        eprintln!("llvm-objdump not installed, skipping");
        return;
    };
    let path = std::env::temp_dir().join(format!("habibi-macho-{}", std::process::id()));
    std::fs::write(&path, image()).unwrap();
    let run = |flag: &str| {
        let o = Command::new("llvm-objdump")
            .args(["--macho", flag])
            .arg(&path)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let binds = run("--bind");
    assert!(
        binds.contains("libSystem") && binds.contains("_printf"),
        "{binds}"
    );
    let rebases = run("--rebase");
    assert!(
        rebases.contains("pointer"),
        "the `msg` pointer needs a rebase:\n{rebases}"
    );
    let disasm = run("-d");
    assert!(
        disasm.contains("_main:") && disasm.contains("adrp"),
        "{disasm}"
    );
}

#[test]
fn garbage_input_is_an_error() {
    let r = link_to_bytes(
        &[Input::new("empty.o", vec![])],
        &LinkOpts::new(Target::MacosArm64, "x"),
    );
    assert!(r.is_err());
}
