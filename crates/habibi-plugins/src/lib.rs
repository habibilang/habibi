//! Compiler plugins. A plugin is a pass over the typed [`HirModule`]: it may
//! rewrite the module and report [`Diagnostic`]s.
//!
//! Two ways to write one:
//! * **In Rust**: implement [`Plugin`] (see `examples/count_calls.rs`) and add it
//!   to a [`Pipeline`].
//! * **In any language**: an executable that speaks the JSON protocol in
//!   [`habibi_ir::plugin`] (see `examples/plugins/` and `docs/PLUGINS.md`),
//!   run with `habibi build --plugin ./my-plugin`.
//!
//! The built-ins (NiyyahValidator, WastaPass, HaramPolice, NazarShield) are
//! ordinary plugins written against the same API.
mod external;

pub use external::run_external;
use habibi_ir::{
    diag::{Diagnostic, Level},
    hir::*,
    visit::*,
    Span,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Treat unused global variables and unguarded C calls as `HaramError`.
    pub strict_fiqh: bool,
}

pub trait Plugin {
    fn name(&self) -> &str;
    fn run(&self, module: &mut HirModule, diags: &mut Vec<Diagnostic>);
}

/// An ordered list of plugins.
#[derive(Default)]
pub struct Pipeline {
    passes: Vec<Box<dyn Plugin>>,
}

impl Pipeline {
    pub fn new() -> Self {
        Pipeline::default()
    }
    /// NiyyahValidator, WastaPass, HaramPolice, NazarShield.
    pub fn builtin(opts: &Options) -> Self {
        Pipeline::new()
            .with(NiyyahValidator)
            .with(WastaPass)
            .with(HaramPolice {
                strict: opts.strict_fiqh,
            })
            .with(NazarShield)
    }
    pub fn with(mut self, p: impl Plugin + 'static) -> Self {
        self.passes.push(Box::new(p));
        self
    }
    pub fn names(&self) -> Vec<&str> {
        self.passes.iter().map(|p| p.name()).collect()
    }
    pub fn run(&self, module: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        for p in &self.passes {
            p.run(module, diags);
        }
    }
}

/// Rejects files without `Niyyah: "..."`.
pub struct NiyyahValidator;

impl Plugin for NiyyahValidator {
    fn name(&self) -> &str {
        "NiyyahValidator"
    }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        match m.niyyah_span {
            None => diags.push(Diagnostic::new(
                Level::Wajib,
                m.span,
                "Missing `Niyyah: \"...\"` at the top. Actions are judged by intentions, and so are builds",
            )),
            Some(sp) if m.niyyah.trim().is_empty() => {
                diags.push(Diagnostic::new(Level::Wajib, sp, "Your Niyyah is empty. Mean something habibi"))
            }
            _ => {}
        }
    }
}

/// Under `withWasta`, division, modulo and `eval` become their `vip*` forms,
/// which skip the checks HaramPolice would otherwise enforce.
pub struct WastaPass;

struct Vip<'a> {
    covered: u32,
    diags: &'a mut Vec<Diagnostic>,
}

impl VisitorMut for Vip<'_> {
    fn stmt(&mut self, s: &mut Stmt) {
        if matches!(s.kind, StmtKind::Wasta(_)) {
            self.announce(s.span);
            self.covered += 1;
            walk_stmt_mut(self, s);
            self.covered -= 1;
        } else {
            walk_stmt_mut(self, s);
        }
    }
    fn expr(&mut self, e: &mut Expr) {
        let wasta = matches!(e.kind, ExprKind::Wasta(_));
        if wasta {
            self.announce(e.span);
            self.covered += 1;
        }
        walk_expr_mut(self, e);
        if self.covered > 0 {
            let vip = |name: &str, args: Vec<Expr>| ExprKind::Call {
                callee: Callee::Builtin(name.into()),
                args,
            };
            let kind = std::mem::replace(&mut e.kind, ExprKind::Nil);
            e.kind = match kind {
                ExprKind::Binary {
                    op: BinOp::Div,
                    lhs,
                    rhs,
                } => vip("vipdiv", vec![*lhs, *rhs]),
                ExprKind::Binary {
                    op: BinOp::Mod,
                    lhs,
                    rhs,
                } => vip("vipmod", vec![*lhs, *rhs]),
                ExprKind::Call {
                    callee: Callee::Builtin(n),
                    args,
                } if n == "eval" => vip("vipeval", args),
                other => other,
            };
        }
        if wasta {
            self.covered -= 1;
        }
    }
}

impl Vip<'_> {
    fn announce(&mut self, span: Span) {
        self.diags.push(
            Diagnostic::new(
                Level::Makruh,
                span,
                "Illegal operation detected... oh, you know the CEO? Say less habibi, looking the other way.",
            )
            .label("🕶️ WASTA ACTIVATED"),
        );
    }
}

