//! A complete (small) custom backend: HIR JSON in, Python 3 out.
//!
//!     habibi check prog.habibi --emit-ir          # writes prog.hir.json
//!     cargo run -p habibi-ir --example hir_to_python -- prog.hir.json > prog.py
//!     python3 prog.py
//!
//! It handles ints, floats, bools, strings, lists, functions, control flow,
//! try/catch and the common builtins. Records, tasks and C calls are refused
//! with a clear message: that is how a real backend states what it supports.
//! See docs/HIR.md, "Writing a backend".
use habibi_ir::hir::*;
use std::collections::BTreeSet;
use std::fmt::Write;

struct Py {
    out: String,
    globals: BTreeSet<String>,
}

type R<T> = Result<T, String>;

fn ident(name: &str) -> String {
    format!("v_{}", name.replace('.', "_"))
}

impl Py {
    fn line(&mut self, depth: usize, text: &str) {
        let _ = writeln!(self.out, "{}{}", "    ".repeat(depth), text);
    }

    fn block(&mut self, b: &[Stmt], depth: usize) -> R<()> {
        if b.is_empty() {
            self.line(depth, "pass");
        }
        for s in b {
            self.stmt(s, depth)?;
        }
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt, d: usize) -> R<()> {
        match &s.kind {
            StmtKind::Let {
                name, global, init, ..
            } => {
                if *global {
                    self.globals.insert(ident(name));
                }
                let v = self.expr(init)?;
                self.line(d, &format!("{} = {v}", ident(name)));
            }
            StmtKind::Assign { target, op, value } => {
                let sym = match op {
                    AssignOp::Set => "=",
                    AssignOp::Add => "+=",
                    AssignOp::Sub => "-=",
                    AssignOp::Mul => "*=",
                    AssignOp::Div => "/=",
                    AssignOp::Mod => "%=",
                };
                let (t, v) = (self.expr(target)?, self.expr(value)?);
                self.line(d, &format!("{t} {sym} {v}"));
            }
            StmtKind::If { arms, otherwise } => {
                for (i, (c, b)) in arms.iter().enumerate() {
                    let c = self.expr(c)?;
                    self.line(d, &format!("{} {c}:", if i == 0 { "if" } else { "elif" }));
                    self.block(b, d + 1)?;
                }
                if !otherwise.is_empty() {
                    self.line(d, "else:");
                    self.block(otherwise, d + 1)?;
                }
            }
            StmtKind::While { cond, body } => {
                let c = self.expr(cond)?;
                self.line(d, &format!("while {c}:"));
                self.block(body, d + 1)?;
            }
            // Half-open: `from` up to but not including `to`.
            StmtKind::ForRange {
                var,
                from,
                to,
                body,
            } => {
                let (a, b) = (self.expr(from)?, self.expr(to)?);
                self.line(d, &format!("for {} in range({a}, {b}):", ident(var)));
                self.block(body, d + 1)?;
            }
            StmtKind::ForIn { var, list, body } => {
                let l = self.expr(list)?;
                self.line(d, &format!("for {} in {l}:", ident(var)));
                self.block(body, d + 1)?;
            }
            StmtKind::Repeat { count, body } => {
                let c = self.expr(count)?;
                self.line(d, &format!("for _ in range({c}):"));
                self.block(body, d + 1)?;
            }
            StmtKind::Break => self.line(d, "break"),
            StmtKind::Continue => self.line(d, "continue"),
            StmtKind::Return(None) => self.line(d, "return"),
            StmtKind::Return(Some(e)) => {
                let v = self.expr(e)?;
                self.line(d, &format!("return {v}"));
            }
            StmtKind::Raise(e) => {
                let v = self.expr(e)?;
                self.line(d, &format!("raise RuntimeError({v})"));
            }
            StmtKind::Try {
                body,
                catch,
                finally,
                swallow,
            } => {
                self.line(d, "try:");
                self.block(body, d + 1)?;
                match (catch, swallow) {
                    (Some(c), _) => {
                        self.line(d, &format!("except RuntimeError as _e:"));
                        self.line(d + 1, &format!("{} = str(_e)", ident(&c.var)));
                        self.block(&c.body, d + 1)?;
                    }
                    (None, true) => {
                        self.line(d, "except RuntimeError:");
                        self.line(d + 1, "pass");
                    }
                    (None, false) => {}
                }
                if !finally.is_empty() {
                    self.line(d, "finally:");
                    self.block(finally, d + 1)?;
                }
            }
            StmtKind::Wasta(b) | StmtKind::Scope(b) => {
                self.line(d, "if True:");
                self.block(b, d + 1)?;
            }
            StmtKind::Expr(e) => {
                let v = self.expr(e)?;
                self.line(d, &v);
            }
            StmtKind::Bukra(_) => self.line(d, "pass  # bukra: never"),
            StmtKind::Assert { cond, why } => {
                let c = self.expr(cond)?;
                self.line(d, &format!("assert {c}, {why:?}"));
            }
        }
        Ok(())
    }

