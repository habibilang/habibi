//! PE32+ output, run under Wine when it is installed.
//!
//! `fixtures/windows_hello.o` is real compiler output (`zig cc -target x86_64-windows-gnu -c`,
//! source next to it), so the linker is tested against objects it did not write itself.
use habibi_link::{link, Input, LinkOpts, Target};
use std::process::Command;

fn build(name: &str, objects: &[(&str, Vec<u8>)]) -> std::path::PathBuf {
    let out = std::env::temp_dir().join(format!("habibi-pe-{}-{name}.exe", std::process::id()));
    let inputs: Vec<Input> = objects
        .iter()
        .map(|(n, b)| Input::new(*n, b.clone()))
        .collect();
    link(&inputs, &LinkOpts::new(Target::WindowsAmd64, &out)).unwrap_or_else(|e| panic!("{e}"));
    out
}

fn wine() -> Option<Command> {
    let w = std::env::var("HABIBI_WINE").ok().or_else(|| {
        ["wine64", "wine"]
            .iter()
            .find(|w| Command::new(w).arg("--version").output().is_ok())
            .map(|s| s.to_string())
    })?;
    let prefix = std::env::temp_dir().join(format!("habibi-wine-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&prefix);
    let mut c = Command::new(w);
    c.env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/local/bin")
        .env(
            "HOME",
            std::env::var("HOME").unwrap_or_else(|_| "/root".into()),
        )
        .env("WINEDEBUG", "-all")
        .env(
            "WINEPREFIX",
            // A private prefix we own: a shared or inherited one can belong to another user.
            prefix,
        );
    Some(c)
}

#[test]
fn image_headers_are_well_formed() {
    let exe = build(
        "hdr",
        &[(
            "hello.o",
            include_bytes!("fixtures/windows_hello.o").to_vec(),
        )],
    );
    let bytes = std::fs::read(&exe).unwrap();
    use object::{Object, ObjectSection};
    let f = object::File::parse(&bytes[..]).unwrap();
    assert_eq!(f.format(), object::BinaryFormat::Pe);
    assert_eq!(f.architecture(), object::Architecture::X86_64);
    let names: Vec<_> = f
        .sections()
        .map(|s| s.name().unwrap().to_string())
        .collect();
    assert_eq!(names, [".text", ".rdata", ".idata", ".data"]);
    for want in ["GetStdHandle", "WriteFile", "ExitProcess", "KERNEL32.dll"] {
        let want = if want == "KERNEL32.dll" {
            "kernel32.dll"
        } else {
            want
        };
        assert!(
            bytes.windows(want.len()).any(|w| w == want.as_bytes()),
            "missing import {want}"
        );
    }
}

#[test]
fn zig_compiled_program_runs_under_wine() {
    let Some(mut wine) = wine() else {
        eprintln!("wine not installed, skipping");
        return;
    };
    let exe = build(
        "run",
        &[(
            "hello.o",
            include_bytes!("fixtures/windows_hello.o").to_vec(),
        )],
    );
    let out = wine.arg(&exe).output().unwrap();
    if String::from_utf8_lossy(&out.stderr).contains("not owned by you") {
        eprintln!("wine refuses this machine's /tmp, skipping");
        return;
    }
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace('\r', ""),
        "Hello from a linked PE\n",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(42));
}

#[test]
fn undefined_symbols_are_reported() {
    // an object that references a function nobody provides becomes an import (kernel32 for
    // CamelCase), but a missing entry point is an error
    let r = link(
        &[Input::new(
            "empty.o",
            include_bytes!("fixtures/windows_hello.o").to_vec(),
        )],
        &{
            let mut o = LinkOpts::new(
                Target::WindowsAmd64,
                std::env::temp_dir().join("habibi-pe-none.exe"),
            );
            o.entry = "nothing_here".into();
            o
        },
    );
    assert!(r.is_err());
}