impl Plugin for WastaPass {
    fn name(&self) -> &str {
        "WastaPass"
    }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        walk_module_mut(&mut Vip { covered: 0, diags }, m);
    }
}

/// The Fiqh linter.
pub struct HaramPolice {
    pub strict: bool,
}

#[derive(Clone, Copy)]
enum Const {
    I(i64),
    F(f64),
}

fn fold(e: &Expr, consts: &HashMap<String, Const>, depth: u8) -> Option<Const> {
    use Const::*;
    if depth > 64 {
        return None;
    }
    let sub = |x: &Expr| fold(x, consts, depth + 1);
    match &e.kind {
        ExprKind::Int(i) => Some(I(*i)),
        ExprKind::Float(f) => Some(F(*f)),
        ExprKind::Local(n) | ExprKind::Global(n) => consts.get(n).copied(),
        ExprKind::Convert(x) => match sub(x)? {
            I(i) => Some(F(i as f64)),
            f => Some(f),
        },
        ExprKind::Unary {
            op: UnOp::Neg,
            operand,
        } => match sub(operand)? {
            I(i) => i.checked_neg().map(I),
            F(f) => Some(F(-f)),
        },
        ExprKind::Binary {
            op: op @ (BinOp::Add | BinOp::Sub | BinOp::Mul),
            lhs,
            rhs,
        } => match (sub(lhs)?, sub(rhs)?) {
            (I(a), I(b)) => match op {
                BinOp::Add => a.checked_add(b),
                BinOp::Sub => a.checked_sub(b),
                _ => a.checked_mul(b),
            }
            .map(I),
            (F(a), F(b)) => Some(F(match op {
                BinOp::Add => a + b,
                BinOp::Sub => a - b,
                _ => a * b,
            })),
            _ => None,
        },
        _ => None,
    }
}

fn short(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

#[derive(Default)]
struct Facts {
    consts: HashMap<String, Const>,
    reads: HashSet<String>,
    assigned: HashSet<String>,
    lets: Vec<(Span, String, bool, bool)>, // span, name, constant, global
    divs: Vec<Span>,
    evals: Vec<Span>,
    bukras: Vec<(Span, String)>,
    ffi: Vec<(Span, String)>, // unguarded C calls
    guard: u32,
}

impl Visitor for Facts {
    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Let {
                name,
                constant,
                global,
                init,
                ..
            } => {
                if *constant {
                    if let Some(c) = fold(init, &self.consts, 0) {
                        self.consts.insert(name.clone(), c);
                    }
                }
                self.lets.push((s.span, name.clone(), *constant, *global));
            }
            StmtKind::Assign { target, value, .. } => {
                if let ExprKind::Local(n) | ExprKind::Global(n) = &target.kind {
                    self.assigned.insert(n.clone());
                    self.expr(value); // the target itself is a write, not a read
                    return;
                }
            }
            StmtKind::Bukra(text) => self.bukras.push((s.span, text.clone())),
            StmtKind::Try {
                body,
                catch,
                finally,
                ..
            } => {
                // Only the body of a try is protected, not its handler.
                self.guard += 1;
                walk_block(self, body);
                self.guard -= 1;
                if let Some(c) = catch {
                    walk_block(self, &c.body);
                }
                walk_block(self, finally);
                return;
            }
            StmtKind::Wasta(b) => {
                self.guard += 1;
                walk_block(self, b);
                self.guard -= 1;
                return;
            }
            _ => {}
        }
        walk_stmt(self, s);
    }
    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Local(n) | ExprKind::Global(n) => {
                self.reads.insert(n.clone());
            }
            ExprKind::Binary {
                op: BinOp::Div | BinOp::Mod,
                rhs,
                ..
            } => {
                if matches!(
                    fold(rhs, &self.consts, 0),
                    Some(Const::I(0)) | Some(Const::F(0.0))
                ) {
                    self.divs.push(e.span);
                }
            }
            ExprKind::Call {
                callee: Callee::Builtin(n),
                ..
            } if n == "eval" => self.evals.push(e.span),
            ExprKind::Call {
                callee: Callee::Foreign(n),
                ..
            } if self.guard == 0 => self.ffi.push((e.span, n.clone())),
            ExprKind::Wasta(_) => {
                self.guard += 1;
                walk_expr(self, e);
                self.guard -= 1;
                return;
            }
            _ => {}
        }
        walk_expr(self, e);
    }
}

