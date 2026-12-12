//! Low-level IR: flat procedures made of basic blocks, ready for a code generator.
//! Values are typed virtual registers; each is assigned once (SSA-friendly) except
//! `Local` slots, which are mutable stack cells.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LTy {
    I8,
    I32,
    I64,
    F32,
    F64,
    /// Pointer-sized.
    Ptr,
}

impl LTy {
    pub fn size(self) -> u32 {
        match self {
            LTy::I8 => 1,
            LTy::I32 | LTy::F32 => 4,
            LTy::I64 | LTy::F64 | LTy::Ptr => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Reg(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockId(pub u32);
/// A mutable stack slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LocalId(pub u32);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldLayout {
    pub offset: u32,
    pub ty: LTy,
    /// A Zakat-managed pointer that the record owns.
    pub managed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructLayout {
    pub name: String,
    pub size: u32,
    pub align: u32,
    pub fields: Vec<FieldLayout>,
    /// Laid out for C (`repr_c`), not for the Habibi heap header.
    pub repr_c: bool,
}

impl StructLayout {
    /// Lay out fields in order with natural alignment, like C.
    pub fn c_layout(name: &str, fields: &[(LTy, bool)], repr_c: bool) -> Self {
        let mut offset = 0u32;
        let mut align = 1u32;
        let mut out = Vec::new();
        for &(ty, managed) in fields {
            let a = ty.size();
            align = align.max(a);
            offset = offset.next_multiple_of(a);
            out.push(FieldLayout {
                offset,
                ty,
                managed,
            });
            offset += a;
        }
        StructLayout {
            name: name.to_string(),
            size: offset.next_multiple_of(align),
            align,
            fields: out,
            repr_c,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Callee {
    /// Another procedure in this program.
    Internal(String),
    /// A runtime export, always named `hb_*`.
    Runtime(String),
    /// A C-ABI function from a dynamic library.
    Ajnabi { lib: String, symbol: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinKind {
    Add,
    Sub,
    Mul,
    SDiv,
    SRem,
    And,
    Or,
    Xor,
    Shl,
    Shr,
    FAdd,
    FSub,
    FMul,
    FDiv,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Inst {
    ConstInt {
        dst: Reg,
        ty: LTy,
        value: i64,
    },
    ConstFloat {
        dst: Reg,
        ty: LTy,
        value: f64,
    },
    /// Address of a string literal in `.rodata` (NUL-terminated bytes).
    DataAddr {
        dst: Reg,
        data: u32,
    },
    /// Address of a global variable.
    GlobalAddr {
        dst: Reg,
        global: u32,
    },
    Copy {
        dst: Reg,
        src: Reg,
    },
    /// Square root of an F64 (the hardware instruction).
    FSqrt {
        dst: Reg,
        src: Reg,
    },
    Bin {
        dst: Reg,
        kind: BinKind,
        lhs: Reg,
        rhs: Reg,
    },
    /// Integer compare giving an I8 0/1.
    ICmp {
        dst: Reg,
        cmp: Cmp,
        lhs: Reg,
        rhs: Reg,
    },
    FCmp {
        dst: Reg,
        cmp: Cmp,
        lhs: Reg,
        rhs: Reg,
    },
    /// Numeric conversion. Integer widening sign-extends, except from `I8`, which is
    /// a bool/byte and zero-extends; narrowing truncates; int -> float is signed;
    /// float -> int truncates toward zero; `F32` <-> `F64` rounds.
    /// `I64` <-> `Ptr` is a no-op (same width).
    Convert {
        dst: Reg,
        to: LTy,
        src: Reg,
    },
    /// Read a stack slot / write a stack slot.
    LoadLocal {
        dst: Reg,
        local: LocalId,
    },
    StoreLocal {
        local: LocalId,
        src: Reg,
    },
    /// Memory access at `base + offset` (struct fields use layout offsets).
    Load {
        dst: Reg,
        ty: LTy,
        base: Reg,
        offset: u32,
    },
    Store {
        ty: LTy,
        base: Reg,
        offset: u32,
        src: Reg,
    },
    Call {
        dst: Option<Reg>,
        callee: Callee,
        args: Vec<Reg>,
        ret: Option<LTy>,
    },
    /// Zakat: increment / decrement the reference count of a managed pointer.
    /// Both are null-safe (they call `hb_retain` / `hb_release`).
    Retain {
        value: Reg,
    },
    Release {
        value: Reg,
    },
    /// Load the thread-local pending-error flag (I8, nonzero = an error is set).
    ErrFlag {
        dst: Reg,
    },
    /// The address of an internal procedure (used to hand a task thunk to `hb_spawn`).
    FuncAddr {
        dst: Reg,
        name: String,
    },
}

/// Byte offsets into a runtime heap object (`habibi-rt`'s `Obj`). Generated code reads a
/// record field or a list element straight from memory with these; a test in `habibi-rt`
/// keeps them honest.
pub mod obj {
    pub const LEN: u32 = 24;
    pub const CAP: u32 = 32;
    pub const DATA: u32 = 40;
    /// Records keep their slots inline, right after the header.
    pub const HEADER: u32 = 48;
    /// Byte of object flags; bit 3 (value 8) means shared between tasks.
    pub const FLAGS: u32 = 11;
    pub const SHARED: i64 = 8;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Terminator {
    Br(BlockId),
    /// Branch on an I8 (nonzero = taken). Used for TLS error-flag checks too.
    BrIf {
        cond: Reg,
        then: BlockId,
        otherwise: BlockId,
    },
    Ret(Option<Reg>),
    Unreachable,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Block {
    pub insts: Vec<Inst>,
    pub term: Terminator,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LirProc {
    pub name: String,
    pub params: Vec<(Reg, LTy)>,
    pub ret: Option<LTy>,
    pub locals: Vec<LTy>,
    pub reg_types: Vec<LTy>,
    /// `blocks[0]` is the entry.
    pub blocks: Vec<Block>,
    pub export: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DataItem {
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GlobalVar {
    pub name: String,
    pub ty: LTy,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LirModule {
    pub name: String,
    pub procs: Vec<LirProc>,
    pub data: Vec<DataItem>,
    pub globals: Vec<GlobalVar>,
    pub layouts: Vec<StructLayout>,
    /// Runtime functions this module calls (name, params, ret), declared as imports.
    pub runtime_imports: Vec<Signature>,
    /// C functions this module calls, with their library stem.
    pub ajnabi_imports: Vec<AjnabiImport>,
    /// Procedures defined in *other* modules of the program that this one calls
    /// (`fn.<name>`, `task.<name>`). Declared as imports; the linker resolves them.
    #[serde(default)]
    pub extern_procs: Vec<Signature>,
    /// Dynamic libraries the linker must reference, as library stems ("m", "c").
    pub needed_libs: Vec<String>,
    /// No module of the program starts tasks, so reference counts can be updated without
    /// atomics and the code generator inlines `Retain` and `Release`.
    #[serde(default)]
    pub single_threaded: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Signature {
    pub name: String,
    pub params: Vec<LTy>,
    pub ret: Option<LTy>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AjnabiImport {
    pub lib: String,
    pub sig: Signature,
}

impl LirModule {
    /// Record `lib` once; the linker maps stems to per-OS file names.
    pub fn need_lib(&mut self, lib: &str) {
        if !self.needed_libs.iter().any(|l| l == lib) {
            self.needed_libs.push(lib.to_string());
        }
    }
}

/// Map a library stem to the file name the OS loader wants.
pub fn library_file(stem: &str, os: &str) -> String {
    match (os, stem) {
        ("linux" | "freebsd", "c") => {
            if os == "linux" {
                "libc.so.6".into()
            } else {
                "libc.so.7".into()
            }
        }
        ("linux", "m") => "libm.so.6".into(),
        ("freebsd", "m") => "libm.so.5".into(),
        ("macos", "c" | "m" | "System") => "/usr/lib/libSystem.B.dylib".into(),
        ("windows", "c" | "m") => "msvcrt.dll".into(),
        ("linux" | "freebsd", s) => format!("lib{s}.so"),
        ("macos", s) => format!("/usr/local/lib/lib{s}.dylib"),
        ("windows", s) => format!("{s}.dll"),
        (_, s) => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn c_layout_matches_c() {
        // struct { u8 a; i64 b; i32 c; }  -> offsets 0, 8, 16; size 24
        let l = StructLayout::c_layout(
            "S",
            &[(LTy::I8, false), (LTy::I64, false), (LTy::I32, false)],
            true,
        );
        assert_eq!(
            l.fields.iter().map(|f| f.offset).collect::<Vec<_>>(),
            vec![0, 8, 16]
        );
        assert_eq!((l.size, l.align), (24, 8));
    }

    #[test]
    fn library_names_per_os() {
        assert_eq!(library_file("m", "linux"), "libm.so.6");
        assert_eq!(library_file("c", "windows"), "msvcrt.dll");
        assert_eq!(
            library_file("sqlite3", "macos"),
            "/usr/local/lib/libsqlite3.dylib"
        );
    }
}
