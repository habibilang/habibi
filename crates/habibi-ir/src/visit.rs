//! Tree walkers for the HIR. Implement [`Visitor`] (read-only) or
//! [`VisitorMut`] (rewriting), override the hooks you care about, and call
//! the matching `walk_*` function to keep descending.
//!
//! ```
//! use habibi_ir::{hir::*, visit::*};
//! struct CountCalls(usize);
//! impl Visitor for CountCalls {
//!     fn expr(&mut self, e: &Expr) {
//!         if matches!(e.kind, ExprKind::Call { .. }) { self.0 += 1; }
//!         walk_expr(self, e); // keep going into the arguments
//!     }
//! }
//! ```
use crate::hir::*;

pub trait Visitor: Sized {
    fn stmt(&mut self, s: &Stmt) {
        walk_stmt(self, s)
    }
    fn expr(&mut self, e: &Expr) {
        walk_expr(self, e)
    }
}

/// Does this module start tasks (`Sabr`/`YallaYalla`, `Parallel`)? If no module does, a program
/// is single-threaded and the compiler may skip every lock.
pub fn uses_tasks(m: &HirModule) -> bool {
    struct Find(bool);
    impl Visitor for Find {
        fn expr(&mut self, e: &Expr) {
            if matches!(
                e.kind,
                ExprKind::Spawn { .. } | ExprKind::Parallel(_) | ExprKind::Await(_)
            ) {
                self.0 = true;
            }
            walk_expr(self, e);
        }
    }
    let mut f = Find(false);
    walk_module(&mut f, m);
    f.0
}

pub trait VisitorMut: Sized {
    fn stmt(&mut self, s: &mut Stmt) {
        walk_stmt_mut(self, s)
    }
    fn expr(&mut self, e: &mut Expr) {
        walk_expr_mut(self, e)
    }
}

/// Visit every function body and the main block of a module.
pub fn walk_module<V: Visitor>(v: &mut V, m: &HirModule) {
    for f in &m.funcs {
        walk_block(v, &f.body);
    }
    walk_block(v, &m.main);
}

pub fn walk_module_mut<V: VisitorMut>(v: &mut V, m: &mut HirModule) {
    for f in &mut m.funcs {
        walk_block_mut(v, &mut f.body);
    }
    walk_block_mut(v, &mut m.main);
}

pub fn walk_block<V: Visitor>(v: &mut V, b: &[Stmt]) {
    for s in b {
        v.stmt(s);
    }
}

pub fn walk_block_mut<V: VisitorMut>(v: &mut V, b: &mut [Stmt]) {
    for s in b {
        v.stmt(s);
    }
}

pub fn walk_stmt<V: Visitor>(v: &mut V, s: &Stmt) {
    match &s.kind {
        StmtKind::Let { init, .. } => v.expr(init),
        StmtKind::Assign { target, value, .. } => {
            v.expr(target);
            v.expr(value);
        }
        StmtKind::If { arms, otherwise } => {
            for (c, b) in arms {
                v.expr(c);
                walk_block(v, b);
            }
            walk_block(v, otherwise);
        }
        StmtKind::While { cond, body } => {
            v.expr(cond);
            walk_block(v, body);
        }
        StmtKind::ForRange { from, to, body, .. } => {
            v.expr(from);
            v.expr(to);
            walk_block(v, body);
        }
        StmtKind::ForIn { list, body, .. } => {
            v.expr(list);
            walk_block(v, body);
        }
        StmtKind::Repeat { count, body } => {
            v.expr(count);
            walk_block(v, body);
        }
        StmtKind::Return(e) => {
            if let Some(e) = e {
                v.expr(e)
            }
        }
        StmtKind::Raise(e) | StmtKind::Expr(e) => v.expr(e),
        StmtKind::Try {
            body,
            catch,
            finally,
            ..
        } => {
            walk_block(v, body);
            if let Some(c) = catch {
                walk_block(v, &c.body);
            }
            walk_block(v, finally);
        }
        StmtKind::Wasta(b) | StmtKind::Scope(b) => walk_block(v, b),
        StmtKind::Assert { cond, .. } => v.expr(cond),
        StmtKind::Break | StmtKind::Continue | StmtKind::Bukra(_) => {}
    }
}

