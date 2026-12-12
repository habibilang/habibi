//! Small whole-module clean-ups run on LIR before code generation.
//!
//! * `prune_error_checks`: a call to a procedure that can never raise needs no error-flag test.
//!   Without this every recursive call pays for a runtime call and a thread-local read.
//! * `promote_globals`: a scalar `habibi` declared in the main block but used only there lives
//!   in a register instead of memory.
use habibi_ir::lir::LTy;
use habibi_ir::lir::{Block, BlockId, Callee, Inst, LirModule, LirProc, LocalId, Reg, Terminator};
use std::collections::HashSet;

pub fn run(m: &mut LirModule) {
    prune_error_checks(m);
    inline_small(m);
    promote_globals(m);
}

/// Can this call leave an error behind? Only calls to procedures of this module that are known
/// not to raise are safe; runtime, C and other-module callees are assumed to raise.
fn can_raise(call: &Inst, local: &HashSet<String>, raising: &HashSet<String>) -> bool {
    match call {
        Inst::Call {
            callee: Callee::Internal(n),
            ..
        } => raising.contains(n) || !local.contains(n),
        _ => true,
    }
}

pub fn prune_error_checks(m: &mut LirModule) {
    let local: HashSet<String> = m.procs.iter().map(|p| p.name.clone()).collect();
    let mut raising: HashSet<String> = HashSet::new();
    loop {
        let mut grew = false;
        for p in &m.procs {
            if raising.contains(&p.name) {
                continue;
            }
            let hit = p.blocks.iter().any(|b| {
                b.insts.iter().enumerate().any(|(i, ins)| {
                    matches!(ins, Inst::ErrFlag { .. })
                        && (i == 0 || can_raise(&b.insts[i - 1], &local, &raising))
                })
            });
            if hit {
                raising.insert(p.name.clone());
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    for p in &mut m.procs {
        for b in &mut p.blocks {
            for i in 1..b.insts.len() {
                if let Inst::ErrFlag { dst } = b.insts[i] {
                    if matches!(b.insts[i - 1], Inst::Call { .. })
                        && !can_raise(&b.insts[i - 1], &local, &raising)
                    {
                        b.insts[i] = Inst::ConstInt {
                            dst,
                            ty: LTy::I8,
                            value: 0,
                        };
                    }
                }
            }
        }
    }
}

fn uses(i: &Inst) -> Vec<Reg> {
    match i {
        Inst::ConstInt { .. }
        | Inst::ConstFloat { .. }
        | Inst::DataAddr { .. }
        | Inst::GlobalAddr { .. }
        | Inst::LoadLocal { .. }
        | Inst::ErrFlag { .. }
        | Inst::FuncAddr { .. } => vec![],
        Inst::Copy { src, .. }
        | Inst::FSqrt { src, .. }
        | Inst::Convert { src, .. }
        | Inst::StoreLocal { src, .. } => vec![*src],
        Inst::Bin { lhs, rhs, .. } | Inst::ICmp { lhs, rhs, .. } | Inst::FCmp { lhs, rhs, .. } => {
            vec![*lhs, *rhs]
        }
        Inst::Load { base, .. } => vec![*base],
        Inst::Store { base, src, .. } => vec![*base, *src],
        Inst::Call { args, .. } => args.clone(),
        Inst::Retain { value } | Inst::Release { value } => vec![*value],
    }
}

pub fn promote_globals(m: &mut LirModule) {
    let Some(main) = m.procs.iter().position(|p| p.name == "main") else {
        return;
    };
    for g in 0..m.globals.len() as u32 {
        let ty = m.globals[g as usize].ty;
        if ty == LTy::Ptr {
            continue;
        }
        // Where is this global's address taken?
        let mut users: HashSet<usize> = HashSet::new();
        for (pi, p) in m.procs.iter().enumerate() {
            if p.blocks.iter().any(|b| {
                b.insts
                    .iter()
                    .any(|i| matches!(i, Inst::GlobalAddr { global, .. } if *global == g))
            }) {
                users.insert(pi);
            }
        }
        if users != HashSet::from([main]) {
            continue;
        }
        let p: &mut LirProc = &mut m.procs[main];
        let addrs: HashSet<Reg> = p
            .blocks
            .iter()
            .flat_map(|b| &b.insts)
            .filter_map(|i| match i {
                Inst::GlobalAddr { dst, global } if *global == g => Some(*dst),
                _ => None,
            })
            .collect();
        // Every use of the address must be a plain load or store of the global's own type.
        let plain = p.blocks.iter().flat_map(|b| &b.insts).all(|i| match i {
            Inst::Load {
                base,
                ty: t,
                offset,
                ..
            } if addrs.contains(base) => *t == ty && *offset == 0,
            Inst::Store {
                base,
                ty: t,
                offset,
                src,
            } if addrs.contains(base) => *t == ty && *offset == 0 && !addrs.contains(src),
            other => !uses(other).iter().any(|r| addrs.contains(r)),
        }) && !p.blocks.iter().any(|b| match &b.term {
            Terminator::BrIf { cond, .. } => addrs.contains(cond),
            Terminator::Ret(Some(r)) => addrs.contains(r),
            _ => false,
        });
        if !plain {
            continue;
        }
        let local = LocalId(p.locals.len() as u32);
        p.locals.push(ty);
        for b in &mut p.blocks {
            for i in &mut b.insts {
                match i.clone() {
                    Inst::GlobalAddr { dst, global } if global == g => {
                        // Keep the register defined; nothing reads it any more.
                        *i = Inst::ConstInt {
                            dst,
                            ty: LTy::Ptr,
                            value: 0,
                        };
                    }
                    Inst::Load { dst, base, .. } if addrs.contains(&base) => {
                        *i = Inst::LoadLocal { dst, local }
                    }
                    Inst::Store { base, src, .. } if addrs.contains(&base) => {
                        *i = Inst::StoreLocal { local, src }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Rewrite every register / local an instruction mentions.
fn remap(i: &Inst, r: &dyn Fn(Reg) -> Reg, l: &dyn Fn(LocalId) -> LocalId) -> Inst {
    let mut i = i.clone();
    match &mut i {
        Inst::ConstInt { dst, .. }
        | Inst::ConstFloat { dst, .. }
        | Inst::DataAddr { dst, .. }
        | Inst::GlobalAddr { dst, .. }
        | Inst::ErrFlag { dst }
        | Inst::FuncAddr { dst, .. } => *dst = r(*dst),
        Inst::Copy { dst, src } | Inst::FSqrt { dst, src } | Inst::Convert { dst, src, .. } => {
            *dst = r(*dst);
            *src = r(*src);
        }
        Inst::Bin { dst, lhs, rhs, .. }
        | Inst::ICmp { dst, lhs, rhs, .. }
        | Inst::FCmp { dst, lhs, rhs, .. } => {
            *dst = r(*dst);
            *lhs = r(*lhs);
            *rhs = r(*rhs);
        }
        Inst::LoadLocal { dst, local } => {
            *dst = r(*dst);
            *local = l(*local);
        }
        Inst::StoreLocal { local, src } => {
            *local = l(*local);
            *src = r(*src);
        }
        Inst::Load { dst, base, .. } => {
            *dst = r(*dst);
            *base = r(*base);
        }
        Inst::Store { base, src, .. } => {
            *base = r(*base);
            *src = r(*src);
        }
        Inst::Call { dst, args, .. } => {
            *dst = dst.map(r);
            for a in args.iter_mut() {
                *a = r(*a);
            }
        }
        Inst::Retain { value } | Inst::Release { value } => *value = r(*value),
    }
    i
}

/// Does `p` call a procedure of the program other than itself (or take a procedure's address)?
fn calls_internal(p: &LirProc) -> bool {
    p.blocks.iter().any(|b| {
        b.insts.iter().any(|i| match i {
            Inst::Call {
                callee: Callee::Internal(n),
                ..
            } => n != &p.name,
            Inst::FuncAddr { .. } => true,
            _ => false,
        })
    })
}

fn size_of(p: &LirProc) -> usize {
    p.blocks.iter().map(|b| b.insts.len() + 1).sum()
}

/// Inline calls to small procedures that call no other procedure of the program (so there is no
/// recursion to unroll). Cranelift cannot do this itself, and small helpers in hot loops are the
/// commonest cost left. Two rounds, so a helper built from helpers is inlined too.
pub fn inline_small(m: &mut LirModule) {
    for _ in 0..2 {
        let cands: std::collections::HashMap<String, LirProc> = m
            .procs
            .iter()
            .filter(|p| {
                p.name != "main" && !calls_internal(p) && size_of(p) <= 48 && p.blocks.len() <= 12
            })
            .map(|p| (p.name.clone(), p.clone()))
            .collect();
        if cands.is_empty() {
            return;
        }
        let mut changed = false;
        for p in &mut m.procs {
            let mut budget = 200usize; // inlined instructions per procedure
            let mut bi = 0;
            while bi < p.blocks.len() {
                let hit = p.blocks[bi].insts.iter().position(|i| match i {
                    Inst::Call {
                        callee: Callee::Internal(n),
                        ..
                    } => cands.contains_key(n) && size_of(&cands[n]) <= budget,
                    _ => false,
                });
                let Some(at) = hit else {
                    bi += 1;
                    continue;
                };
                let Inst::Call {
                    dst,
                    callee: Callee::Internal(name),
                    args,
                    ..
                } = p.blocks[bi].insts[at].clone()
                else {
                    unreachable!()
                };
                let q = &cands[&name];
                budget -= size_of(q);
                changed = true;
                let reg_off = p.reg_types.len() as u32;
                let loc_off = p.locals.len() as u32;
                let blk_off = p.blocks.len() as u32;
                let cont = BlockId(blk_off + q.blocks.len() as u32);
                p.reg_types.extend(q.reg_types.iter().copied());
                p.locals.extend(q.locals.iter().copied());
                let r = |x: Reg| Reg(x.0 + reg_off);
                let l = |x: LocalId| LocalId(x.0 + loc_off);
                let b = |x: BlockId| BlockId(x.0 + blk_off);
                // Continuation: everything after the call, with the original terminator.
                let tail: Vec<Inst> = p.blocks[bi].insts.split_off(at + 1);
                p.blocks[bi].insts.pop();
                let old_term =
                    std::mem::replace(&mut p.blocks[bi].term, Terminator::Br(b(BlockId(0))));
                // Parameters, then fresh (zero) locals: the callee may run many times.
                for ((preg, _), a) in q.params.iter().zip(&args) {
                    p.blocks[bi].insts.push(Inst::Copy {
                        dst: r(*preg),
                        src: *a,
                    });
                }
                for (li, lt) in q.locals.iter().enumerate() {
                    let z = Reg(p.reg_types.len() as u32);
                    p.reg_types.push(*lt);
                    p.blocks[bi].insts.push(match lt {
                        LTy::F32 | LTy::F64 => Inst::ConstFloat {
                            dst: z,
                            ty: *lt,
                            value: 0.0,
                        },
                        _ => Inst::ConstInt {
                            dst: z,
                            ty: *lt,
                            value: 0,
                        },
                    });
                    p.blocks[bi].insts.push(Inst::StoreLocal {
                        local: LocalId(loc_off + li as u32),
                        src: z,
                    });
                }
                for qb in &q.blocks {
                    let mut insts: Vec<Inst> = qb.insts.iter().map(|i| remap(i, &r, &l)).collect();
                    let term = match &qb.term {
                        Terminator::Br(t) => Terminator::Br(b(*t)),
                        Terminator::BrIf {
                            cond,
                            then,
                            otherwise,
                        } => Terminator::BrIf {
                            cond: r(*cond),
                            then: b(*then),
                            otherwise: b(*otherwise),
                        },
                        Terminator::Ret(v) => {
                            if let (Some(d), Some(v)) = (dst, v) {
                                insts.push(Inst::Copy { dst: d, src: r(*v) });
                            }
                            Terminator::Br(cont)
                        }
                        Terminator::Unreachable => Terminator::Unreachable,
                    };
                    p.blocks.push(Block { insts, term });
                }
                p.blocks.push(Block {
                    insts: tail,
                    term: old_term,
                });
                // Keep scanning the continuation (it is the last block).
                bi += 1;
            }
        }
        if !changed {
            return;
        }
    }
}