    fn expr(&mut self, e: &Expr) -> R<String> {
        let list = |me: &mut Py, xs: &[Expr]| xs.iter().map(|x| me.expr(x)).collect::<R<Vec<_>>>();
        Ok(match &e.kind {
            ExprKind::Int(i) => i.to_string(),
            ExprKind::Float(f) => format!("{f:?}"),
            ExprKind::Bool(b) => if *b { "True" } else { "False" }.into(),
            ExprKind::Str(s) => format!("{s:?}"),
            ExprKind::Nil => "None".into(),
            ExprKind::Local(n) | ExprKind::Global(n) => ident(n),
            ExprKind::Call {
                callee: Callee::User(f),
                args,
            } => format!("{}({})", ident(f), list(self, args)?.join(", ")),
            ExprKind::Call {
                callee: Callee::Builtin(b),
                args,
            } => {
                let a = list(self, args)?;
                match (b.as_str(), a.as_slice()) {
                    ("YallaSay", [x]) => format!("print({x})"),
                    ("len", [x]) => format!("len({x})"),
                    ("shout", [x]) => format!("{x}.upper()"),
                    ("whisper", [x]) => format!("{x}.lower()"),
                    ("toInt", [x]) => format!("int({x})"),
                    ("echo", [x, n]) => format!("({x} * {n})"),
                    ("has", [x, s]) => format!("({s} in {x})"),
                    ("push", [l, x]) => format!("{l}.append({x})"),
                    ("slice", [x, a, b]) => format!("{x}[{a}:{b}]"),
                    ("join", [l, sep]) => format!("{sep}.join({l})"),
                    ("split", [x, sep]) => format!("{x}.split({sep})"),
                    ("vipdiv", [a, b]) => format!("({a} // {b} if {b} else 0)"),
                    ("vipmod", [a, b]) => format!("({a} % {b} if {b} else 0)"),
                    ("TrustButVerify", [c, m]) => format!("(lambda c, m: None if c else (_ for _ in ()).throw(AssertionError(m)))({c}, {m})"),
                    _ => return Err(format!("builtin '{b}' is not supported by this backend (line {})", e.span.line)),
                }
            }
            ExprKind::Binary { op, lhs, rhs } => {
                let (l, r) = (self.expr(lhs)?, self.expr(rhs)?);
                let (sym, int_div) = match op {
                    BinOp::Add => ("+", false),
                    BinOp::Sub => ("-", false),
                    BinOp::Mul => ("*", false),
                    BinOp::Div => ("/", e.ty == Ty::Int),
                    BinOp::Mod => ("%", false),
                    BinOp::BitAnd => ("&", false),
                    BinOp::BitOr => ("|", false),
                    BinOp::BitXor => ("^", false),
                    BinOp::Shl => ("<<", false),
                    BinOp::Shr => (">>", false),
                    BinOp::Eq => ("==", false),
                    BinOp::Ne => ("!=", false),
                    BinOp::Lt => ("<", false),
                    BinOp::Le => ("<=", false),
                    BinOp::Gt => (">", false),
                    BinOp::Ge => (">=", false),
                    BinOp::And => ("and", false),
                    BinOp::Or => ("or", false),
                };
                // Habibi integer division truncates toward zero, like C.
                if int_div {
                    format!("int({l} / {r})")
                } else {
                    format!("({l} {sym} {r})")
                }
            }
            ExprKind::Unary { op, operand } => {
                let o = self.expr(operand)?;
                match op {
                    UnOp::Neg => format!("(-{o})"),
                    UnOp::Not => format!("(not {o})"),
                    UnOp::BitNot => format!("(~{o})"),
                }
            }
            ExprKind::Convert(x) => format!("float({})", self.expr(x)?),
            ExprKind::ToStr(x) => match x.ty {
                Ty::Bool => format!("('Halal' if {} else 'Haram')", self.expr(x)?),
                _ => format!("str({})", self.expr(x)?),
            },
            ExprKind::Concat(xs) => format!("({})", list(self, xs)?.join(" + ")),
            ExprKind::List(xs) => format!("[{}]", list(self, xs)?.join(", ")),
            ExprKind::MapLit(xs) => {
                let parts = list(self, xs)?;
                let pairs: Vec<String> = parts
                    .chunks(2)
                    .map(|c| format!("{}: {}", c[0], c[1]))
                    .collect();
                format!("{{{}}}", pairs.join(", "))
            }
            ExprKind::Index { list: l, index } => {
                format!("{}[{}]", self.expr(l)?, self.expr(index)?)
            }
            ExprKind::Some(x) | ExprKind::Unbox(x) | ExprKind::Wallah(x) | ExprKind::Wasta(x) => {
                self.expr(x)?
            }
            other => {
                let name = format!("{other:?}");
                let name = name
                    .split(|c: char| !c.is_alphanumeric())
                    .next()
                    .unwrap_or("?");
                return Err(format!(
                    "{name} is not supported by this backend (line {})",
                    e.span.line
                ));
            }
        })
    }
}

