//! Converts the checked (and plugin-rewritten) typed tree into [`habibi_ir::hir`].
//! This is the bridge between the old tree representation and the Rust-native HIR.
use habibi_ast::{Atom, Kind, Node};
use habibi_ir::hir::*;
use habibi_ir::{SourceMap, Span};

struct Conv<'a> {
    map: &'a mut SourceMap,
}

impl Conv<'_> {
    fn span(&mut self, n: &Node) -> Span {
        match &n.span {
            None => Span::default(),
            Some(s) => {
                let id = match self.map.files.iter().position(|f| *f == s.file) {
                    Some(i) => i as u32,
                    None => self.map.add(&s.file),
                };
                Span {
                    file_id: id,
                    line: s.line,
                    col: s.col,
                    len: 0,
                }
            }
        }
    }

    fn ty(&self, n: &Node) -> Ty {
        let inner = || Box::new(self.ty(n.kid(0)));
        match n.tag() {
            "int" => Ty::Int,
            "float" => Ty::Float,
            "bool" => Ty::Bool,
            "string" => Ty::Str,
            "nil" => Ty::Nil,
            "int32" => Ty::Int32,
            "float32" => Ty::Float32,
            "ptr" => Ty::Ptr,
            "cstr" => Ty::CStr,
            "opt" => Ty::Opt(inner()),
            "list" => Ty::List(inner()),
            "task" => Ty::Task(inner()),
            "map" => Ty::Map(Box::new(self.ty(n.kid(0))), Box::new(self.ty(n.kid(1)))),
            "rec" => Ty::Rec(n.kid(0).text().to_string()),
            _ => Ty::Void,
        }
    }

    fn block(&mut self, n: &Node) -> Vec<Stmt> {
        n.kids().iter().map(|s| self.stmt(s)).collect()
    }

    fn stmt(&mut self, n: &Node) -> Stmt {
        let span = self.span(n);
        let kind = match n.tag() {
            tag @ ("global" | "local") => StmtKind::Let {
                name: n.kid(0).text().to_string(),
                constant: n.kid(1).text() == "const",
                ty: self.ty(n.kid(2)),
                global: tag == "global",
                init: self.expr(n.kid(3)),
            },
            "asgn" => StmtKind::Assign {
                target: self.expr(n.kid(0)),
                op: AssignOp::Set,
                value: self.expr(n.kid(1)),
            },
            "discard" => StmtKind::Expr(self.expr(n.kid(0))),
            "if" => {
                let mut arms = Vec::new();
                let mut otherwise = Vec::new();
                for a in n.kids() {
                    if a.tag() == "else" {
                        otherwise = self.block(a.kid(0));
                    } else {
                        arms.push((self.expr(a.kid(0)), self.block(a.kid(1))));
                    }
                }
                StmtKind::If { arms, otherwise }
            }
            "while" => StmtKind::While {
                cond: self.expr(n.kid(0)),
                body: self.block(n.kid(1)),
            },
            "forrange" => StmtKind::ForRange {
                var: n.kid(0).text().to_string(),
                from: self.expr(n.kid(2)),
                to: self.expr(n.kid(3)),
                body: self.block(n.kid(4)),
            },
            "forin" => StmtKind::ForIn {
                var: n.kid(0).text().to_string(),
                list: self.expr(n.kid(2)),
                body: self.block(n.kid(3)),
            },
            "break" => StmtKind::Break,
            "continue" => StmtKind::Continue,
            "return" => StmtKind::Return(if n.kid(0).is_empty() {
                None
            } else {
                Some(self.expr(n.kid(0)))
            }),
            "bukra" => StmtKind::Bukra(n.kid(0).text().to_string()),
            "raise" => StmtKind::Raise(self.expr(n.kid(0))),
            "try" => {
                let h = n.kid(1);
                let (catch, swallow) = match h.tag() {
                    "catch" => (
                        Some(Catch {
                            var: h.kid(0).text().to_string(),
                            body: self.block(h.kid(1)),
                        }),
                        false,
                    ),
                    "swallow" => (None, true),
                    _ => (None, false),
                };
                StmtKind::Try {
                    body: self.block(n.kid(0)),
                    catch,
                    finally: self.block(n.kid(2)),
                    swallow,
                }
            }
            "stmts" => StmtKind::Scope(self.block(n)),
            other => panic!("to_hir: unexpected statement '{other}'"),
        };
        Stmt { span, kind }
    }

    fn bin(&mut self, op: BinOp, n: &Node) -> ExprKind {
        ExprKind::Binary {
            op,
            lhs: Box::new(self.expr(n.kid(1))),
            rhs: Box::new(self.expr(n.kid(2))),
        }
    }

    fn args(&mut self, n: &Node, from: usize) -> Vec<Expr> {
        n.kids().iter().skip(from).map(|k| self.expr(k)).collect()
    }

    fn expr(&mut self, n: &Node) -> Expr {
        let span = self.span(n);
        let ty = self.ty(n.kid(0));
        let b = |e: Expr| Box::new(e);
        let kind = match n.tag() {
            "int" => ExprKind::Int(n.kid(1).int_value()),
            "flt" => ExprKind::Float(match &n.kid(1).kind {
                Kind::Atom(Atom::Float(f)) => *f,
                Kind::Atom(Atom::Int(i)) => *i as f64,
                _ => 0.0,
            }),
            "str" => ExprKind::Str(n.kid(1).text().to_string()),
            "bool" => ExprKind::Bool(n.kid(1).int_value() != 0),
            "nil" => ExprKind::Nil,
            "sym" => ExprKind::Local(n.kid(1).text().to_string()),
            "gsym" => ExprKind::Global(n.kid(1).text().to_string()),
            "builtin" => ExprKind::Call {
                callee: Callee::Builtin(n.kid(1).text().to_string()),
                args: self.args(n, 2),
            },
            "vipeval" => ExprKind::Call {
                callee: Callee::Builtin("vipeval".into()),
                args: self.args(n, 2),
            },
            "vipdiv" => ExprKind::Call {
                callee: Callee::Builtin("vipdiv".into()),
                args: self.args(n, 1),
            },
            "vipmod" => ExprKind::Call {
                callee: Callee::Builtin("vipmod".into()),
                args: self.args(n, 1),
            },
            "fcall" => ExprKind::Call {
                callee: Callee::Foreign(n.kid(1).text().to_string()),
                args: self.args(n, 2),
            },
            "cstr" => ExprKind::ToCStr(b(self.expr(n.kid(1)))),
            "call" => ExprKind::Call {
                callee: Callee::User(n.kid(1).text().to_string()),
                args: self.args(n, 2),
            },
            "spawn" => ExprKind::Spawn {
                func: n.kid(1).text().to_string(),
                args: self.args(n, 2),
            },
            "await" => ExprKind::Await(b(self.expr(n.kid(1)))),
            "parallel" => ExprKind::Parallel(self.args(n, 1)),
            "new" => ExprKind::New {
                record: match &ty {
                    Ty::Rec(r) => r.clone(),
                    _ => String::new(),
                },
                fields: self.args(n, 1),
            },
            "field" => ExprKind::Field {
                object: b(self.expr(n.kid(1))),
                index: n.kid(2).int_value() as usize,
            },
            "idx" => ExprKind::Index {
                list: b(self.expr(n.kid(1))),
                index: b(self.expr(n.kid(2))),
            },
            "add" => self.bin(BinOp::Add, n),
            "sub" => self.bin(BinOp::Sub, n),
            "mul" => self.bin(BinOp::Mul, n),
            "div" => self.bin(BinOp::Div, n),
            "mod" => self.bin(BinOp::Mod, n),
            "eq" => self.bin(BinOp::Eq, n),
            "neq" => self.bin(BinOp::Ne, n),
            "lt" => self.bin(BinOp::Lt, n),
            "le" => self.bin(BinOp::Le, n),
            "gt" => self.bin(BinOp::Gt, n),
            "ge" => self.bin(BinOp::Ge, n),
            "band" => self.bin(BinOp::BitAnd, n),
            "bor" => self.bin(BinOp::BitOr, n),
            "bxor" => self.bin(BinOp::BitXor, n),
            "shl" => self.bin(BinOp::Shl, n),
            "shr" => self.bin(BinOp::Shr, n),
            "bnot" => ExprKind::Unary {
                op: UnOp::BitNot,
                operand: b(self.expr(n.kid(1))),
            },
            "and" => self.bin(BinOp::And, n),
            "or" => self.bin(BinOp::Or, n),
            "neg" => ExprKind::Unary {
                op: UnOp::Neg,
                operand: b(self.expr(n.kid(1))),
            },
            "not" => ExprKind::Unary {
                op: UnOp::Not,
                operand: b(self.expr(n.kid(1))),
            },
            "conv" => ExprKind::Convert(b(self.expr(n.kid(1)))),
            "tostr" => ExprKind::ToStr(b(self.expr(n.kid(1)))),
            "concat" => ExprKind::Concat(self.args(n, 1)),
            "arr" => ExprKind::List(self.args(n, 1)),
            "maplit" => ExprKind::MapLit(self.args(n, 1)),
            "some" => ExprKind::Some(b(self.expr(n.kid(1)))),
            "unbox" => ExprKind::Unbox(b(self.expr(n.kid(1)))),
            "assert" => ExprKind::Wallah(b(self.expr(n.kid(1)))),
            "wasta" => ExprKind::Wasta(b(self.expr(n.kid(1)))),
            other => panic!("to_hir: unexpected expression '{other}'"),
        };
        Expr { ty, span, kind }
    }
}

