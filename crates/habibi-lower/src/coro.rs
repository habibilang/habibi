//! Stackless tasks: turn every procedure that can wait into a state machine.
//!
//! A procedure *waits* when it parks (`sleepMs`, `backoff`, `yieldNow`, `futexWait`, `await`) or
//! calls a procedure that does; `habibi_ir::visit::blocking_funcs` finds them for the whole
//! program. For each such procedure `P` this pass emits
//!
//! * `P__new(args...) -> frame`  allocates a zeroed frame and stores the arguments in it,
//! * `P__step(frame, co) -> i32` the state machine: 0 = finished, 1 = parked,
//! * `P(args...)`                the original signature, now a wrapper that runs the machine to
//!                               the end on the calling thread (used by `main` and by anything
//!                               that is not itself a state machine).
//!
//! Frame layout (offsets shared with the runtime, which only reads `size`):
//! `0` state `i32`, `4` size `u32`, `8` frame of the call in progress, `16` result, then one 8-byte
//! cell per parameter, per local slot and per register that is live across a suspension.
//!
//! Suspension points are the waiting runtime calls and calls of other state machines. A suspension
//! point stores the registers that are live after it, stores its number in the state, and either
//! returns "parked" or goes on. Resuming jumps (through a dispatch tree on the state) to a block
//! that reloads those registers and *repeats the same call*: the runtime's operations are written
//! so that the repeat finishes immediately (`resumed`). A call of another state machine keeps the
//! callee's frame in cell 8 and repeats `callee__step` until it reports 0.
use habibi_ir::lir::*;
use std::collections::{BTreeMap, BTreeSet};

pub const HDR: u32 = 24;
const STATE: u32 = 0;
const CALLEE: u32 = 8;
const RESULT: u32 = 16;

/// Runtime calls that wait, and the retry-style `hb_co_*` operation that replaces each.
/// The flag says whether the original call stays (after the wait) to do its own work.
const OPS: &[(&str, &str, bool)] = &[
    ("hb_backoff", "hb_co_backoff", false),
    ("hb_yield", "hb_co_yield", false),
    ("hb_tick", "hb_co_tick", false),
    ("hb_sleep_ms", "hb_co_sleep", false),
    ("hb_futex_wait", "hb_co_futex_wait", false),
    ("hb_await", "hb_co_join", true),
    ("hb_join", "hb_co_join", true),
];

fn op_for(name: &str) -> Option<(&'static str, bool)> {
    OPS.iter().find(|o| o.0 == name).map(|o| (o.1, o.2))
}

// ---------------------------------------------------------------- registers used and defined

fn def(i: &Inst) -> Option<Reg> {
    use Inst::*;
    match i {
        ConstInt { dst, .. }
        | ConstFloat { dst, .. }
        | DataAddr { dst, .. }
        | GlobalAddr { dst, .. }
        | Copy { dst, .. }
        | FSqrt { dst, .. }
        | Bin { dst, .. }
        | ICmp { dst, .. }
        | FCmp { dst, .. }
        | Convert { dst, .. }
        | LoadLocal { dst, .. }
        | Load { dst, .. }
        | ErrFlag { dst }
        | FuncAddr { dst, .. } => Some(*dst),
        Call { dst, .. } => *dst,
        StoreLocal { .. } | Store { .. } | Retain { .. } | Release { .. } => None,
    }
}

fn uses(i: &Inst, out: &mut Vec<Reg>) {
    use Inst::*;
    match i {
        ConstInt { .. }
        | ConstFloat { .. }
        | DataAddr { .. }
        | GlobalAddr { .. }
        | LoadLocal { .. }
        | ErrFlag { .. }
        | FuncAddr { .. } => {}
        Copy { src, .. } | FSqrt { src, .. } | Convert { src, .. } => out.push(*src),
        Bin { lhs, rhs, .. } | ICmp { lhs, rhs, .. } | FCmp { lhs, rhs, .. } => {
            out.push(*lhs);
            out.push(*rhs)
        }
        StoreLocal { src, .. } => out.push(*src),
        Load { base, .. } => out.push(*base),
        Store { base, src, .. } => {
            out.push(*base);
            out.push(*src)
        }
        Call { args, .. } => out.extend(args.iter().copied()),
        Retain { value } | Release { value } => out.push(*value),
    }
}