fn main() {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        eprintln!("usage: hir_to_python <file.hir.json>");
        std::process::exit(2)
    });
    let module: HirModule =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("cannot read input"))
            .expect("not a HIR module");
    let mut py = Py {
        out: String::new(),
        globals: BTreeSet::new(),
    };
    let result = (|| -> R<()> {
        for f in &module.funcs {
            if f.is_async {
                return Err(format!(
                    "async function '{}': tasks are not supported by this backend",
                    f.name
                ));
            }
            let params = f
                .params
                .iter()
                .map(|p| ident(&p.name))
                .collect::<Vec<_>>()
                .join(", ");
            let mut body = Py {
                out: String::new(),
                globals: BTreeSet::new(),
            };
            body.block(&f.body, 1)?;
            py.globals.extend(body.globals.iter().cloned());
            py.line(0, &format!("def {}({params}):", ident(&f.name)));
            py.out.push_str("    #GLOBALS\n");
            py.out.push_str(&body.out);
        }
        let mut main = Py {
            out: String::new(),
            globals: BTreeSet::new(),
        };
        main.block(&module.main, 1)?;
        py.globals.extend(main.globals.iter().cloned());
        py.line(0, "def main():");
        py.out.push_str("    #GLOBALS\n");
        py.out.push_str(&main.out);
        py.line(0, "main()");
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("hir_to_python: {e}");
        std::process::exit(1);
    }
    let decl = if py.globals.is_empty() {
        "    pass".to_string()
    } else {
        format!(
            "    global {}",
            py.globals.iter().cloned().collect::<Vec<_>>().join(", ")
        )
    };
    println!("# generated from Niyyah: {}", module.niyyah);
    print!("{}", py.out.replace("    #GLOBALS", &decl));
}
