//! Target handling. Only linux/amd64 can be built and run in this environment;
//! the other targets must fail with a message that says what is missing.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build(example: &str, os: &str, cpu: &str) -> PathBuf {
    // One directory per call: tests run in parallel and must never overwrite a
    // binary that another test is executing.
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("habibi-cross-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(if os == "windows" {
        format!("{example}.exe")
    } else {
        example.to_string()
    });
    let r = Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg("build")
        .arg(root().join(format!("examples/{example}.habibi")))
        .args(["--os", os, "--cpu", cpu, "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    out
}

fn header(p: &Path) -> Vec<u8> {
    std::fs::read(p).unwrap()[..20].to_vec()
}

#[test]
fn linux_amd64_produces_an_elf_without_any_other_tool() {
    // On another host (an arm64 runner) the amd64 runtime is a cross build that is not made here.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        eprintln!("not an amd64 Linux host, skipping");
        return;
    }
    let h = header(&build("souq", "linux", "amd64"));
    assert!(&h[..4] == b"\x7fELF" && h[7] == 0 && h[18] == 0x3e);
}

#[test]
fn other_targets_say_what_they_need() {
    // Cross runtimes need the Rust standard library for the target, which this
    // environment does not have, so the compiler must say so clearly.
    for (os, cpu, triple) in [
        ("linux", "arm64", "aarch64-unknown-linux-gnu"),
        ("macosx", "arm64", "aarch64-apple-darwin"),
    ] {
        // The host's own target is built with the host runtime, so nothing is missing there.
        if (cpu == "arm64"
            && os == "linux"
            && cfg!(all(target_os = "linux", target_arch = "aarch64")))
            || (os == "macosx" && cfg!(target_os = "macos"))
        {
            continue;
        }
        let r = Command::new(env!("CARGO_BIN_EXE_habibi"))
            .arg("build")
            .arg(root().join("examples/hello.habibi"))
            .args(["--os", os, "--cpu", cpu, "-o"])
            .arg(std::env::temp_dir().join("habibi-never"))
            .env_remove("HABIBI_RT_LIB")
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&r.stderr);
        assert!(
            !r.status.success() && err.contains(triple) && err.contains("runtime library"),
            "{err}"
        );
    }
}

#[test]
fn unknown_targets_are_refused() {
    let r = Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg("build")
        .arg(root().join("examples/hello.habibi"))
        .args(["--os", "templeos"])
        .output()
        .unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stderr).contains("no native backend"));
}

/// Windows end to end: Cranelift's COFF object + habibi-link's PE writer, run under Wine.
/// The runtime here is a tiny C stand-in (`fixtures/windows_stub_rt.c`, compiled with zig),
/// because the Windows Rust standard library is not installable in every environment.
/// The real runtime's Windows layer is built and tested by CI.
#[test]
fn windows_exe_runs_under_wine() {
    let wine = std::env::var("HABIBI_WINE").unwrap_or_else(|_| "wine".into());
    if Command::new(&wine).arg("--version").output().is_err() {
        eprintln!("wine not installed, skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("habibi-win-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("hello.exe");
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/windows_stub_rt.o");
    let r = Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg("build")
        .arg(root().join("examples/hello.habibi"))
        .args(["--os", "windows", "-o"])
        .arg(&exe)
        .env("HABIBI_RT_LIB", rt)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let o = Command::new(wine)
        .arg(&exe)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(
            "HOME",
            std::env::var("HOME").unwrap_or_else(|_| "/root".into()),
        )
        .env("WINEDEBUG", "-all")
        .env("WINEPREFIX", dir.join("prefix").display().to_string())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).replace('\r', ""),
        "Salam, World! Yalla, let's code.\n"
    );
    assert!(o.status.success());
}

/// Linux arm64 end to end under QEMU user-mode: Cranelift's aarch64 object + habibi-link's ELF
/// writer, running against the real arm64 glibc. Needs `qemu-aarch64` and the arm64 C library
/// (`apt install qemu-user libc6-arm64-cross`, or point HABIBI_ARM64_SYSROOT at one).
#[test]
fn linux_arm64_runs_under_qemu() {
    let qemu = std::env::var("HABIBI_QEMU_AARCH64").unwrap_or_else(|_| "qemu-aarch64".into());
    let sysroot =
        std::env::var("HABIBI_ARM64_SYSROOT").unwrap_or_else(|_| "/usr/aarch64-linux-gnu".into());
    if Command::new(&qemu).arg("--version").output().is_err()
        || !Path::new(&sysroot)
            .join("lib/ld-linux-aarch64.so.1")
            .exists()
    {
        eprintln!("qemu-aarch64 or the arm64 sysroot is missing, skipping");
        return;
    }
    let dir = std::env::temp_dir().join(format!("habibi-arm64-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("hello");
    let rt = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/arm64_stub_rt.o");
    let r = Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg("build")
        .arg(root().join("examples/hello.habibi"))
        .args(["--os", "linux", "--cpu", "arm64", "-o"])
        .arg(&exe)
        .env("HABIBI_RT_LIB", rt)
        .output()
        .unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let h = header(&exe);
    assert!(&h[..4] == b"\x7fELF" && h[18] == 0xb7, "an aarch64 ELF");
    let o = Command::new(qemu)
        .arg("-L")
        .arg(&sysroot)
        .arg(&exe)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        "Salam, World! Yalla, let's code.\n",
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}