pub fn walk_stmt_mut<V: VisitorMut>(v: &mut V, s: &mut Stmt) {
    match &mut s.kind {
        StmtKind::Let { init, .. } => v.expr(init),
        StmtKind::Assign { target, value, .. } => {
            v.expr(target);
            v.expr(value);
        }
        StmtKind::If { arms, otherwise } => {
            for (c, b) in arms {
                v.expr(c);
                walk_block_mut(v, b);
            }
            walk_block_mut(v, otherwise);
        }
        StmtKind::While { cond, body } => {
            v.expr(cond);
            walk_block_mut(v, body);
        }
        StmtKind::ForRange { from, to, body, .. } => {
            v.expr(from);
            v.expr(to);
            walk_block_mut(v, body);
        }
        StmtKind::ForIn { list, body, .. } => {
            v.expr(list);
            walk_block_mut(v, body);
        }
        StmtKind::Repeat { count, body } => {
            v.expr(count);
            walk_block_mut(v, body);
        }
        StmtKind::Return(e) => {
            if let Some(e) = e {
                v.expr(e)
            }
        }
        StmtKind::Raise(e) | StmtKind::Expr(e) => v.expr(e),
        StmtKind::Try {
            body,
            catch,
            finally,
            ..
        } => {
            walk_block_mut(v, body);
            if let Some(c) = catch {
                walk_block_mut(v, &mut c.body);
            }
            walk_block_mut(v, finally);
        }
        StmtKind::Wasta(b) | StmtKind::Scope(b) => walk_block_mut(v, b),
        StmtKind::Assert { cond, .. } => v.expr(cond),
        StmtKind::Break | StmtKind::Continue | StmtKind::Bukra(_) => {}
    }
}

pub fn walk_expr<V: Visitor>(v: &mut V, e: &Expr) {
    match &e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Nil
        | ExprKind::Local(_)
        | ExprKind::Global(_) => {}
        ExprKind::Call { args, .. } | ExprKind::Spawn { args, .. } => {
            args.iter().for_each(|a| v.expr(a))
        }
        ExprKind::Parallel(xs)
        | ExprKind::Concat(xs)
        | ExprKind::List(xs)
        | ExprKind::MapLit(xs) => xs.iter().for_each(|a| v.expr(a)),
        ExprKind::New { fields, .. } => fields.iter().for_each(|a| v.expr(a)),
        ExprKind::Field { object, .. } => v.expr(object),
        ExprKind::Index { list, index } => {
            v.expr(list);
            v.expr(index);
        }
        ExprKind::Binary { lhs, rhs, .. } => {
            v.expr(lhs);
            v.expr(rhs);
        }
        ExprKind::Unary { operand, .. } => v.expr(operand),
        ExprKind::Await(x)
        | ExprKind::Convert(x)
        | ExprKind::ToStr(x)
        | ExprKind::ToCStr(x)
        | ExprKind::Some(x)
        | ExprKind::Unbox(x)
        | ExprKind::Wallah(x)
        | ExprKind::Wasta(x) => v.expr(x),
    }
}

pub fn walk_expr_mut<V: VisitorMut>(v: &mut V, e: &mut Expr) {
    match &mut e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Str(_)
        | ExprKind::Nil
        | ExprKind::Local(_)
        | ExprKind::Global(_) => {}
        ExprKind::Call { args, .. } | ExprKind::Spawn { args, .. } => {
            args.iter_mut().for_each(|a| v.expr(a))
        }
        ExprKind::Parallel(xs)
        | ExprKind::Concat(xs)
        | ExprKind::List(xs)
        | ExprKind::MapLit(xs) => xs.iter_mut().for_each(|a| v.expr(a)),
        ExprKind::New { fields, .. } => fields.iter_mut().for_each(|a| v.expr(a)),
        ExprKind::Field { object, .. } => v.expr(object),
        ExprKind::Index { list, index } => {
            v.expr(list);
            v.expr(index);
        }
        ExprKind::Binary { lhs, rhs, .. } => {
            v.expr(lhs);
            v.expr(rhs);
        }
        ExprKind::Unary { operand, .. } => v.expr(operand),
        ExprKind::Await(x)
        | ExprKind::Convert(x)
        | ExprKind::ToStr(x)
        | ExprKind::ToCStr(x)
        | ExprKind::Some(x)
        | ExprKind::Unbox(x)
        | ExprKind::Wallah(x)
        | ExprKind::Wasta(x) => v.expr(x),
    }
}