fn term_uses(t: &Terminator, out: &mut Vec<Reg>) {
    match t {
        Terminator::BrIf { cond, .. } => out.push(*cond),
        Terminator::Ret(Some(r)) => out.push(*r),
        _ => {}
    }
}

fn succs(t: &Terminator) -> Vec<BlockId> {
    match t {
        Terminator::Br(b) => vec![*b],
        Terminator::BrIf {
            then, otherwise, ..
        } => vec![*then, *otherwise],
        _ => vec![],
    }
}

// ---------------------------------------------------------------- bit sets

#[derive(Clone, PartialEq)]
struct Bits(Vec<u64>);
impl Bits {
    fn new(n: usize) -> Bits {
        Bits(vec![0; n.div_ceil(64)])
    }
    fn set(&mut self, r: Reg) {
        self.0[r.0 as usize / 64] |= 1 << (r.0 % 64);
    }
    fn clear(&mut self, r: Reg) {
        self.0[r.0 as usize / 64] &= !(1 << (r.0 % 64));
    }
    fn union(&mut self, o: &Bits) -> bool {
        let mut changed = false;
        for (a, b) in self.0.iter_mut().zip(&o.0) {
            let n = *a | *b;
            changed |= n != *a;
            *a = n;
        }
        changed
    }
    fn iter(&self) -> impl Iterator<Item = Reg> + '_ {
        self.0.iter().enumerate().flat_map(|(w, &bits)| {
            (0..64)
                .filter(move |b| bits >> b & 1 == 1)
                .map(move |b| Reg((w * 64 + b) as u32))
        })
    }
}

/// Live-out sets per block.
fn liveness(p: &LirProc) -> Vec<Bits> {
    let n = p.reg_types.len();
    let nb = p.blocks.len();
    let mut gen = vec![Bits::new(n); nb];
    let mut kill = vec![Bits::new(n); nb];
    let mut buf = Vec::new();
    for (b, blk) in p.blocks.iter().enumerate() {
        // Walk backwards: gen = used before defined.
        buf.clear();
        term_uses(&blk.term, &mut buf);
        for r in &buf {
            gen[b].set(*r);
        }
        for i in blk.insts.iter().rev() {
            if let Some(d) = def(i) {
                gen[b].clear(d);
                kill[b].set(d);
            }
            buf.clear();
            uses(i, &mut buf);
            for r in &buf {
                gen[b].set(*r);
            }
        }
    }
    let mut live_in = gen.clone();
    let mut live_out = vec![Bits::new(n); nb];
    loop {
        let mut changed = false;
        for b in (0..nb).rev() {
            let mut out = Bits::new(n);
            for s in succs(&p.blocks[b].term) {
                out.union(&live_in[s.0 as usize]);
            }
            let mut inn = gen[b].clone();
            for (w, word) in out.0.iter().enumerate() {
                inn.0[w] |= word & !kill[b].0[w];
            }
            if inn != live_in[b] {
                live_in[b] = inn;
                changed = true;
            }
            live_out[b] = out;
        }
        if !changed {
            return live_out;
        }
    }
}

// ---------------------------------------------------------------- the transform

struct Ctx<'a> {
    blocking: &'a BTreeSet<String>,
    /// Signature of every procedure the module defines or imports.
    sigs: BTreeMap<String, (Vec<LTy>, Option<LTy>)>,
    new_imports: BTreeMap<String, Signature>,
    new_externs: BTreeMap<String, Signature>,
}