fn blocks(s: &Stmt) -> Vec<&[Stmt]> {
    match &s.kind {
        StmtKind::If { arms, otherwise } => arms
            .iter()
            .map(|(_, b)| b.as_slice())
            .chain([otherwise.as_slice()])
            .collect(),
        StmtKind::While { body, .. }
        | StmtKind::ForRange { body, .. }
        | StmtKind::ForIn { body, .. }
        | StmtKind::Repeat { body, .. }
        | StmtKind::Wasta(body)
        | StmtKind::Scope(body) => vec![body],
        StmtKind::Try {
            body,
            catch,
            finally,
            ..
        } => {
            let mut v = vec![body.as_slice()];
            if let Some(c) = catch {
                v.push(&c.body);
            }
            v.push(finally);
            v
        }
        _ => vec![],
    }
}

fn nesting(b: &[Stmt], depth: u32, diags: &mut Vec<Diagnostic>) {
    for s in b {
        let mut d = depth;
        if matches!(s.kind, StmtKind::If { .. }) {
            d += 1;
            if d == 3 {
                diags.push(Diagnostic::new(
                    Level::Makruh,
                    s.span,
                    "CheckHabibi nested 3 levels deep. Look at this pyramid of sin",
                ));
            }
        }
        for inner in blocks(s) {
            nesting(inner, d, diags);
        }
    }
}

impl Plugin for HaramPolice {
    fn name(&self) -> &str {
        "HaramPolice"
    }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        let mut f = Facts::default();
        walk_module(&mut f, m);
        for (span, name) in &f.ffi {
            let level = if self.strict {
                Level::Haram
            } else {
                Level::Makruh
            };
            diags.push(Diagnostic::new(
                level,
                *span,
                format!("Calling C function '{name}' with no Inshallah or withWasta. C does not say Bismillah before it crashes"),
            ));
        }
        for span in &f.divs {
            diags.push(Diagnostic::new(
                Level::Haram,
                *span,
                "Dividing by zero. Only `withWasta` can save you now",
            ));
        }
        for (span, text) in &f.bukras {
            diags.push(Diagnostic::new(
                Level::Makruh,
                *span,
                format!("Bukra: \"{text}\". We both know bukra means never"),
            ));
        }
        for span in &f.evals {
            diags.push(Diagnostic::new(
                Level::Haram,
                *span,
                "Calling eval? In THIS economy? Get Wasta or get out",
            ));
        }
        for (span, sym, constant, global) in &f.lets {
            let name = short(sym);
            if !f.reads.contains(sym) && !name.starts_with('_') {
                let level = if *global && self.strict {
                    Level::Haram
                } else {
                    Level::Makruh
                };
                let what = if *global {
                    "left naked in global scope"
                } else {
                    "declared and ignored"
                };
                diags.push(Diagnostic::new(
                    level,
                    *span,
                    format!("Unused variable '{name}' {what}. Cover it or delete it"),
                ));
            } else if !*constant && !f.assigned.contains(sym) {
                diags.push(Diagnostic::new(
                    Level::Sunnah,
                    *span,
                    format!("'{name}' never changes. `wallah {name}` would be more honest"),
                ));
            }
        }
        for func in &m.funcs {
            let lines = func.end_line.saturating_sub(func.span.line) + 1;
            if lines > 80 {
                diags.push(Diagnostic::new(
                    Level::Makruh,
                    func.span,
                    format!("'{}' is {lines} lines long. Even Friday sermon is shorter than this function", short(&func.name)),
                ));
            }
            nesting(&func.body, 0, diags);
        }
        nesting(&m.main, 0, diags);
        for c in &m.comments {
            if c.text.starts_with("TODO") {
                diags.push(Diagnostic::new(
                    Level::Makruh,
                    c.span,
                    "// TODO? Stop lying, you are never fixing this",
                ));
            }
        }
    }
}

/// Anti-jinx: bragging comments earn a warning and a startup humility pause.
pub struct NazarShield;

const BRAGS: &[&str] = &[
    "bug free",
    "bug-free",
    "bugfree",
    "never crashes",
    "never fails",
    "100% works",
    "cannot fail",
    "works perfectly",
];

impl Plugin for NazarShield {
    fn name(&self) -> &str {
        "NazarShield"
    }
    fn run(&self, m: &mut HirModule, diags: &mut Vec<Diagnostic>) {
        let mut jinxed = false;
        for c in &m.comments {
            let text = c.text.to_lowercase();
            if let Some(b) = BRAGS.iter().find(|b| text.contains(**b)) {
                jinxed = true;
                diags.push(
                    Diagnostic::new(
                        Level::Makruh,
                        c.span,
                        format!("\"{b}\"?! Say Mashallah! Injecting a 500ms humility pause"),
                    )
                    .label("🧿 NAZAR DETECTED"),
                );
            }
        }
        if jinxed {
            m.humility_ms = m.humility_ms.max(500);
        }
    }
}