/// `tree` is the typed module `(module niyyah comments types procs main [humility])`.
pub fn to_hir(tree: &Node, name: &str, map: &mut SourceMap) -> HirModule {
    to_hir_with(tree, name, map, vec![], false)
}

pub fn to_hir_with(
    tree: &Node,
    name: &str,
    map: &mut SourceMap,
    imports: Vec<Import>,
    library: bool,
) -> HirModule {
    let mut c = Conv { map };
    let comments = tree
        .kid(1)
        .kids()
        .iter()
        .map(|k| Comment {
            text: k.kid(0).text().to_string(),
            span: c.span(k),
        })
        .collect();
    let records = tree
        .kid(2)
        .kids()
        .iter()
        .map(|r| RecordDef {
            name: r.kid(0).text().to_string(),
            fields: r
                .kids()
                .iter()
                .skip(1)
                .map(|f| Field {
                    name: f.kid(0).text().to_string(),
                    ty: c.ty(f.kid(1)),
                })
                .collect(),
            repr_c: false,
            span: c.span(r),
        })
        .collect();
    let funcs = tree
        .kid(3)
        .kids()
        .iter()
        .map(|f| FnDef {
            name: f.kid(0).text().to_string(),
            is_async: f.kid(1).text() == "async",
            params: f
                .kid(2)
                .kids()
                .iter()
                .map(|p| Param {
                    name: p.kid(0).text().to_string(),
                    ty: c.ty(p.kid(1)),
                })
                .collect(),
            ret: c.ty(f.kid(3)),
            body: c.block(f.kid(4)),
            span: c.span(f),
            end_line: f.kid(5).int_value().max(0) as u32,
        })
        .collect();
    let foreign = tree
        .kids()
        .iter()
        .find(|k| k.tag() == "foreign")
        .map(|f| {
            f.kids()
                .iter()
                .map(|d| ForeignFn {
                    lib: d.kid(0).text().to_string(),
                    name: d.kid(1).text().to_string(),
                    params: d
                        .kid(2)
                        .kids()
                        .iter()
                        .enumerate()
                        .map(|(i, t)| Param {
                            name: format!("a{i}"),
                            ty: c.ty(t),
                        })
                        .collect(),
                    ret: c.ty(d.kid(3)),
                    variadic: d.kid(4).tag() == "variadic",
                    span: c.span(d),
                })
                .collect()
        })
        .unwrap_or_default();
    let main = c.block(tree.kid(4).kid(0));
    let humility_ms = tree
        .kids()
        .iter()
        .find(|k| k.tag() == "humility")
        .map_or(0, |k| k.kid(0).int_value() as u32);
    HirModule {
        name: name.to_string(),
        niyyah: tree.kid(0).kid(0).text().to_string(),
        niyyah_span: if tree.kid(0).tag() == "niyyah" {
            Some(c.span(tree.kid(0)))
        } else {
            None
        },
        span: c.span(tree),
        comments,
        records,
        foreign,
        funcs,
        main,
        humility_ms,
        imports,
        library,
    }
}