impl Ctx<'_> {
    fn import(&mut self, name: &str, params: Vec<LTy>, ret: Option<LTy>) {
        self.new_imports
            .entry(name.to_string())
            .or_insert(Signature {
                name: name.to_string(),
                params,
                ret,
            });
    }
}

struct Builder {
    reg_types: Vec<LTy>,
}
impl Builder {
    fn reg(&mut self, t: LTy) -> Reg {
        self.reg_types.push(t);
        Reg(self.reg_types.len() as u32 - 1)
    }
}

fn cint(b: &mut Builder, insts: &mut Vec<Inst>, ty: LTy, v: i64) -> Reg {
    let dst = b.reg(ty);
    insts.push(Inst::ConstInt { dst, ty, value: v });
    dst
}

/// Which procedures of `m` are state machines, given the program's blocking set (LIR names).
pub fn transform(m: &mut LirModule, blocking: &BTreeSet<String>) {
    let mut ctx = Ctx {
        blocking,
        sigs: BTreeMap::new(),
        new_imports: BTreeMap::new(),
        new_externs: BTreeMap::new(),
    };
    for p in &m.procs {
        ctx.sigs.insert(
            p.name.clone(),
            (p.params.iter().map(|x| x.1).collect(), p.ret),
        );
    }
    for s in &m.extern_procs {
        ctx.sigs.insert(s.name.clone(), (s.params.clone(), s.ret));
    }
    let mut out = Vec::new();
    for p in std::mem::take(&mut m.procs) {
        if blocking.contains(&p.name) {
            out.extend(machine(&mut ctx, p));
        } else {
            out.push(p);
        }
    }
    m.procs = out;
    for (_, s) in ctx.new_imports {
        if !m.runtime_imports.iter().any(|x| x.name == s.name) {
            m.runtime_imports.push(s);
        }
    }
    for (_, s) in ctx.new_externs {
        if !m.extern_procs.iter().any(|x| x.name == s.name)
            && !m.procs.iter().any(|p| p.name == s.name)
        {
            m.extern_procs.push(s);
        }
    }
}

struct Site {
    block: usize,
    inst: usize,
}

/// Preemption points: every loop in a state machine counts its iterations and, every 1024th,
/// calls `hb_tick`, a suspension point at which the runtime yields if anything else wants the
/// worker. The count lives in an extra local, so it is saved in the frame like any other.
fn add_ticks(p: &mut LirProc) {
    let n = p.blocks.len();
    let mut state = vec![0u8; n];
    let mut backs: Vec<(usize, usize)> = Vec::new();
    let mut stack: Vec<(usize, usize)> = vec![(0, 0)];
    state[0] = 1;
    while let Some(&(b, i)) = stack.last() {
        let ss = succs(&p.blocks[b].term);
        if i < ss.len() {
            stack.last_mut().unwrap().1 += 1;
            let v = ss[i].0 as usize;
            match state[v] {
                0 => {
                    state[v] = 1;
                    stack.push((v, 0));
                }
                1 => backs.push((b, v)),
                _ => {}
            }
        } else {
            state[b] = 2;
            stack.pop();
        }
    }
    if backs.is_empty() {
        return;
    }
    let local = LocalId(p.locals.len() as u32);
    p.locals.push(LTy::I64);
    for (u, v) in backs {
        let mut r = |t: LTy| {
            p.reg_types.push(t);
            Reg(p.reg_types.len() as u32 - 1)
        };
        let (rn, one, rn2, mask, rm, zero, c) = (
            r(LTy::I64),
            r(LTy::I64),
            r(LTy::I64),
            r(LTy::I64),
            r(LTy::I64),
            r(LTy::I64),
            r(LTy::I8),
        );
        let x = BlockId(p.blocks.len() as u32);
        let t = BlockId(x.0 + 1);
        p.blocks.push(Block {
            insts: vec![
                Inst::LoadLocal { dst: rn, local },
                Inst::ConstInt {
                    dst: one,
                    ty: LTy::I64,
                    value: 1,
                },
                Inst::Bin {
                    dst: rn2,
                    kind: BinKind::Add,
                    lhs: rn,
                    rhs: one,
                },
                Inst::StoreLocal { local, src: rn2 },
                Inst::ConstInt {
                    dst: mask,
                    ty: LTy::I64,
                    value: 1023,
                },
                Inst::Bin {
                    dst: rm,
                    kind: BinKind::And,
                    lhs: rn2,
                    rhs: mask,
                },
                Inst::ConstInt {
                    dst: zero,
                    ty: LTy::I64,
                    value: 0,
                },
                Inst::ICmp {
                    dst: c,
                    cmp: Cmp::Eq,
                    lhs: rm,
                    rhs: zero,
                },
            ],
            term: Terminator::BrIf {
                cond: c,
                then: t,
                otherwise: BlockId(v as u32),
            },
        });
        p.blocks.push(Block {
            insts: vec![Inst::Call {
                dst: None,
                callee: Callee::Runtime("hb_tick".into()),
                args: vec![],
                ret: None,
            }],
            term: Terminator::Br(BlockId(v as u32)),
        });
        let retarget = |b: &mut BlockId| {
            if b.0 as usize == v {
                *b = x;
            }
        };
        match &mut p.blocks[u].term {
            Terminator::Br(b) => retarget(b),
            Terminator::BrIf {
                then, otherwise, ..
            } => {
                retarget(then);
                retarget(otherwise);
            }
            _ => {}
        }
    }
}

