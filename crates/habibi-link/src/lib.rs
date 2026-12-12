//! `habibi-link`: a small linker in pure Rust. It reads relocatable objects and
//! static archives (via the `object` crate) and writes a native executable
//! directly, with no system linker and no C toolchain.
//!
//! | Target | Status |
//! |---|---|
//! | linux/amd64 | complete, tested by running the output |
//! | freebsd/amd64 | same ELF writer, FreeBSD interpreter and `_start`; never executed |
//! | linux/arm64 | relocations, PLT and `_start` written; structure checked, never executed |
//! | windows/amd64, macos/arm64 | not implemented: `link` returns [`LinkError::Unsupported`] |
//!
//! Executables are dynamically linked non-PIE `ET_EXEC` files that import their C
//! functions from the system libraries (`DT_NEEDED`) through a PLT/GOT.

mod elf;
mod input;
mod macho;
mod pe;

use std::path::PathBuf;

/// What to link for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    LinuxAmd64,
    LinuxArm64,
    FreebsdAmd64,
    WindowsAmd64,
    MacosArm64,
}

impl Target {
    /// OS name as used by `habibi_ir::lir::library_file`.
    pub fn os(self) -> &'static str {
        match self {
            Target::LinuxAmd64 | Target::LinuxArm64 => "linux",
            Target::FreebsdAmd64 => "freebsd",
            Target::WindowsAmd64 => "windows",
            Target::MacosArm64 => "macos",
        }
    }
    pub fn from_triple(t: &str) -> Option<Target> {
        Some(match t {
            "x86_64-unknown-linux-gnu" => Target::LinuxAmd64,
            "aarch64-unknown-linux-gnu" => Target::LinuxArm64,
            "x86_64-unknown-freebsd" => Target::FreebsdAmd64,
            "x86_64-pc-windows-msvc" | "x86_64-pc-windows-gnu" => Target::WindowsAmd64,
            "aarch64-apple-darwin" => Target::MacosArm64,
            _ => return None,
        })
    }
}

/// An object file (`.o`) or static archive (`.a`) given as bytes.
pub struct Input {
    pub name: String,
    pub bytes: Vec<u8>,
}

impl Input {
    pub fn new(name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Input {
            name: name.into(),
            bytes,
        }
    }
    pub fn from_path(path: &std::path::Path) -> std::io::Result<Self> {
        Ok(Input {
            name: path.display().to_string(),
            bytes: std::fs::read(path)?,
        })
    }
}

pub struct LinkOpts {
    pub target: Target,
    /// The function the C runtime start code calls, normally `main`.
    pub entry: String,
    /// Library stems ("m", "c", "sqlite3") mapped to file names per OS.
    /// libc and libm are always added (the runtime uses both).
    pub needed_libs: Vec<String>,
    pub output: PathBuf,
}

impl LinkOpts {
    pub fn new(target: Target, output: impl Into<PathBuf>) -> Self {
        LinkOpts {
            target,
            entry: "main".into(),
            needed_libs: vec!["m".to_string()],
            output: output.into(),
        }
    }
}

#[derive(Debug)]
pub enum LinkError {
    /// An input is not a valid object or archive.
    Parse(String),
    /// Symbols nobody defines (only reported for names we can prove are missing).
    Undefined(Vec<String>),
    Duplicate(String),
    /// A relocation we cannot apply (unknown type, out of range, ...).
    Reloc(String),
    Unsupported(String),
    Io(std::io::Error),
}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LinkError::Parse(m) => write!(f, "cannot read input: {m}"),
            LinkError::Undefined(v) => write!(f, "undefined symbols: {}", v.join(", ")),
            LinkError::Duplicate(n) => write!(f, "symbol '{n}' is defined twice"),
            LinkError::Reloc(m) => write!(f, "relocation error: {m}"),
            LinkError::Unsupported(m) => write!(f, "unsupported: {m}"),
            LinkError::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<std::io::Error> for LinkError {
    fn from(e: std::io::Error) -> Self {
        LinkError::Io(e)
    }
}

/// Link `inputs` and return the executable's bytes.
pub fn link_to_bytes(inputs: &[Input], opts: &LinkOpts) -> Result<Vec<u8>, LinkError> {
    match opts.target {
        Target::LinuxAmd64 | Target::LinuxArm64 | Target::FreebsdAmd64 => {
            let blobs = input::expand(inputs)?;
            elf::link(&blobs, opts)
        }
        Target::WindowsAmd64 => pe::link(inputs, opts),
        Target::MacosArm64 => macho::link(inputs, opts),
    }
}

/// Link and write the executable to `opts.output` (mode 755 on Unix).
pub fn link(inputs: &[Input], opts: &LinkOpts) -> Result<(), LinkError> {
    let bytes = link_to_bytes(inputs, opts)?;
    std::fs::write(&opts.output, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&opts.output, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
