//! High-level IR: typed, still structured.
use crate::Span;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Source-level types, including the C-ABI boundary types.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum Ty {
    Int,     // i64
    Int32,   // i32, C only
    Float,   // f64
    Float32, // f32, C only
    Bool,    // u8 at the C boundary
    Str,
    CStr, // *const c_char, C only
    Ptr,  // *mut u8, C only
    Void,
    /// The type of `NothingHabibi` itself.
    Nil,
    Opt(Box<Ty>),
    List(Box<Ty>),
    /// `{key: value}`; keys are `Int` or `Str`.
    Map(Box<Ty>, Box<Ty>),
    Task(Box<Ty>),
    Rec(String),
}

impl Ty {
    /// Reference counted by the runtime (Zakat).
    pub fn managed(&self) -> bool {
        matches!(
            self,
            Ty::Str | Ty::Nil | Ty::Opt(_) | Ty::List(_) | Ty::Map(..) | Ty::Task(_) | Ty::Rec(_)
        )
    }
    /// Allowed in an `AjnabiFn` signature (records only when `repr_c`, checked by sem).
    pub fn c_abi(&self) -> bool {
        matches!(
            self,
            Ty::Int
                | Ty::Int32
                | Ty::Float
                | Ty::Float32
                | Ty::Bool
                | Ty::CStr
                | Ty::Ptr
                | Ty::Void
                | Ty::Rec(_)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HirModule {
    pub name: String,
    pub niyyah: String,
    /// Where `Niyyah: "..."` was written; `None` when the file has no Niyyah.
    pub niyyah_span: Option<Span>,
    pub span: Span,
    /// Comments kept for HaramPolice and NazarShield.
    pub comments: Vec<Comment>,
    pub records: Vec<RecordDef>,
    pub foreign: Vec<ForeignFn>,
    pub funcs: Vec<FnDef>,
    pub main: Vec<Stmt>,
    /// Set by NazarShield: milliseconds of humility to sleep before main.
    pub humility_ms: u32,
    /// Modules this one imports (all of them, transitively), with their interfaces.
    /// Because only interfaces appear here, editing a function body in a library
    /// leaves this module's HIR, and so its cached object, unchanged.
    #[serde(default)]
    pub imports: Vec<Import>,
    /// A library file: declarations only, no `Bismillah` block, no `main`.
    #[serde(default)]
    pub library: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Comment {
    pub text: String,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Field {
    pub name: String,
    pub ty: Ty,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecordDef {
    pub name: String,
    pub fields: Vec<Field>,
    /// `#[repr(C)]`: laid out like a C struct and allowed across the FFI boundary.
    pub repr_c: bool,
    pub span: Span,
}

/// An imported module as the importer sees it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Import {
    /// The imported module's name (its file name without the extension).
    pub path: String,
    pub interface: Interface,
}

/// `AjnabiFn("m") cos(x: float) -> float`
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ForeignFn {
    /// Library stem as written: "m", "c", "sqlite3".
    pub lib: String,
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Ty,
    /// Declared with `...`: calls may pass extra arguments after `params`.
    #[serde(default)]
    pub variadic: bool,
    pub span: Span,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Param {
    pub name: String,
    pub ty: Ty,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FnDef {
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Ty,
    pub is_async: bool,
    pub body: Vec<Stmt>,
    pub span: Span,
    /// Line of the closing brace (for length lints).
    pub end_line: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Stmt {
    pub span: Span,
    pub kind: StmtKind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum StmtKind {
    Let {
        name: String,
        ty: Ty,
        constant: bool,
        global: bool,
        init: Expr,
    },
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    If {
        arms: Vec<(Expr, Vec<Stmt>)>,
        otherwise: Vec<Stmt>,
    },
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    ForRange {
        var: String,
        from: Expr,
        to: Expr,
        body: Vec<Stmt>,
    },
    ForIn {
        var: String,
        list: Expr,
        body: Vec<Stmt>,
    },
    Repeat {
        count: Expr,
        body: Vec<Stmt>,
    },
    Break,
    Continue,
    Return(Option<Expr>),
    /// `YaAllah(msg)`
    Raise(Expr),
    /// `Inshallah {} Astaghfirullah (e) {} Alhamdulillah {}`; `swallow` is `NoProblemHabibi`.
    Try {
        body: Vec<Stmt>,
        catch: Option<Catch>,
        finally: Vec<Stmt>,
        swallow: bool,
    },
    /// `withWasta { }`
    Wasta(Vec<Stmt>),
    Scope(Vec<Stmt>),
    Expr(Expr),
    /// `Bukra "later"`
    Bukra(String),
    /// `TrustButVerify(cond, why)`
    Assert {
        cond: Expr,
        why: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Catch {
    pub var: String,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    /// Arithmetic (sign-preserving) shift right.
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum UnOp {
    Neg,
    Not,
    /// Bitwise complement of an int.
    BitNot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Expr {
    pub ty: Ty,
    pub span: Span,
    pub kind: ExprKind,
}

/// What a call resolves to. Decided by `habibi-sem`, so later stages never guess.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum Callee {
    User(String),
    Builtin(String),
    /// C ABI function from `AjnabiFn`; the name is the C symbol.
    Foreign(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Nil,
    Local(String),
    Global(String),
    Call {
        callee: Callee,
        args: Vec<Expr>,
    },
    /// Calling a `Sabr` function: starts a thread, gives a task.
    Spawn {
        func: String,
        args: Vec<Expr>,
    },
    Await(Box<Expr>),
    /// `YallaYalla([...])`: run all, gather results.
    Parallel(Vec<Expr>),
    New {
        record: String,
        fields: Vec<Expr>,
    },
    Field {
        object: Box<Expr>,
        index: usize,
    },
    Index {
        list: Box<Expr>,
        index: Box<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Unary {
        op: UnOp,
        operand: Box<Expr>,
    },
    Convert(Box<Expr>),
    ToStr(Box<Expr>),
    /// Habibi string to a NUL-terminated C string that lives for the enclosing call.
    ToCStr(Box<Expr>),
    Concat(Vec<Expr>),
    List(Vec<Expr>),
    /// A map literal: entries are stored flat, key then value, key then value, ...
    MapLit(Vec<Expr>),
    Some(Box<Expr>),
    /// `?T` known to be non-empty at this point.
    Unbox(Box<Expr>),
    /// `x wallah`: crash with a KaffarahError if empty.
    Wallah(Box<Expr>),
    Wasta(Box<Expr>),
}

impl Expr {
    pub fn new(ty: Ty, span: Span, kind: ExprKind) -> Self {
        Expr { ty, span, kind }
    }
}

impl HirModule {
    /// What importers depend on: names and signatures only, never bodies.
    pub fn interface(&self) -> Interface {
        Interface {
            name: self.name.clone(),
            records: self
                .records
                .iter()
                .map(|r| (r.name.clone(), r.fields.clone(), r.repr_c))
                .collect(),
            funcs: self
                .funcs
                .iter()
                .map(|f| (f.name.clone(), f.params.clone(), f.ret.clone(), f.is_async))
                .collect(),
            foreign: self
                .foreign
                .iter()
                .map(|f| {
                    (
                        f.lib.clone(),
                        f.name.clone(),
                        f.params.clone(),
                        f.ret.clone(),
                    )
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Interface {
    pub name: String,
    pub records: Vec<(String, Vec<Field>, bool)>,
    pub funcs: Vec<(String, Vec<Param>, Ty, bool)>,
    pub foreign: Vec<(String, String, Vec<Param>, Ty)>,
}