fn machine(ctx: &mut Ctx, mut p: LirProc) -> Vec<LirProc> {
    add_ticks(&mut p);
    let live_out = liveness(&p);
    let mut b = Builder {
        reg_types: p.reg_types.clone(),
    };

    // ---- frame layout
    let nparams = p.params.len() as u32;
    let local_off = |l: LocalId| HDR + 8 * (nparams + l.0);
    let param_off = |i: usize| HDR + 8 * i as u32;
    let spill_base = HDR + 8 * (nparams + p.locals.len() as u32);
    let mut spill_slot: BTreeMap<u32, u32> = BTreeMap::new();
    let mut next_spill = 0u32;
    let mut slot_of = |r: Reg, spill_slot: &mut BTreeMap<u32, u32>| -> u32 {
        if let Some(i) = p.params.iter().position(|x| x.0 == r) {
            return param_off(i);
        }
        *spill_slot.entry(r.0).or_insert_with(|| {
            let o = spill_base + 8 * next_spill;
            next_spill += 1;
            o
        })
    };

    // ---- find suspension points
    let is_site = |i: &Inst| -> bool {
        match i {
            Inst::Call {
                callee: Callee::Runtime(n),
                ..
            } => op_for(n).is_some(),
            Inst::Call {
                callee: Callee::Internal(n),
                ..
            } => ctx.blocking.contains(n),
            _ => false,
        }
    };
    let mut sites: Vec<Site> = Vec::new();
    for (bi, blk) in p.blocks.iter().enumerate() {
        for (ii, i) in blk.insts.iter().enumerate() {
            if is_site(i) {
                sites.push(Site {
                    block: bi,
                    inst: ii,
                });
            }
        }
    }

    // live-after sets per site (one backward walk per block)
    let mut live_after: Vec<Bits> = Vec::with_capacity(sites.len());
    {
        let mut by_block: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (k, s) in sites.iter().enumerate() {
            by_block.entry(s.block).or_default().push(k);
        }
        live_after.resize(sites.len(), Bits::new(p.reg_types.len()));
        let mut buf = Vec::new();
        for (bi, ks) in by_block {
            let blk = &p.blocks[bi];
            let mut live = live_out[bi].clone();
            buf.clear();
            term_uses(&blk.term, &mut buf);
            for r in &buf {
                live.set(*r);
            }
            for ii in (0..blk.insts.len()).rev() {
                if let Some(k) = ks.iter().find(|&&k| sites[k].inst == ii) {
                    live_after[*k] = live.clone();
                }
                let i = &blk.insts[ii];
                if let Some(d) = def(i) {
                    live.clear(d);
                }
                buf.clear();
                uses(i, &mut buf);
                for r in &buf {
                    live.set(*r);
                }
            }
        }
    }

    // ---- registers of the new step procedure
    let frame = b.reg(LTy::Ptr);
    let co = b.reg(LTy::Ptr);

    // Output blocks: 0 = dispatch; original block i is i + 1; the rest are appended.
    let nb = p.blocks.len();
    let mut out: Vec<Block> = (0..=nb)
        .map(|_| Block {
            insts: vec![],
            term: Terminator::Unreachable,
        })
        .collect();
    let ob = |x: BlockId| BlockId(x.0 + 1);
    let new_block = |out: &mut Vec<Block>| -> BlockId {
        out.push(Block {
            insts: vec![],
            term: Terminator::Unreachable,
        });
        BlockId(out.len() as u32 - 1)
    };

    // entry: load the parameters from the frame, go to the original entry
    let entry = new_block(&mut out);
    for (i, (r, t)) in p.params.iter().enumerate() {
        out[entry.0 as usize].insts.push(Inst::Load {
            dst: *r,
            ty: *t,
            base: frame,
            offset: param_off(i),
        });
    }
    out[entry.0 as usize].term = Terminator::Br(BlockId(1));

    let mut resume_blocks: Vec<BlockId> = Vec::new(); // index k -> block for state k + 1
    let mut site_no = 0usize;
    for (bi, blk) in p.blocks.iter().enumerate() {
        let mut cur = BlockId(bi as u32 + 1);
        let mut insts: Vec<Inst> = Vec::new();
        for (ii, inst) in blk.insts.iter().enumerate() {
            let is_this_site =
                site_no < sites.len() && sites[site_no].block == bi && sites[site_no].inst == ii;
            if !is_this_site {
                match inst {
                    Inst::LoadLocal { dst, local } => insts.push(Inst::Load {
                        dst: *dst,
                        ty: p.locals[local.0 as usize],
                        base: frame,
                        offset: local_off(*local),
                    }),
                    Inst::StoreLocal { local, src } => insts.push(Inst::Store {
                        ty: p.locals[local.0 as usize],
                        base: frame,
                        offset: local_off(*local),
                        src: *src,
                    }),
                    other => insts.push(other.clone()),
                }
                continue;
            }
            let k = site_no;
            site_no += 1;
            let Inst::Call {
                dst,
                callee,
                args,
                ret,
            } = inst
            else {
                unreachable!()
            };
            // registers to carry over the suspension
            let mut carry: Vec<Reg> = live_after[k].iter().filter(|r| Some(*r) != *dst).collect();
            let internal = matches!(callee, Callee::Internal(_));
            if !internal {
                for a in args {
                    if !carry.contains(a) {
                        carry.push(*a);
                    }
                }
            }
            carry.sort_by_key(|r| r.0);
            for r in &carry {
                let off = slot_of(*r, &mut spill_slot);
                // Parameters are never reassigned: their cell already holds the value.
                if p.params.iter().all(|x| x.0 != *r) {
                    insts.push(Inst::Store {
                        ty: b.reg_types[r.0 as usize],
                        base: frame,
                        offset: off,
                        src: *r,
                    });
                }
            }
            let call_blk = new_block(&mut out);
            let park_blk = new_block(&mut out);
            let resume_blk = new_block(&mut out);
            resume_blocks.push(resume_blk);
            // state, and for a call of another machine: its new frame
            let st = cint(&mut b, &mut insts, LTy::I32, k as i64 + 1);
            insts.push(Inst::Store {
                ty: LTy::I32,
                base: frame,
                offset: STATE,
                src: st,
            });
            if let Callee::Internal(g) = callee {
                let fr = b.reg(LTy::Ptr);
                let (gp, _) = ctx.sigs.get(g).cloned().unwrap_or((vec![], None));
                ctx.new_externs.insert(
                    format!("{g}__new"),
                    Signature {
                        name: format!("{g}__new"),
                        params: gp.clone(),
                        ret: Some(LTy::Ptr),
                    },
                );
                ctx.new_externs.insert(
                    format!("{g}__step"),
                    Signature {
                        name: format!("{g}__step"),
                        params: vec![LTy::Ptr, LTy::Ptr],
                        ret: Some(LTy::I32),
                    },
                );
                insts.push(Inst::Call {
                    dst: Some(fr),
                    callee: Callee::Internal(format!("{g}__new")),
                    args: args.clone(),
                    ret: Some(LTy::Ptr),
                });
                insts.push(Inst::Store {
                    ty: LTy::Ptr,
                    base: frame,
                    offset: CALLEE,
                    src: fr,
                });
            }
            out[cur.0 as usize].insts = std::mem::take(&mut insts);
            out[cur.0 as usize].term = Terminator::Br(call_blk);

            // parked: report it
            {
                let mut pi = Vec::new();
                let one = cint(&mut b, &mut pi, LTy::I32, 1);
                out[park_blk.0 as usize].insts = pi;
                out[park_blk.0 as usize].term = Terminator::Ret(Some(one));
            }
            // resume: reload what was carried over, repeat the call
            {
                let mut ri = Vec::new();
                for r in &carry {
                    ri.push(Inst::Load {
                        dst: *r,
                        ty: b.reg_types[r.0 as usize],
                        base: frame,
                        offset: slot_of(*r, &mut spill_slot),
                    });
                }
                out[resume_blk.0 as usize].insts = ri;
                out[resume_blk.0 as usize].term = Terminator::Br(call_blk);
            }
            // the call itself, then the code after it continues in a fresh block
            let cont = new_block(&mut out);
            match callee {
                Callee::Runtime(n) => {
                    let (co_name, keep) = op_for(n).unwrap();
                    let mut cargs = vec![co];
                    cargs.extend(args.iter().copied());
                    let params: Vec<LTy> = cargs.iter().map(|_| LTy::Ptr).collect();
                    // parameter types: co is a pointer, the rest as the original call's registers
                    let mut ptys = vec![LTy::Ptr];
                    ptys.extend(args.iter().map(|a| b.reg_types[a.0 as usize]));
                    let _ = params;
                    ctx.import(co_name, ptys, Some(LTy::I8));
                    let res = b.reg(LTy::I8);
                    out[call_blk.0 as usize].insts.push(Inst::Call {
                        dst: Some(res),
                        callee: Callee::Runtime(co_name.to_string()),
                        args: cargs,
                        ret: Some(LTy::I8),
                    });
                    out[call_blk.0 as usize].term = Terminator::BrIf {
                        cond: res,
                        then: park_blk,
                        otherwise: cont,
                    };
                    if keep {
                        out[cont.0 as usize].insts.push(inst.clone());
                    }
                }
                Callee::Internal(g) => {
                    let fr = b.reg(LTy::Ptr);
                    let r = b.reg(LTy::I32);
                    let z = b.reg(LTy::I32);
                    let c = b.reg(LTy::I8);
                    let ci = &mut out[call_blk.0 as usize].insts;
                    ci.push(Inst::Load {
                        dst: fr,
                        ty: LTy::Ptr,
                        base: frame,
                        offset: CALLEE,
                    });
                    ci.push(Inst::Call {
                        dst: Some(r),
                        callee: Callee::Internal(format!("{g}__step")),
                        args: vec![fr, co],
                        ret: Some(LTy::I32),
                    });
                    ci.push(Inst::ConstInt {
                        dst: z,
                        ty: LTy::I32,
                        value: 0,
                    });
                    ci.push(Inst::ICmp {
                        dst: c,
                        cmp: Cmp::Ne,
                        lhs: r,
                        rhs: z,
                    });
                    out[call_blk.0 as usize].term = Terminator::BrIf {
                        cond: c,
                        then: park_blk,
                        otherwise: cont,
                    };
                    ctx.import("hb_co_frame_free", vec![LTy::Ptr], None);
                    let (ci, ret_ty) = (&mut out[cont.0 as usize].insts, *ret);
                    // `fr` is defined in call_blk, which dominates `cont`.
                    if let (Some(d), Some(t)) = (dst, ret_ty) {
                        ci.push(Inst::Load {
                            dst: *d,
                            ty: t,
                            base: fr,
                            offset: RESULT,
                        });
                    }
                    ci.push(Inst::Call {
                        dst: None,
                        callee: Callee::Runtime("hb_co_frame_free".into()),
                        args: vec![fr],
                        ret: None,
                    });
                }
                Callee::Ajnabi { .. } => unreachable!(),
            }
            cur = cont;
            insts = std::mem::take(&mut out[cur.0 as usize].insts);
        }
        // terminator
        let term = match &blk.term {
            Terminator::Br(t) => Terminator::Br(ob(*t)),
            Terminator::BrIf {
                cond,
                then,
                otherwise,
            } => Terminator::BrIf {
                cond: *cond,
                then: ob(*then),
                otherwise: ob(*otherwise),
            },
            Terminator::Ret(v) => {
                if let (Some(r), Some(t)) = (v, p.ret) {
                    insts.push(Inst::Store {
                        ty: t,
                        base: frame,
                        offset: RESULT,
                        src: *r,
                    });
                }
                let z = cint(&mut b, &mut insts, LTy::I32, 0);
                Terminator::Ret(Some(z))
            }
            Terminator::Unreachable => Terminator::Unreachable,
        };
        out[cur.0 as usize].insts = insts;
        out[cur.0 as usize].term = term;
    }
    debug_assert_eq!(site_no, sites.len());

    // ---- dispatch tree: state 0 -> entry, state k + 1 -> resume_blocks[k]
    let st = b.reg(LTy::I32);
    let mut d_insts = vec![Inst::Load {
        dst: st,
        ty: LTy::I32,
        base: frame,
        offset: STATE,
    }];
    let mut targets: Vec<BlockId> = vec![entry];
    targets.extend(resume_blocks.iter().copied());
    // balanced binary tree over [lo, hi)
    fn tree(
        out: &mut Vec<Block>,
        b: &mut Builder,
        st: Reg,
        targets: &[BlockId],
        lo: usize,
        hi: usize,
    ) -> BlockId {
        let id = BlockId(out.len() as u32);
        out.push(Block {
            insts: vec![],
            term: Terminator::Unreachable,
        });
        if hi - lo == 1 {
            // state must equal `lo`; any other value is a compiler bug
            let mut i = vec![];
            let k = cint(b, &mut i, LTy::I32, lo as i64);
            let c = b.reg(LTy::I8);
            i.push(Inst::ICmp {
                dst: c,
                cmp: Cmp::Eq,
                lhs: st,
                rhs: k,
            });
            let bad = BlockId(out.len() as u32);
            out.push(Block {
                insts: vec![],
                term: Terminator::Unreachable,
            });
            out[id.0 as usize].insts = i;
            out[id.0 as usize].term = Terminator::BrIf {
                cond: c,
                then: targets[lo],
                otherwise: bad,
            };
            return id;
        }
        let mid = (lo + hi) / 2;
        let left = tree(out, b, st, targets, lo, mid);
        let right = tree(out, b, st, targets, mid, hi);
        let mut i = vec![];
        let k = cint(b, &mut i, LTy::I32, mid as i64);
        let c = b.reg(LTy::I8);
        i.push(Inst::ICmp {
            dst: c,
            cmp: Cmp::Lt,
            lhs: st,
            rhs: k,
        });
        out[id.0 as usize].insts = i;
        out[id.0 as usize].term = Terminator::BrIf {
            cond: c,
            then: left,
            otherwise: right,
        };
        id
    }
    if targets.len() == 1 {
        out[0].insts = vec![];
        out[0].term = Terminator::Br(entry);
    } else {
        let root = tree(&mut out, &mut b, st, &targets, 0, targets.len());
        out[0].insts = std::mem::take(&mut d_insts);
        out[0].term = Terminator::Br(root);
        // the tree reads `st`, defined in block 0 (which dominates it)
    }

    // ---- frame size
    let cells = nparams + p.locals.len() as u32 + next_spill;
    let size = (HDR + 8 * cells).next_multiple_of(16);

    let step = LirProc {
        name: format!("{}__step", p.name),
        params: vec![(frame, LTy::Ptr), (co, LTy::Ptr)],
        ret: Some(LTy::I32),
        locals: vec![],
        reg_types: b.reg_types.clone(),
        blocks: out,
        export: true,
    };

    // ---- P__new
    let mut nb_ = Builder { reg_types: vec![] };
    let new_params: Vec<(Reg, LTy)> = p.params.iter().map(|(_, t)| (nb_.reg(*t), *t)).collect();
    let fsz = nb_.reg(LTy::I64);
    let f = nb_.reg(LTy::Ptr);
    let mut ni = vec![
        Inst::ConstInt {
            dst: fsz,
            ty: LTy::I64,
            value: size as i64,
        },
        Inst::Call {
            dst: Some(f),
            callee: Callee::Runtime("hb_co_frame_alloc".into()),
            args: vec![fsz],
            ret: Some(LTy::Ptr),
        },
    ];
    ctx.import("hb_co_frame_alloc", vec![LTy::I64], Some(LTy::Ptr));
    for (i, (r, t)) in new_params.iter().enumerate() {
        ni.push(Inst::Store {
            ty: *t,
            base: f,
            offset: param_off(i),
            src: *r,
        });
    }
    let newp = LirProc {
        name: format!("{}__new", p.name),
        params: new_params.clone(),
        ret: Some(LTy::Ptr),
        locals: vec![],
        reg_types: nb_.reg_types.clone(),
        blocks: vec![Block {
            insts: ni,
            term: Terminator::Ret(Some(f)),
        }],
        export: true,
    };

    // ---- P: run to the end on this thread
    let mut wb = Builder { reg_types: vec![] };
    let wparams: Vec<(Reg, LTy)> = p.params.iter().map(|(_, t)| (wb.reg(*t), *t)).collect();
    let fr = wb.reg(LTy::Ptr);
    let sa = wb.reg(LTy::Ptr);
    let mut wi = vec![
        Inst::Call {
            dst: Some(fr),
            callee: Callee::Internal(format!("{}__new", p.name)),
            args: wparams.iter().map(|x| x.0).collect(),
            ret: Some(LTy::Ptr),
        },
        Inst::FuncAddr {
            dst: sa,
            name: format!("{}__step", p.name),
        },
        Inst::Call {
            dst: None,
            callee: Callee::Runtime("hb_co_run_sync".into()),
            args: vec![sa, fr],
            ret: None,
        },
    ];
    ctx.import("hb_co_run_sync", vec![LTy::Ptr, LTy::Ptr], None);
    ctx.import("hb_co_frame_free", vec![LTy::Ptr], None);
    let res = p.ret.map(|t| wb.reg(t));
    if let (Some(r), Some(t)) = (res, p.ret) {
        wi.push(Inst::Load {
            dst: r,
            ty: t,
            base: fr,
            offset: RESULT,
        });
    }
    wi.push(Inst::Call {
        dst: None,
        callee: Callee::Runtime("hb_co_frame_free".into()),
        args: vec![fr],
        ret: None,
    });
    let wrapper = LirProc {
        name: p.name.clone(),
        params: wparams,
        ret: p.ret,
        locals: vec![],
        reg_types: wb.reg_types.clone(),
        blocks: vec![Block {
            insts: wi,
            term: Terminator::Ret(res),
        }],
        export: p.export,
    };
    vec![step, newp, wrapper]
}
