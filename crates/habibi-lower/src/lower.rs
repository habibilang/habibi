use crate::rt;
use habibi_ir::hir::*;
use habibi_ir::lir::{
    self, AjnabiImport, BlockId, DataItem, GlobalVar, Inst, LTy, LirModule, LirProc, LocalId, Reg,
    Signature, StructLayout, Terminator,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "lowering failed: {}", self.0)
    }
}
impl std::error::Error for Error {}

/// Where a slot lives in a heap object: a field number known at compile time, or a list index.
#[derive(Clone, Copy)]
enum Slot {
    Const(usize),
    Dyn(Reg),
    /// Element of a packed bool list: one byte each.
    Byte(Reg),
}

impl Default for Options {
    /// The safe choice: assume tasks exist.
    fn default() -> Self {
        Options {
            relax: false,
            threads: true,
            coro: false,
            blocking: Default::default(),
        }
    }
}

#[derive(Clone)]
pub struct Options {
    /// `--habibi-relax`
    pub relax: bool,
    /// Does any module of the program start tasks? When false, list accesses skip locking
    /// and are compiled to plain loads and stores.
    pub threads: bool,
    /// Tasks are stackless coroutines on a worker pool (needs `threads`).
    pub coro: bool,
    /// Functions that can wait (`habibi_ir::visit::blocking_funcs`, whole program).
    pub blocking: std::collections::BTreeSet<String>,
}

/// The table builtin called `name` whose parameters are exactly `types`.
fn table_spec(name: &str, types: &[Ty]) -> Option<&'static habibi_ir::builtins::Spec> {
    habibi_ir::builtins::overloads(name).find(|s| {
        s.params.len() == types.len() && s.params.iter().zip(types).all(|(b, t)| *t == ty_of(*b))
    })
}

fn ty_of(b: habibi_ir::builtins::B) -> Ty {
    use habibi_ir::builtins::B;
    match b {
        B::Int => Ty::Int,
        B::Float => Ty::Float,
        B::Bool => Ty::Bool,
        B::Str => Ty::Str,
        B::StrList => Ty::List(Box::new(Ty::Str)),
        B::IntList => Ty::List(Box::new(Ty::Int)),
        B::Ptr => Ty::Ptr,
    }
}

fn lty(t: &Ty) -> Option<LTy> {
    Some(match t {
        Ty::Int => LTy::I64,
        Ty::Int32 => LTy::I32,
        Ty::Float => LTy::F64,
        Ty::Float32 => LTy::F32,
        Ty::Bool => LTy::I8,
        Ty::Void => return None,
        _ => LTy::Ptr,
    })
}

fn val_ty(t: &Ty) -> LTy {
    lty(t).unwrap_or(LTy::I64)
}

#[derive(Clone)]
struct Try {
    handler: String,
    finally: Option<Vec<Stmt>>,
}

#[derive(Clone, Copy)]
enum Place {
    Local(LocalId),
    Global(u32),
}

struct Proc {
    name: String,
    params: Vec<(Reg, LTy)>,
    ret: Option<LTy>,
    locals: Vec<LTy>,
    reg_types: Vec<LTy>,
    blocks: Vec<(Vec<Inst>, Option<Terminator>)>,
    cur: usize,
    vars: HashMap<String, (LocalId, Ty)>,
    /// Managed locals, released at the single exit.
    held: Vec<LocalId>,
    temps: Vec<(LocalId, Ty)>,
    tries: Vec<Try>,
    loops: Vec<(usize, String, String)>,
    labels: HashMap<String, BlockId>,
    exit: String,
    ret_ty: Ty,
    result: Option<LocalId>,
    is_main: bool,
    stmt_end: Option<String>,
    wasta: u32,
}

impl Proc {
    fn new(name: &str, ret_ty: Ty, is_main: bool, exit: String) -> Proc {
        Proc {
            name: name.into(),
            params: vec![],
            ret: lty(&ret_ty),
            locals: vec![],
            reg_types: vec![],
            blocks: vec![(vec![], None)],
            cur: 0,
            vars: HashMap::new(),
            held: vec![],
            temps: vec![],
            tries: vec![],
            loops: vec![],
            labels: HashMap::new(),
            exit,
            ret_ty,
            result: None,
            is_main,
            stmt_end: None,
            wasta: 0,
        }
    }
}

struct Lower<'a> {
    /// The expression (by address) whose result the parent uses at once and only to read through.
    borrow_for: usize,
    /// Set for the next `fast_get`: hand back the stored pointer without taking a reference.
    borrow: bool,
    /// With tasks running: the next list access is inline only while the list is unshared.
    excl: bool,
    /// Set around a record field access whose object is statically a non-optional record.
    nonnull: bool,
    opts: Options,
    hir: &'a HirModule,
    counter: u32,
    records: HashMap<String, Vec<Ty>>,
    procs: HashMap<String, (Vec<Ty>, Ty)>,
    foreign: HashMap<String, &'a ForeignFn>,
    globals: Vec<GlobalVar>,
    global_ix: HashMap<String, u32>,
    global_ty: HashMap<String, Ty>,
    data: Vec<DataItem>,
    data_ix: HashMap<Vec<u8>, u32>,
    thunks: BTreeSet<String>,
    /// Functions that live in imported modules.
    imported: std::collections::HashSet<String>,
    extern_procs: BTreeMap<String, Signature>,
    rt_used: BTreeMap<String, Signature>,
    ajnabi: BTreeMap<String, AjnabiImport>,
    libs: Vec<String>,
    errors: Vec<String>,
    p: Proc,
}

type V = Option<Reg>;

impl<'a> Lower<'a> {
    fn fresh(&mut self, base: &str) -> String {
        self.counter += 1;
        format!("{base}.{}", self.counter)
    }

    fn err(&mut self, m: String) {
        self.errors.push(format!("{}: {m}", self.p.name));
    }

    // ------------------------------------------------------------ builder

    fn reg(&mut self, ty: LTy) -> Reg {
        self.p.reg_types.push(ty);
        Reg(self.p.reg_types.len() as u32 - 1)
    }

    fn emit(&mut self, i: Inst) {
        let cur = self.p.cur;
        self.p.blocks[cur].0.push(i);
    }

    fn new_block(&mut self) -> usize {
        self.p.blocks.push((vec![], None));
        self.p.blocks.len() - 1
    }

    fn switch(&mut self, b: usize) {
        self.p.cur = b;
    }

    /// End the current block; whatever is emitted next lands in a fresh block
    /// (pruned later if nothing reaches it).
    fn term(&mut self, t: Terminator) {
        let cur = self.p.cur;
        if self.p.blocks[cur].1.is_none() {
            self.p.blocks[cur].1 = Some(t);
        }
        let dead = self.new_block();
        self.switch(dead);
    }

    fn label_block(&mut self, l: &str) -> usize {
        if let Some(b) = self.p.labels.get(l) {
            return b.0 as usize;
        }
        let b = self.new_block();
        self.p.labels.insert(l.to_string(), BlockId(b as u32));
        b
    }

    fn label(&mut self, l: &str) {
        let b = self.label_block(l);
        let cur = self.p.cur;
        if self.p.blocks[cur].1.is_none() {
            self.p.blocks[cur].1 = Some(Terminator::Br(BlockId(b as u32)));
        }
        self.switch(b);
    }

    fn jmp(&mut self, l: &str) {
        let b = self.label_block(l);
        self.term(Terminator::Br(BlockId(b as u32)));
    }

    fn int(&mut self, ty: LTy, value: i64) -> Reg {
        let dst = self.reg(ty);
        self.emit(Inst::ConstInt { dst, ty, value });
        dst
    }

    fn float(&mut self, value: f64) -> Reg {
        let dst = self.reg(LTy::F64);
        self.emit(Inst::ConstFloat {
            dst,
            ty: LTy::F64,
            value,
        });
        dst
    }

    fn zero(&mut self, ty: LTy) -> Reg {
        match ty {
            LTy::F32 | LTy::F64 => {
                let dst = self.reg(ty);
                self.emit(Inst::ConstFloat {
                    dst,
                    ty,
                    value: 0.0,
                });
                dst
            }
            _ => self.int(ty, 0),
        }
    }

    fn convert(&mut self, to: LTy, src: Reg) -> Reg {
        if self.p.reg_types[src.0 as usize] == to {
            return src;
        }
        let dst = self.reg(to);
        self.emit(Inst::Convert { dst, to, src });
        dst
    }

    fn bin(&mut self, kind: lir::BinKind, l: Reg, r: Reg) -> Reg {
        let ty = self.p.reg_types[l.0 as usize];
        let dst = self.reg(ty);
        self.emit(Inst::Bin {
            dst,
            kind,
            lhs: l,
            rhs: r,
        });
        dst
    }

    /// Call a runtime function; arguments are checked against its signature.
    fn rt(&mut self, name: &str, args: &[Reg]) -> V {
        let Some(sig) = rt::sig(name) else {
            self.err(format!("unknown runtime function {name}"));
            return None;
        };
        let got: Vec<LTy> = args
            .iter()
            .map(|r| self.p.reg_types[r.0 as usize])
            .collect();
        if got != sig.params {
            self.err(format!("{name} wants {:?}, got {got:?}", sig.params));
        }
        let dst = sig.ret.map(|t| self.reg(t));
        self.emit(Inst::Call {
            dst,
            callee: lir::Callee::Runtime(name.into()),
            args: args.to_vec(),
            ret: sig.ret,
        });
        self.rt_used.entry(name.to_string()).or_insert(sig);
        dst
    }

    fn rt_do(&mut self, name: &str, args: &[Reg]) {
        self.rt(name, args);
    }

    /// Run `f` when `cond` (I8) is nonzero.
    fn when(&mut self, cond: Reg, f: impl FnOnce(&mut Self)) {
        let (then, cont) = (self.new_block(), self.new_block());
        self.term(Terminator::BrIf {
            cond,
            then: BlockId(then as u32),
            otherwise: BlockId(cont as u32),
        });
        // `term` moved us to a dead block; the branch itself was placed correctly.
        self.switch(then);
        f(self);
        let cur = self.p.cur;
        if self.p.blocks[cur].1.is_none() {
            self.p.blocks[cur].1 = Some(Terminator::Br(BlockId(cont as u32)));
        }
        self.switch(cont);
    }

    fn not(&mut self, v: Reg) -> Reg {
        let one = self.int(LTy::I8, 1);
        self.bin(lir::BinKind::Xor, v, one)
    }

    fn null(&mut self) -> Reg {
        self.int(LTy::Ptr, 0)
    }

    // ----------------------------------------------------- locals / ownership

    fn local(&mut self, name: &str, ty: &Ty) -> LocalId {
        if let Some((id, _)) = self.p.vars.get(name) {
            return *id;
        }
        let id = self.new_local(ty);
        self.p.vars.insert(name.to_string(), (id, ty.clone()));
        if ty.managed() {
            self.p.held.push(id);
        }
        id
    }

    /// A managed temporary: released at the end of the statement, or at the exit
    /// if an error jumped over that point.
    fn temp_local(&mut self, ty: &Ty) -> LocalId {
        let t = self.new_local(ty);
        self.p.held.push(t);
        self.p.temps.push((t, ty.clone()));
        t
    }

    fn new_local(&mut self, ty: &Ty) -> LocalId {
        self.p.locals.push(val_ty(ty));
        LocalId(self.p.locals.len() as u32 - 1)
    }

    fn load_local(&mut self, l: LocalId) -> Reg {
        let ty = self.p.locals[l.0 as usize];
        let dst = self.reg(ty);
        self.emit(Inst::LoadLocal { dst, local: l });
        dst
    }

    fn release_local(&mut self, l: LocalId) {
        let v = self.load_local(l);
        self.emit(Inst::Release { value: v });
        let z = self.null();
        self.emit(Inst::StoreLocal { local: l, src: z });
    }

    /// A value that already carries its own reference: keep it in a temp until
    /// the statement ends, dropping what a previous loop round left there.
    fn owned(&mut self, ty: &Ty, v: V) -> V {
        let v = v?;
        if ty.managed() {
            let t = self.temp_local(ty);
            // Loops re-run this statement, so drop what the temp held before.
            let old = self.load_local(t);
            self.emit(Inst::Release { value: old });
            self.emit(Inst::StoreLocal { local: t, src: v });
        }
        Some(v)
    }

    fn drop_temps(&mut self, mark: usize) {
        let dropped = self.p.temps.split_off(mark);
        for (t, _) in dropped {
            self.release_local(t);
        }
    }

    fn place_load(&mut self, p: Place, ty: &Ty) -> Reg {
        match p {
            Place::Local(l) => self.load_local(l),
            Place::Global(g) => {
                let addr = self.reg(LTy::Ptr);
                self.emit(Inst::GlobalAddr {
                    dst: addr,
                    global: g,
                });
                let dst = self.reg(val_ty(ty));
                self.emit(Inst::Load {
                    dst,
                    ty: val_ty(ty),
                    base: addr,
                    offset: 0,
                });
                dst
            }
        }
    }

    fn place_store(&mut self, p: Place, ty: &Ty, v: Reg) {
        match p {
            Place::Local(l) => self.emit(Inst::StoreLocal { local: l, src: v }),
            Place::Global(g) => {
                let addr = self.reg(LTy::Ptr);
                self.emit(Inst::GlobalAddr {
                    dst: addr,
                    global: g,
                });
                self.emit(Inst::Store {
                    ty: val_ty(ty),
                    base: addr,
                    offset: 0,
                    src: v,
                });
            }
        }
    }

    /// Copy a borrowed value into a variable, keeping reference counts right.
    fn store(&mut self, to: Place, ty: &Ty, v: V) {
        let Some(v) = v else { return };
        if ty.managed() {
            self.emit(Inst::Retain { value: v });
            let old = self.place_load(to, ty);
            self.place_store(to, ty, v);
            self.emit(Inst::Release { value: old });
        } else {
            self.place_store(to, ty, v);
        }
    }

    fn handler(&self) -> String {
        self.p
            .tries
            .last()
            .map_or_else(|| self.p.exit.clone(), |t| t.handler.clone())
    }

    /// The error check that follows anything able to raise.
    fn check(&mut self) {
        let flag = self.reg(LTy::I8);
        self.emit(Inst::ErrFlag { dst: flag });
        if self.p.wasta > 0 {
            // Wasta: the error simply never happened.
            self.when(flag, |h| {
                let e = h.rt("hb_error_clear", &[]);
                if let Some(e) = e {
                    h.emit(Inst::Release { value: e });
                }
            });
            return;
        }
        match self.p.stmt_end.clone() {
            Some(end) if self.opts.relax && self.p.is_main && self.p.tries.is_empty() => {
                self.when(flag, |h| {
                    h.rt_do("hb_relax_skip", &[]);
                    h.jmp(&end);
                })
            }
            _ => {
                let h = self.handler();
                self.when(flag, |x| x.jmp(&h));
            }
        }
    }

    // ------------------------------------------------------------- values

    fn string_lit(&mut self, text: &str) -> V {
        let mut bytes = text.as_bytes().to_vec();
        let len = bytes.len() as i64;
        bytes.push(0);
        let ix = match self.data_ix.get(&bytes) {
            Some(i) => *i,
            None => {
                self.data.push(DataItem {
                    bytes: bytes.clone(),
                });
                self.data_ix.insert(bytes, self.data.len() as u32 - 1);
                self.data.len() as u32 - 1
            }
        };
        let ptr = self.reg(LTy::Ptr);
        self.emit(Inst::DataAddr { dst: ptr, data: ix });
        let n = self.int(LTy::I64, len);
        let s = self.rt("hb_str_lit", &[ptr, n]);
        self.owned(&Ty::Str, s)
    }

    /// Slot values cross the runtime boundary as 64-bit ints (floats as bit patterns).
    fn slot_set(&mut self, obj: Reg, idx: Reg, ty: &Ty, v: Reg) {
        match ty {
            t if t.managed() => self.rt_do("hb_set_ref", &[obj, idx, v]),
            Ty::Float | Ty::Float32 => {
                let f = self.convert(LTy::F64, v);
                self.rt_do("hb_set_float", &[obj, idx, f]);
            }
            _ => {
                let i = self.convert(LTy::I64, v);
                self.rt_do("hb_set", &[obj, idx, i]);
            }
        }
    }

    /// Fill slot `i` of a record that was just allocated: it is private and zeroed, so this is
    /// a plain store (plus one reference for a managed value).
    fn init_slot(&mut self, obj: Reg, i: usize, ty: &Ty, v: Reg) {
        let (sty, val) = if matches!(ty, Ty::Float | Ty::Float32) {
            (LTy::F64, self.convert(LTy::F64, v))
        } else {
            (LTy::I64, self.convert(LTy::I64, v))
        };
        if ty.managed() {
            self.emit(Inst::Retain { value: v });
        }
        self.emit(Inst::Store {
            ty: sty,
            base: obj,
            offset: lir::obj::HEADER + (i * 8) as u32,
            src: val,
        });
    }

    fn slot_get(&mut self, obj: Reg, idx: Reg, ty: &Ty) -> V {
        match ty {
            Ty::Float | Ty::Float32 => {
                let f = self.rt("hb_get_float", &[obj, idx])?;
                Some(self.convert(val_ty(ty), f))
            }
            t => {
                let retain = self.int(LTy::I32, t.managed() as i64);
                let raw = self.rt("hb_get", &[obj, idx, retain])?;
                let v = self.convert(val_ty(ty), raw);
                self.owned(ty, Some(v))
            }
        }
    }

    /// Address of slot `idx` of `obj` (a record field or list element): `*(obj.data + 8*idx)`.
    fn slot_addr(&mut self, obj: Reg, idx: Slot) -> (Reg, u32) {
        // Record slots are inline after the header: no pointer to chase.
        if let Slot::Const(i) = idx {
            return (obj, lir::obj::HEADER + (i * 8) as u32);
        }
        let data = self.reg(LTy::Ptr);
        self.emit(Inst::Load {
            dst: data,
            ty: LTy::Ptr,
            base: obj,
            offset: lir::obj::DATA,
        });
        match idx {
            Slot::Const(i) => (data, (i * 8) as u32),
            Slot::Byte(r) => {
                let base = self.convert(LTy::I64, data);
                let addr = self.bin(lir::BinKind::Add, base, r);
                (self.convert(LTy::Ptr, addr), 0)
            }
            Slot::Dyn(r) => {
                let three = self.int(LTy::I64, 3);
                let off = self.bin(lir::BinKind::Shl, r, three);
                let base = self.convert(LTy::I64, data);
                let addr = self.bin(lir::BinKind::Add, base, off);
                (self.convert(LTy::Ptr, addr), 0)
            }
        }
    }

    /// `obj != null` and, for lists, `0 <= idx < len`: the cases the inline path handles.
    fn slot_ok(&mut self, obj: Reg, idx: Slot, bounds: bool) -> Reg {
        if std::mem::take(&mut self.nonnull) {
            if let Slot::Const(_) = idx {
                return self.int(LTy::I8, 1);
            }
        }
        let excl = std::mem::take(&mut self.excl);
        let zero = self.null();
        let live = self.reg(LTy::I8);
        self.emit(Inst::ICmp {
            dst: live,
            cmp: lir::Cmp::Ne,
            lhs: obj,
            rhs: zero,
        });
        let (Slot::Dyn(i) | Slot::Byte(i)) = idx else {
            return live;
        };
        if !bounds {
            return live;
        }
        // The length is only read if the object exists, so test that first.
        let ok = self.new_local(&Ty::Bool);
        let f = self.int(LTy::I8, 0);
        self.emit(Inst::StoreLocal { local: ok, src: f });
        self.when(live, |h| {
            let len = h.reg(LTy::I64);
            h.emit(Inst::Load {
                dst: len,
                ty: LTy::I64,
                base: obj,
                offset: lir::obj::LEN,
            });
            let z = h.int(LTy::I64, 0);
            let ge = h.reg(LTy::I8);
            h.emit(Inst::ICmp {
                dst: ge,
                cmp: lir::Cmp::Ge,
                lhs: i,
                rhs: z,
            });
            let lt = h.reg(LTy::I8);
            h.emit(Inst::ICmp {
                dst: lt,
                cmp: lir::Cmp::Lt,
                lhs: i,
                rhs: len,
            });
            let mut both = h.bin(lir::BinKind::And, ge, lt);
            if excl {
                // Unshared: no other task can see this list.
                let fl = h.reg(LTy::I8);
                h.emit(Inst::Load {
                    dst: fl,
                    ty: LTy::I8,
                    base: obj,
                    offset: lir::obj::FLAGS,
                });
                let bit = h.int(LTy::I8, lir::obj::SHARED);
                let masked = h.bin(lir::BinKind::And, fl, bit);
                let zero = h.int(LTy::I8, 0);
                let alone = h.reg(LTy::I8);
                h.emit(Inst::ICmp {
                    dst: alone,
                    cmp: lir::Cmp::Eq,
                    lhs: masked,
                    rhs: zero,
                });
                both = h.bin(lir::BinKind::And, both, alone);
            }
            h.emit(Inst::StoreLocal {
                local: ok,
                src: both,
            });
        });
        self.load_local(ok)
    }

    /// Read a record field or list element without calling the runtime when it is safe to.
    /// A null object or a bad index takes the slow path, which raises the usual error.
    fn fast_get(&mut self, obj: Reg, idx: Slot, ty: &Ty, bounds: bool) -> V {
        let borrow = std::mem::take(&mut self.borrow);
        let nn = std::mem::take(&mut self.nonnull);
        if nn && matches!(idx, Slot::Const(_)) {
            // Statically a non-null record: one load in straight-line code.
            let (base, off) = self.slot_addr(obj, idx);
            let v = if matches!(ty, Ty::Float | Ty::Float32) {
                let raw = self.reg(LTy::F64);
                self.emit(Inst::Load {
                    dst: raw,
                    ty: LTy::F64,
                    base,
                    offset: off,
                });
                self.convert(val_ty(ty), raw)
            } else {
                let raw = self.reg(LTy::I64);
                self.emit(Inst::Load {
                    dst: raw,
                    ty: LTy::I64,
                    base,
                    offset: off,
                });
                self.convert(val_ty(ty), raw)
            };
            if ty.managed() && !borrow {
                self.emit(Inst::Retain { value: v });
            }
            return if borrow {
                Some(v)
            } else {
                self.owned(ty, Some(v))
            };
        }
        self.nonnull = nn;
        let out = self.new_local(ty);
        let ok = self.slot_ok(obj, idx, bounds);
        let bad = self.not(ok);
        self.when(ok, |h| {
            let (base, off) = h.slot_addr(obj, idx);
            let v = if matches!(ty, Ty::Float | Ty::Float32) {
                let raw = h.reg(LTy::F64);
                h.emit(Inst::Load {
                    dst: raw,
                    ty: LTy::F64,
                    base,
                    offset: off,
                });
                h.convert(val_ty(ty), raw)
            } else if matches!(idx, Slot::Byte(_)) {
                let raw = h.reg(LTy::I8);
                h.emit(Inst::Load {
                    dst: raw,
                    ty: LTy::I8,
                    base,
                    offset: off,
                });
                raw
            } else {
                let raw = h.reg(LTy::I64);
                h.emit(Inst::Load {
                    dst: raw,
                    ty: LTy::I64,
                    base,
                    offset: off,
                });
                h.convert(val_ty(ty), raw)
            };
            if ty.managed() && !borrow {
                h.emit(Inst::Retain { value: v });
            }
            h.emit(Inst::StoreLocal { local: out, src: v });
        });
        self.when(bad, |h| {
            let i = match idx {
                Slot::Const(i) => h.idx(i as i64),
                Slot::Dyn(r) | Slot::Byte(r) => r,
            };
            let v = if matches!(ty, Ty::Float | Ty::Float32) {
                h.rt("hb_get_float", &[obj, i])
                    .map(|f| h.convert(val_ty(ty), f))
            } else {
                let retain = h.int(LTy::I32, (ty.managed() && !borrow) as i64);
                h.rt("hb_get", &[obj, i, retain])
                    .map(|raw| h.convert(val_ty(ty), raw))
            };
            if let Some(v) = v {
                h.emit(Inst::StoreLocal { local: out, src: v });
            }
            h.check();
        });
        let v = self.load_local(out);
        if borrow {
            return Some(v);
        }
        self.owned(ty, Some(v))
    }

    /// Store a scalar into a record field or list element (managed values go to the runtime,
    /// which does the reference counting).
    fn fast_set(&mut self, obj: Reg, idx: Slot, ty: &Ty, v: Reg, bounds: bool) {
        let nn = std::mem::take(&mut self.nonnull);
        if ty.managed() {
            let slow = |h: &mut Self| {
                let i = match idx {
                    Slot::Const(i) => h.idx(i as i64),
                    Slot::Dyn(r) | Slot::Byte(r) => r,
                };
                h.rt_do("hb_set_ref", &[obj, i, v]);
                h.check();
            };
            if self.opts.threads {
                return slow(self);
            }
            // Single-threaded: swap the pointer and move one reference, inline.
            let body = |h: &mut Self| {
                let (base, off) = h.slot_addr(obj, idx);
                // Registers both objects with the cycle collector when needed.
                h.rt_do("hb_note_store", &[obj, v]);
                let old = h.reg(LTy::I64);
                h.emit(Inst::Load {
                    dst: old,
                    ty: LTy::I64,
                    base,
                    offset: off,
                });
                let oldp = h.convert(LTy::Ptr, old);
                let new = h.convert(LTy::I64, v);
                h.emit(Inst::Retain { value: v });
                h.emit(Inst::Store {
                    ty: LTy::I64,
                    base,
                    offset: off,
                    src: new,
                });
                h.emit(Inst::Release { value: oldp });
            };
            if nn && matches!(idx, Slot::Const(_)) {
                // Statically a non-null record: no check, no branch.
                return body(self);
            }
            self.nonnull = nn;
            let ok = self.slot_ok(obj, idx, matches!(idx, Slot::Dyn(_) | Slot::Byte(_)));
            let bad = self.not(ok);
            self.when(ok, body);
            self.when(bad, |h| slow(h));
            return;
        }
        let float = matches!(ty, Ty::Float | Ty::Float32);
        let _ = std::mem::take(&mut self.borrow);
        let body = |h: &mut Self| {
            let (base, off) = h.slot_addr(obj, idx);
            let (sty, val) = if float {
                (LTy::F64, h.convert(LTy::F64, v))
            } else if matches!(idx, Slot::Byte(_)) {
                (LTy::I8, h.convert(LTy::I8, v))
            } else {
                (LTy::I64, h.convert(LTy::I64, v))
            };
            h.emit(Inst::Store {
                ty: sty,
                base,
                offset: off,
                src: val,
            });
        };
        if nn && matches!(idx, Slot::Const(_)) {
            return body(self);
        }
        self.nonnull = nn;
        let ok = self.slot_ok(obj, idx, bounds);
        let bad = self.not(ok);
        self.when(ok, body);
        self.when(bad, |h| {
            let i = match idx {
                Slot::Const(i) => h.idx(i as i64),
                Slot::Dyn(r) | Slot::Byte(r) => r,
            };
            if float {
                let f = h.convert(LTy::F64, v);
                h.rt_do("hb_set_float", &[obj, i, f]);
            } else {
                let w = h.convert(LTy::I64, v);
                h.rt_do("hb_set", &[obj, i, w]);
            }
            h.check();
        });
    }

    /// `push` of a plain value while the list has spare room: two stores, no call. (With tasks
    /// running, only while no other task can see the list.)
    fn push_inline(&mut self, list: Reg, ty: &Ty, v: Reg, slow: impl FnOnce(&mut Self)) {
        let len = self.reg(LTy::I64);
        self.emit(Inst::Load {
            dst: len,
            ty: LTy::I64,
            base: list,
            offset: lir::obj::LEN,
        });
        let cap = self.reg(LTy::I64);
        self.emit(Inst::Load {
            dst: cap,
            ty: LTy::I64,
            base: list,
            offset: lir::obj::CAP,
        });
        let room = self.reg(LTy::I8);
        self.emit(Inst::ICmp {
            dst: room,
            cmp: lir::Cmp::Lt,
            lhs: len,
            rhs: cap,
        });
        let mut fast = room;
        if self.opts.threads {
            let fl = self.reg(LTy::I8);
            self.emit(Inst::Load {
                dst: fl,
                ty: LTy::I8,
                base: list,
                offset: lir::obj::FLAGS,
            });
            let bit = self.int(LTy::I8, lir::obj::SHARED);
            let masked = self.bin(lir::BinKind::And, fl, bit);
            let zero = self.int(LTy::I8, 0);
            let alone = self.reg(LTy::I8);
            self.emit(Inst::ICmp {
                dst: alone,
                cmp: lir::Cmp::Eq,
                lhs: masked,
                rhs: zero,
            });
            fast = self.bin(lir::BinKind::And, room, alone);
        }
        let bytes = *ty == Ty::Bool;
        let float = matches!(ty, Ty::Float | Ty::Float32);
        let (sty, val) = if float {
            (LTy::F64, self.convert(LTy::F64, v))
        } else if bytes {
            (LTy::I8, self.convert(LTy::I8, v))
        } else {
            (LTy::I64, self.convert(LTy::I64, v))
        };
        let not_fast = self.not(fast);
        self.when(fast, |h| {
            let (base, off) = h.slot_addr(
                list,
                if bytes {
                    Slot::Byte(len)
                } else {
                    Slot::Dyn(len)
                },
            );
            h.emit(Inst::Store {
                ty: sty,
                base,
                offset: off,
                src: val,
            });
            let one = h.int(LTy::I64, 1);
            let n = h.bin(lir::BinKind::Add, len, one);
            h.emit(Inst::Store {
                ty: LTy::I64,
                base: list,
                offset: lir::obj::LEN,
                src: n,
            });
        });
        self.when(not_fast, slow);
    }

    /// An element or field read whose result can be used without owning it.
    fn reads_through(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Index { list, .. } => !matches!(list.ty, Ty::Map(..)),
            ExprKind::Field { .. } => true,
            _ => false,
        }
    }

    /// No calls and no stores: evaluating it cannot free anything a borrowed pointer refers to.
    fn pure(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Local(_)
            | ExprKind::Global(_) => true,
            ExprKind::Binary { lhs, rhs, .. } => Self::pure(lhs) && Self::pure(rhs),
            ExprKind::Unary { operand, .. } => Self::pure(operand),
            ExprKind::Field { object, .. } => Self::pure(object),
            ExprKind::Index { list, index } => {
                !matches!(list.ty, Ty::Map(..)) && Self::pure(list) && Self::pure(index)
            }
            _ => false,
        }
    }

    fn list_push(&mut self, list: Reg, ty: &Ty, v: Reg) {
        match ty {
            t if !t.managed() => {
                let float = matches!(ty, Ty::Float | Ty::Float32);
                self.push_inline(list, ty, v, |h| {
                    if float {
                        let f = h.convert(LTy::F64, v);
                        h.rt_do("hb_push_float", &[list, f]);
                    } else {
                        let i = h.convert(LTy::I64, v);
                        h.rt_do("hb_push", &[list, i]);
                    }
                });
            }
            t if t.managed() => self.rt_do("hb_push_ref", &[list, v]),
            Ty::Float | Ty::Float32 => {
                let f = self.convert(LTy::F64, v);
                self.rt_do("hb_push_float", &[list, f]);
            }
            _ => {
                let i = self.convert(LTy::I64, v);
                self.rt_do("hb_push", &[list, i]);
            }
        }
    }

    fn map_key(&mut self, key: &Ty, r: Reg) -> (Reg, Reg) {
        let word = self.convert(LTy::I64, r);
        let kind = self.idx((*key == Ty::Str) as i64);
        (word, kind)
    }

    fn new_map(&mut self, key: &Ty, val: &Ty) -> V {
        let k = self.int(LTy::I32, (*key == Ty::Str) as i64);
        let v = self.int(
            LTy::I32,
            if *val == Ty::Bool {
                2
            } else {
                val.managed() as i64
            },
        );
        let m = self.rt("hb_map_new", &[k, v]);
        self.owned(&Ty::Map(Box::new(key.clone()), Box::new(val.clone())), m)
    }

    fn map_get_val(&mut self, m: Reg, key: &Ty, k: Reg, val: &Ty) -> V {
        let (kw, kind) = self.map_key(key, k);
        match val {
            Ty::Float | Ty::Float32 => {
                let f = self.rt("hb_map_get_f", &[m, kw, kind])?;
                Some(self.convert(val_ty(val), f))
            }
            t => {
                let retain = self.int(LTy::I32, t.managed() as i64);
                let raw = self.rt("hb_map_get", &[m, kw, kind, retain])?;
                let v = self.convert(val_ty(val), raw);
                self.owned(val, Some(v))
            }
        }
    }

    fn map_set_val(&mut self, m: Reg, key: &Ty, k: Reg, val: &Ty, v: Reg) {
        let (kw, kind) = self.map_key(key, k);
        match val {
            t if t.managed() => self.rt_do("hb_map_set_ref", &[m, kw, kind, v]),
            Ty::Float | Ty::Float32 => {
                let f = self.convert(LTy::F64, v);
                self.rt_do("hb_map_set_f", &[m, kw, kind, f]);
            }
            _ => {
                let i = self.convert(LTy::I64, v);
                self.rt_do("hb_map_set", &[m, kw, kind, i]);
            }
        }
    }

    fn elem_slot(&self, elem: &Ty, i: Reg) -> Slot {
        if *elem == Ty::Bool {
            Slot::Byte(i)
        } else {
            Slot::Dyn(i)
        }
    }

    fn new_list(&mut self, elem: &Ty) -> V {
        let m = self.int(
            LTy::I32,
            if *elem == Ty::Bool {
                2
            } else {
                elem.managed() as i64
            },
        );
        let l = self.rt("hb_alloc_list", &[m]);
        self.owned(&Ty::List(Box::new(elem.clone())), l)
    }

    fn idx(&mut self, i: i64) -> Reg {
        self.int(LTy::I64, i)
    }

    fn to_text(&mut self, v: Reg, ty: &Ty) -> V {
        let s = match ty {
            Ty::Int => self.rt("hb_str_from_int", &[v]),
            Ty::Float => self.rt("hb_str_from_float", &[v]),
            Ty::Bool => self.rt("hb_str_from_bool", &[v]),
            Ty::Int32 | Ty::Ptr | Ty::CStr => {
                let i = self.convert(LTy::I64, v);
                self.rt("hb_str_from_int", &[i])
            }
            Ty::Float32 => {
                let f = self.convert(LTy::F64, v);
                self.rt("hb_str_from_float", &[f])
            }
            Ty::Str => {
                self.emit(Inst::Retain { value: v });
                Some(v)
            }
            Ty::Opt(inner) if **inner == Ty::Str => self.rt("hb_str_or_nothing", &[v]),
            Ty::Opt(inner) => {
                let out = self.temp_local(&Ty::Str);
                let z = self.null();
                self.emit(Inst::StoreLocal { local: out, src: z });
                let null = self.null();
                let is_some = self.reg(LTy::I8);
                self.emit(Inst::ICmp {
                    dst: is_some,
                    cmp: lir::Cmp::Ne,
                    lhs: v,
                    rhs: null,
                });
                let (some_b, none_b, join) = (self.new_block(), self.new_block(), self.new_block());
                self.term(Terminator::BrIf {
                    cond: is_some,
                    then: BlockId(some_b as u32),
                    otherwise: BlockId(none_b as u32),
                });
                self.switch(some_b);
                let idx0 = self.idx(0);
                let raw = self.slot_get(v, idx0, inner);
                if let Some(raw) = raw {
                    let text = self.to_text(raw, inner);
                    if let Some(text) = text {
                        self.store(Place::Local(out), &Ty::Str, Some(text));
                    }
                }
                self.term(Terminator::Br(BlockId(join as u32)));
                self.switch(none_b);
                let n = self.rt("hb_nothing", &[]);
                if let Some(n) = n {
                    self.emit(Inst::StoreLocal { local: out, src: n });
                }
                self.term(Terminator::Br(BlockId(join as u32)));
                self.switch(join);
                let r = self.load_local(out);
                return Some(r);
            }
            _ => self.rt("hb_nothing", &[]),
        };
        self.owned(&Ty::Str, s)
    }

    fn expr(&mut self, x: &Expr) -> V {
        let ty = x.ty.clone();
        match &x.kind {
            ExprKind::Int(i) => Some(self.int(val_ty(&ty), *i)),
            ExprKind::Float(f) => {
                let r = self.float(*f);
                Some(self.convert(val_ty(&ty), r))
            }
            ExprKind::Bool(b) => Some(self.int(LTy::I8, *b as i64)),
            ExprKind::Nil => Some(self.null()),
            ExprKind::Str(s) => self.string_lit(s),
            ExprKind::Local(n) => match self.p.vars.get(n).cloned() {
                Some((l, _)) => Some(self.load_local(l)),
                None => {
                    self.err(format!("unknown local '{n}'"));
                    None
                }
            },
            ExprKind::Global(n) => match self.global_ix.get(n).copied() {
                Some(g) => Some(self.place_load(Place::Global(g), &ty)),
                None => {
                    self.err(format!("unknown global '{n}'"));
                    None
                }
            },
            ExprKind::Convert(e) => {
                let v = self.expr(e)?;
                Some(self.convert(val_ty(&ty), v))
            }
            ExprKind::Some(e) => {
                let inner = e.ty.clone();
                let v = self.expr(e)?;
                if inner.managed() {
                    return Some(v);
                }
                let (n, m) = (self.idx(1), self.idx(0));
                let rec = self.rt("hb_alloc_record", &[n, m]);
                let b = self.owned(&ty, rec)?;
                self.init_slot(b, 0, &inner, v);
                Some(b)
            }
            ExprKind::Unbox(e) => {
                let v = self.expr(e)?;
                if ty.managed() {
                    Some(v)
                } else {
                    let i0 = self.idx(0);
                    self.slot_get(v, i0, &ty)
                }
            }
            ExprKind::Wallah(e) => {
                let v = self.expr(e)?;
                let name = match &e.kind {
                    ExprKind::Local(n) | ExprKind::Global(n) => {
                        n.split('.').next().unwrap_or(n).to_string()
                    }
                    _ => "value".to_string(),
                };
                let null = self.null();
                let isnil = self.reg(LTy::I8);
                self.emit(Inst::ICmp {
                    dst: isnil,
                    cmp: lir::Cmp::Eq,
                    lhs: v,
                    rhs: null,
                });
                self.when(isnil, |h| {
                    if let Some(lit) = h.string_lit(&name) {
                        h.rt_do("hb_kaffarah_panic", &[lit]);
                    }
                    h.term(Terminator::Unreachable);
                });
                if ty.managed() {
                    Some(v)
                } else {
                    let i0 = self.idx(0);
                    self.slot_get(v, i0, &ty)
                }
            }
            ExprKind::Unary { op, operand } => {
                let v = self.expr(operand)?;
                match op {
                    UnOp::Neg => {
                        let z = self.zero(val_ty(&ty));
                        let kind = if ty == Ty::Float || ty == Ty::Float32 {
                            lir::BinKind::FSub
                        } else {
                            lir::BinKind::Sub
                        };
                        Some(self.bin(kind, z, v))
                    }
                    UnOp::Not => Some(self.not(v)),
                    UnOp::BitNot => {
                        let m = self.int(LTy::I64, -1);
                        Some(self.bin(lir::BinKind::Xor, v, m))
                    }
                }
            }
            ExprKind::Binary {
                op: op @ (BinOp::And | BinOp::Or),
                lhs,
                rhs,
            } => {
                let first = self.expr(lhs)?;
                let t = self.new_local(&Ty::Bool);
                self.emit(Inst::StoreLocal {
                    local: t,
                    src: first,
                });
                let cond = if *op == BinOp::And {
                    first
                } else {
                    self.not(first)
                };
                self.when(cond, |h| {
                    if let Some(second) = h.expr(rhs) {
                        h.emit(Inst::StoreLocal {
                            local: t,
                            src: second,
                        });
                    }
                });
                Some(self.load_local(t))
            }
            ExprKind::Binary { op, lhs, rhs } => self.binary(*op, lhs, rhs, &ty),
            ExprKind::Concat(parts) => {
                let mut acc: V = None;
                for p in parts {
                    let v = self.expr(p)?;
                    acc = Some(match acc {
                        None => v,
                        Some(l) => {
                            let c = self.rt("hb_str_concat", &[l, v])?;
                            self.owned(&Ty::Str, Some(c))?
                        }
                    });
                }
                acc
            }
            ExprKind::ToStr(e) => {
                let from = e.ty.clone();
                let v = self.expr(e)?;
                self.to_text(v, &from)
            }
            ExprKind::ToCStr(e) => {
                let v = self.expr(e)?;
                // Keep the string alive until the statement (and so the C call) is over.
                self.emit(Inst::Retain { value: v });
                self.owned(&Ty::Str, Some(v))?;
                self.rt("hb_str_to_cstr", &[v])
            }
            ExprKind::List(items) => {
                let Ty::List(elem) = &ty else { return None };
                let l = self.new_list(elem)?;
                for item in items {
                    if let Some(v) = self.expr(item) {
                        self.list_push(l, elem, v);
                    }
                }
                Some(l)
            }
            ExprKind::MapLit(items) => {
                let Ty::Map(kt, vt) = &ty else { return None };
                let m = self.new_map(kt, vt)?;
                for pair in items.chunks(2) {
                    if let (Some(k), Some(v)) = (self.expr(&pair[0]), self.expr(&pair[1])) {
                        self.map_set_val(m, kt, k, vt, v);
                    }
                }
                Some(m)
            }
            ExprKind::Index { list, index } if matches!(list.ty, Ty::Map(..)) => {
                let Ty::Map(kt, _) = list.ty.clone() else {
                    return None;
                };
                let m = self.expr(list)?;
                let k = self.expr(index)?;
                let v = self.map_get_val(m, &kt, k, &ty);
                self.check();
                v
            }
            ExprKind::Index { list, index } => {
                let borrow = std::mem::take(&mut self.borrow_for) == x as *const Expr as usize
                    && !self.opts.threads;
                if !self.opts.threads
                    && list.ty.managed()
                    && Self::reads_through(list)
                    && Self::pure(index)
                {
                    self.borrow_for = &**list as *const Expr as usize;
                }
                let l = self.expr(list)?;
                self.borrow_for = 0;
                let i = self.expr(index)?;
                if !self.opts.threads || !ty.managed() {
                    self.excl = self.opts.threads;
                    self.borrow = borrow;
                    return self.fast_get(l, self.elem_slot(&ty, i), &ty, true);
                }
                let v = self.slot_get(l, i, &ty);
                self.check();
                v
            }
            ExprKind::Field { object, index } => {
                let borrow = std::mem::take(&mut self.borrow_for) == x as *const Expr as usize
                    && !self.opts.threads;
                if !self.opts.threads && object.ty.managed() && Self::reads_through(object) {
                    self.borrow_for = &**object as *const Expr as usize;
                }
                let o = self.expr(object)?;
                self.borrow_for = 0;
                self.nonnull = !self.opts.relax && matches!(object.ty, Ty::Rec(_));
                self.borrow = borrow;
                self.fast_get(o, Slot::Const(*index as usize), &ty, false)
            }
            ExprKind::New { record, fields } => {
                let Some(ftys) = self.records.get(record).cloned() else {
                    self.err(format!("unknown record '{record}'"));
                    return None;
                };
                let values: Vec<V> = fields.iter().map(|f| self.expr(f)).collect();
                let mask = ftys
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| t.managed())
                    .fold(0i64, |m, (i, _)| m | 1 << i);
                let (n, m) = (self.idx(ftys.len() as i64), self.idx(mask));
                let rec = self.rt("hb_alloc_record", &[n, m]);
                let obj = self.owned(&ty, rec)?;
                for (i, (v, t)) in values.into_iter().zip(&ftys).enumerate() {
                    if let Some(v) = v {
                        self.init_slot(obj, i, t, v);
                    }
                }
                Some(obj)
            }
            ExprKind::Call { callee, args } => self.call(callee, args, &ty),
            ExprKind::Spawn { func, args } => self.spawn(func, args, &ty),
            ExprKind::Await(t) => {
                let task = self.expr(t)?;
                self.join(task, &ty)
            }
            ExprKind::Parallel(items) => {
                let started: Vec<(Reg, Ty)> = items
                    .iter()
                    .filter_map(|k| {
                        let Ty::Task(r) = &k.ty else { return None };
                        self.expr(k).map(|t| (t, (**r).clone()))
                    })
                    .collect();
                // Wait for everybody before looking at any error.
                for (t, _) in &started {
                    self.rt_do("hb_join", &[*t]);
                }
                let list = match &ty {
                    Ty::List(elem) => self.new_list(elem).map(|l| (l, (**elem).clone())),
                    _ => None,
                };
                for (t, r) in started {
                    let v = self.join(t, &r);
                    if let (Some((l, elem)), Some(v)) = (&list, v) {
                        self.list_push(*l, elem, v);
                    }
                }
                list.map(|l| l.0)
            }
            ExprKind::Wasta(e) => {
                self.rt_do("hb_wasta", &[]);
                self.p.wasta += 1;
                let v = self.expr(e);
                self.p.wasta -= 1;
                v
            }
        }
    }

    fn binary(&mut self, op: BinOp, lhs: &Expr, rhs: &Expr, ty: &Ty) -> V {
        let (lt, rt) = (lhs.ty.clone(), rhs.ty.clone());
        let l = self.expr(lhs)?;
        let r = self.expr(rhs)?;
        let float = matches!(ty, Ty::Float | Ty::Float32);
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                use lir::BinKind::*;
                let kind = match (op, float) {
                    (BinOp::Add, false) => Add,
                    (BinOp::Sub, false) => Sub,
                    (BinOp::Mul, false) => Mul,
                    (BinOp::Add, true) => FAdd,
                    (BinOp::Sub, true) => FSub,
                    _ => FMul,
                };
                Some(self.bin(kind, l, r))
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                use lir::BinKind::*;
                let kind = match op {
                    BinOp::BitAnd => And,
                    BinOp::BitOr => Or,
                    BinOp::BitXor => Xor,
                    BinOp::Shl => Shl,
                    _ => Shr,
                };
                Some(self.bin(kind, l, r))
            }
            BinOp::Div | BinOp::Mod => Some(self.divide(op == BinOp::Mod, float, l, r)?),
            _ => {
                let stringy = |t: &Ty| *t == Ty::Str || matches!(t, Ty::Opt(i) if **i == Ty::Str);
                let cmp = match op {
                    BinOp::Eq => lir::Cmp::Eq,
                    BinOp::Ne => lir::Cmp::Ne,
                    BinOp::Lt => lir::Cmp::Lt,
                    BinOp::Le => lir::Cmp::Le,
                    BinOp::Gt => lir::Cmp::Gt,
                    _ => lir::Cmp::Ge,
                };
                if matches!(op, BinOp::Eq | BinOp::Ne) && stringy(&lt) && stringy(&rt) {
                    let eq = self.rt("hb_str_eq", &[l, r])?;
                    return Some(if op == BinOp::Eq { eq } else { self.not(eq) });
                }
                if lt == Ty::Str && rt == Ty::Str {
                    let c = self.rt("hb_str_cmp", &[l, r])?;
                    let z = self.zero(LTy::I64);
                    let dst = self.reg(LTy::I8);
                    self.emit(Inst::ICmp {
                        dst,
                        cmp,
                        lhs: c,
                        rhs: z,
                    });
                    return Some(dst);
                }
                let dst = self.reg(LTy::I8);
                if matches!(lt, Ty::Float | Ty::Float32) {
                    self.emit(Inst::FCmp {
                        dst,
                        cmp,
                        lhs: l,
                        rhs: r,
                    });
                } else {
                    self.emit(Inst::ICmp {
                        dst,
                        cmp,
                        lhs: l,
                        rhs: r,
                    });
                }
                Some(dst)
            }
        }
    }

    /// The value of `r` if it was just made by a constant in the current block.
    fn const_int(&self, r: Reg) -> Option<i64> {
        self.p.blocks[self.p.cur]
            .0
            .iter()
            .rev()
            .take(16)
            .find_map(|i| match i {
                Inst::ConstInt { dst, value, .. } if *dst == r => Some(*value),
                _ => None,
            })
    }

    fn const_float(&self, r: Reg) -> Option<f64> {
        self.p.blocks[self.p.cur]
            .0
            .iter()
            .rev()
            .take(16)
            .find_map(|i| match i {
                Inst::ConstFloat { dst, value, .. } if *dst == r => Some(*value),
                _ => None,
            })
    }

    /// Division and remainder. Only a zero divisor (an error) or -1 (can overflow) need the
    /// runtime; everything else is one machine instruction, inline.
    fn divide(&mut self, modulo: bool, float: bool, l: Reg, r: Reg) -> V {
        if float {
            if self
                .const_float(r)
                .is_some_and(|d| d != 0.0 && d.is_finite())
            {
                return Some(self.bin(lir::BinKind::FDiv, l, r));
            }
            // Inline unless the divisor is zero; the runtime call raises the error.
            let out = self.new_local(&Ty::Float);
            let z = self.reg(LTy::F64);
            self.emit(Inst::ConstFloat {
                dst: z,
                ty: LTy::F64,
                value: 0.0,
            });
            let is_zero = self.reg(LTy::I8);
            self.emit(Inst::FCmp {
                dst: is_zero,
                cmp: lir::Cmp::Eq,
                lhs: r,
                rhs: z,
            });
            let fine = self.not(is_zero);
            self.when(fine, |h| {
                let v = h.bin(lir::BinKind::FDiv, l, r);
                h.emit(Inst::StoreLocal { local: out, src: v });
            });
            self.when(is_zero, |h| {
                if let Some(v) = h.rt("hb_div_float", &[l, r]) {
                    h.emit(Inst::StoreLocal { local: out, src: v });
                }
                h.check();
            });
            return Some(self.load_local(out));
        }
        let kind = if modulo {
            lir::BinKind::SRem
        } else {
            lir::BinKind::SDiv
        };
        if self.const_int(r).is_some_and(|d| d != 0 && d != -1) {
            return Some(self.bin(kind, l, r));
        }
        let slow = if modulo { "hb_mod_int" } else { "hb_div_int" };
        let out = self.new_local(&Ty::Int);
        let zero = self.int(LTy::I64, 0);
        let minus = self.int(LTy::I64, -1);
        let is_zero = self.reg(LTy::I8);
        self.emit(Inst::ICmp {
            dst: is_zero,
            cmp: lir::Cmp::Eq,
            lhs: r,
            rhs: zero,
        });
        let is_minus = self.reg(LTy::I8);
        self.emit(Inst::ICmp {
            dst: is_minus,
            cmp: lir::Cmp::Eq,
            lhs: r,
            rhs: minus,
        });
        let bad = self.bin(lir::BinKind::Or, is_zero, is_minus);
        let fine = self.not(bad);
        self.when(fine, |h| {
            let v = h.bin(kind, l, r);
            h.emit(Inst::StoreLocal { local: out, src: v });
        });
        self.when(bad, |h| {
            if let Some(v) = h.rt(slow, &[l, r]) {
                h.emit(Inst::StoreLocal { local: out, src: v });
            }
            h.check();
        });
        Some(self.load_local(out))
    }

    fn call(&mut self, callee: &Callee, args: &[Expr], ty: &Ty) -> V {
        match callee {
            Callee::User(name) => {
                let vals: Vec<Reg> = args.iter().filter_map(|a| self.expr(a)).collect();
                let Some((ptys, _)) = self.procs.get(name).cloned() else {
                    self.err(format!("call to unknown function '{name}'"));
                    return None;
                };
                let want: Vec<LTy> = ptys.iter().map(val_ty).collect();
                let got: Vec<LTy> = vals
                    .iter()
                    .map(|r| self.p.reg_types[r.0 as usize])
                    .collect();
                if want != got {
                    self.err(format!("call to '{name}' wants {want:?}, got {got:?}"));
                }
                let ret = lty(ty);
                let dst = ret.map(|t| self.reg(t));
                if self.imported.contains(name) {
                    let sig = Signature {
                        name: format!("fn.{name}"),
                        params: want.clone(),
                        ret,
                    };
                    self.extern_procs.insert(sig.name.clone(), sig);
                }
                self.emit(Inst::Call {
                    dst,
                    callee: lir::Callee::Internal(format!("fn.{name}")),
                    args: vals,
                    ret,
                });
                let v = self.owned(ty, dst);
                self.check();
                v
            }
            Callee::Foreign(name) => {
                let mut vals: Vec<Reg> = args.iter().filter_map(|a| self.expr(a)).collect();
                let Some(f) = self.foreign.get(name).copied() else {
                    self.err(format!("call to unknown C function '{name}'"));
                    return None;
                };
                // C's default argument promotions for the `...` part: bytes and bools become int.
                for i in f.params.len()..vals.len() {
                    if self.p.reg_types[vals[i].0 as usize] == LTy::I8 {
                        let w = self.reg(LTy::I32);
                        self.emit(Inst::Convert {
                            dst: w,
                            to: LTy::I32,
                            src: vals[i],
                        });
                        vals[i] = w;
                    }
                }
                let sig = Signature {
                    name: name.clone(),
                    params: f.params.iter().map(|p| val_ty(&p.ty)).collect(),
                    ret: lty(&f.ret),
                };
                if !self.libs.contains(&f.lib) {
                    self.libs.push(f.lib.clone());
                }
                self.ajnabi.entry(name.clone()).or_insert(AjnabiImport {
                    lib: f.lib.clone(),
                    sig: sig.clone(),
                });
                let dst = sig.ret.map(|t| self.reg(t));
                self.emit(Inst::Call {
                    dst,
                    callee: lir::Callee::Ajnabi {
                        lib: f.lib.clone(),
                        symbol: name.clone(),
                    },
                    args: vals,
                    ret: sig.ret,
                });
                dst
            }
            Callee::Builtin(name) => self.builtin(name, args, ty),
        }
    }

    fn builtin(&mut self, name: &str, args: &[Expr], ty: &Ty) -> V {
        let types: Vec<Ty> = args.iter().map(|a| a.ty.clone()).collect();
        let vals: Vec<V> = args.iter().map(|a| self.expr(a)).collect();
        let a: Vec<Reg> = vals.iter().flatten().copied().collect();
        if a.len() != args.len() {
            return None;
        }
        let (rt, raises) = match name {
            "YallaSay" => ("hb_println", false),
            "Sawal" => ("hb_read_line", false),
            "ChillHabibi" => ("hb_sleep_ms", false),
            "BargainDown" => ("hb_bargain", true),
            "Naseeb" => ("hb_naseeb", false),
            "HabibiComeToPort" => ("hb_serve_port", true),
            "len" if matches!(types[0], Ty::Map(..)) => ("hb_map_len", false),
            "len" => ("hb_len", false),
            "toInt" if types[0] == Ty::Str => ("hb_to_int", true),
            "Mabrook" => ("hb_mabrook", false),
            "Dice" => ("hb_dice", true),
            "shout" => ("hb_upper", false),
            "whisper" => ("hb_lower", false),
            "slice" => ("hb_slice", false),
            "split" => ("hb_split", true),
            "join" => ("hb_join_text", false),
            "echo" => ("hb_echo", true),
            "has" if !matches!(types[0], Ty::Map(..)) => ("hb_has", false),
            "vipdiv" | "vipmod" => {
                let float = matches!(ty, Ty::Float);
                return self
                    .divide(name == "vipmod", float, a[0], a[1])
                    .and_then(|v| self.owned(ty, Some(v)));
            }
            "TrustButVerify" => {
                let (c, m) = (a[0], a[1]);
                let bad = self.not(c);
                self.when(bad, |h| h.rt_do("hb_distrust", &[m]));
                self.check();
                return None;
            }
            "pop" | "removeAt" | "insert" | "clear" | "reverse" | "sort" | "extend"
            | "contains" => {
                return self.list_method(name, &types, &a, ty);
            }
            "indexOf" if matches!(types[0], Ty::List(_)) => {
                return self.list_method(name, &types, &a, ty);
            }
            "has" if matches!(types[0], Ty::Map(..)) => {
                let Ty::Map(kt, _) = types[0].clone() else {
                    return None;
                };
                let (kw, kind) = self.map_key(&kt, a[1]);
                return self.rt("hb_map_has", &[a[0], kw, kind]);
            }
            "del" => {
                let Ty::Map(kt, _) = types[0].clone() else {
                    return None;
                };
                let (kw, kind) = self.map_key(&kt, a[1]);
                self.rt_do("hb_map_del", &[a[0], kw, kind]);
                return None;
            }
            "keys" | "values" => {
                let l = self.rt(
                    if name == "keys" {
                        "hb_map_keys"
                    } else {
                        "hb_map_values"
                    },
                    &a,
                );
                return self.owned(ty, l);
            }
            "push" => {
                self.list_push(a[0], &types[1], a[1]);
                return None;
            }
            "toFloat" if types.len() == 1 && types[0] == Ty::Int => {
                let d = self.convert(LTy::F64, a[0]);
                return self.owned(ty, Some(d));
            }
            "toInt" if types.len() == 1 && types[0] == Ty::Float => {
                let d = self.convert(LTy::I64, a[0]);
                return self.owned(ty, Some(d));
            }
            "sqrt" if types.len() == 1 && types[0] == Ty::Float => {
                let d = self.reg(LTy::F64);
                self.emit(Inst::FSqrt { dst: d, src: a[0] });
                return self.owned(ty, Some(d));
            }
            // `eval` never survives HaramPolice without Wasta, and does nothing with it.
            _ => match table_spec(name, &types) {
                Some(s) => (s.rt, s.raises),
                None => return None,
            },
        };
        let v = self.rt(rt, &a);
        let v = if lty(ty).is_some() {
            self.owned(ty, v)
        } else {
            None
        };
        if raises {
            self.check();
        }
        v
    }

    /// `pop`, `insert`, `sort`, ... on a list. Elements are 8-byte words; floats and managed
    /// values have their own runtime entry points so ownership and bit patterns stay right.
    fn list_method(&mut self, name: &str, types: &[Ty], a: &[Reg], ty: &Ty) -> V {
        let Ty::List(elem) = &types[0] else {
            return None;
        };
        let float = matches!(**elem, Ty::Float | Ty::Float32);
        let kind = self.idx(match **elem {
            Ty::Float | Ty::Float32 => 1,
            Ty::Str => 2,
            _ => 0,
        });
        let list = a[0];
        match name {
            "clear" | "reverse" => {
                self.rt_do(
                    if name == "clear" {
                        "hb_list_clear"
                    } else {
                        "hb_list_reverse"
                    },
                    &[list],
                );
                None
            }
            "sort" => {
                self.rt_do("hb_list_sort", &[list, kind]);
                None
            }
            "extend" => {
                self.rt_do("hb_list_extend", &[list, a[1]]);
                None
            }
            "insert" => {
                if elem.managed() {
                    self.rt_do("hb_list_insert_ref", &[list, a[1], a[2]]);
                } else if float {
                    let f = self.convert(LTy::F64, a[2]);
                    self.rt_do("hb_list_insert_f", &[list, a[1], f]);
                } else {
                    let i = self.convert(LTy::I64, a[2]);
                    self.rt_do("hb_list_insert", &[list, a[1], i]);
                }
                self.check();
                None
            }
            "contains" | "indexOf" => {
                let found = if float {
                    let f = self.convert(LTy::F64, a[1]);
                    self.rt("hb_list_index_of_f", &[list, f, kind])?
                } else {
                    let i = self.convert(LTy::I64, a[1]);
                    self.rt("hb_list_index_of", &[list, i, kind])?
                };
                if name == "indexOf" {
                    return Some(found);
                }
                let zero = self.int(LTy::I64, 0);
                let r = self.reg(LTy::I8);
                self.emit(Inst::ICmp {
                    dst: r,
                    cmp: lir::Cmp::Ge,
                    lhs: found,
                    rhs: zero,
                });
                Some(r)
            }
            // pop, removeAt: the list hands its reference to us.
            _ => {
                let v = if name == "pop" {
                    if float {
                        self.rt("hb_list_pop_f", &[list])
                    } else {
                        self.rt("hb_list_pop", &[list])
                    }
                } else if float {
                    self.rt("hb_list_remove_at_f", &[list, a[1]])
                } else {
                    self.rt("hb_list_remove_at", &[list, a[1]])
                };
                self.check();
                let v = v?;
                let v = self.convert(val_ty(ty), v);
                self.owned(ty, Some(v))
            }
        }
    }

    /// Spawn function `func` on its own thread. Task layout: result, error, arguments.
    fn spawn(&mut self, func: &str, args: &[Expr], ty: &Ty) -> V {
        let Some((params, ret)) = self.procs.get(func).cloned() else {
            self.err(format!("spawn of unknown function '{func}'"));
            return None;
        };
        let vals: Vec<V> = args.iter().map(|a| self.expr(a)).collect();
        let mut mask: i64 = 2;
        if ret.managed() {
            mask |= 1;
        }
        for (i, t) in params.iter().enumerate() {
            if t.managed() {
                mask |= 1 << (i + 2);
            }
        }
        // Coroutine tasks keep one more slot: the word `await` waits on.
        let extra = if self.opts.coro { 3 } else { 2 };
        let (n, m) = (self.idx(params.len() as i64 + extra), self.idx(mask));
        let rec = self.rt("hb_alloc_record", &[n, m]);
        let task = self.owned(ty, rec)?;
        for (i, (v, t)) in vals.into_iter().zip(&params).enumerate() {
            if let Some(v) = v {
                self.init_slot(task, i + 2, t, v);
            }
        }
        let waits = self.opts.coro && self.opts.blocking.contains(func);
        if !self.imported.contains(func) {
            self.thunks.insert(func.to_string());
        } else {
            self.extern_procs.insert(
                format!("task.{func}"),
                Signature {
                    name: format!("task.{func}"),
                    params: vec![LTy::Ptr],
                    ret: None,
                },
            );
            if waits {
                self.extern_procs.insert(
                    format!("task.{func}__new"),
                    Signature {
                        name: format!("task.{func}__new"),
                        params: vec![LTy::Ptr],
                        ret: Some(LTy::Ptr),
                    },
                );
                self.extern_procs.insert(
                    format!("task.{func}__step"),
                    Signature {
                        name: format!("task.{func}__step"),
                        params: vec![LTy::Ptr, LTy::Ptr],
                        ret: Some(LTy::I32),
                    },
                );
            }
        }
        let addr = |l: &mut Self, name: String| {
            let f = l.reg(LTy::Ptr);
            l.emit(Inst::FuncAddr { dst: f, name });
            f
        };
        if waits {
            let new = addr(self, format!("task.{func}__new"));
            let step = addr(self, format!("task.{func}__step"));
            self.rt_do("hb_spawn_co", &[task, new, step]);
        } else if self.opts.coro {
            let f = addr(self, format!("task.{func}"));
            self.rt_do("hb_spawn_fn", &[task, f]);
        } else {
            let f = addr(self, format!("task.{func}"));
            self.rt_do("hb_spawn", &[task, f]);
        }
        Some(task)
    }

    fn join(&mut self, task: Reg, ret: &Ty) -> V {
        self.rt_do("hb_await", &[task]);
        self.check();
        if lty(ret).is_none() {
            return None;
        }
        let i0 = self.idx(0);
        self.slot_get(task, i0, ret)
    }

    // ---------------------------------------------------------- statements

    fn block(&mut self, b: &[Stmt]) {
        let mut mine = Vec::new();
        for st in b {
            if let StmtKind::Let {
                name,
                ty,
                global: false,
                ..
            } = &st.kind
            {
                if ty.managed() {
                    mine.push(name.clone());
                }
            }
            self.stmt(st);
        }
        // Zakat: leaving the scope gives its values back.
        for v in mine.iter().rev() {
            if let Some((l, _)) = self.p.vars.get(v).cloned() {
                self.release_local(l);
            }
        }
    }

    /// Run the `finally` blocks between here and try-depth `down_to`.
    fn unwind(&mut self, down_to: usize) {
        let saved = self.p.tries.clone();
        while self.p.tries.len() > down_to {
            let Some(t) = self.p.tries.pop() else { break };
            if let Some(f) = t.finally {
                self.block(&f);
            }
        }
        self.p.tries = saved;
    }

    fn stmt(&mut self, x: &Stmt) {
        let mark = self.p.temps.len();
        let outer_end = self.p.stmt_end.take();
        let end = self.fresh("line");
        self.p.stmt_end = Some(end.clone());
        self.stmt_inner(x);
        if self.opts.relax && self.p.is_main {
            self.label(&end);
        }
        self.p.stmt_end = outer_end;
        self.drop_temps(mark);
    }

    fn loops_body(&mut self, body: &[Stmt], brk: &str, cont: &str) {
        self.p
            .loops
            .push((self.p.tries.len(), brk.into(), cont.into()));
        self.block(body);
        self.p.loops.pop();
        self.label(cont);
    }

    fn stmt_inner(&mut self, x: &Stmt) {
        match &x.kind {
            StmtKind::Let {
                name,
                ty,
                global,
                init,
                ..
            } => {
                let place = if *global {
                    match self.global_ix.get(name).copied() {
                        Some(g) => Place::Global(g),
                        None => return self.err(format!("unknown global '{name}'")),
                    }
                } else {
                    Place::Local(self.local(name, ty))
                };
                let v = self.expr(init);
                self.store(place, ty, v);
            }
            StmtKind::Assign { target, value, .. } => {
                let ty = target.ty.clone();
                // `s = s + x` on text appends in place when nobody else holds `s`.
                if let (Ty::Str, ExprKind::Concat(parts)) = (&ty, &value.kind) {
                    let place = match (&target.kind, parts.first().map(|p| &p.kind)) {
                        (ExprKind::Local(n), Some(ExprKind::Local(m))) if n == m => {
                            self.p.vars.get(n).map(|(l, _)| Place::Local(*l))
                        }
                        (ExprKind::Global(n), Some(ExprKind::Global(m))) if n == m => {
                            self.global_ix.get(n).map(|g| Place::Global(*g))
                        }
                        _ => None,
                    };
                    if let (Some(place), true) = (place, parts.len() >= 2) {
                        let mut rest: V = None;
                        for p in &parts[1..] {
                            let Some(v) = self.expr(p) else { return };
                            rest = Some(match rest {
                                None => v,
                                Some(l) => {
                                    let Some(c) = self.rt("hb_str_concat", &[l, v]) else {
                                        return;
                                    };
                                    let Some(c) = self.owned(&Ty::Str, Some(c)) else {
                                        return;
                                    };
                                    c
                                }
                            });
                        }
                        let a = self.place_load(place, &ty);
                        if let Some(r) = rest {
                            let c = self.rt("hb_str_append", &[a, r]);
                            let c = self.owned(&Ty::Str, c);
                            self.store(place, &ty, c);
                        }
                        return;
                    }
                }
                match &target.kind {
                    ExprKind::Local(n) => {
                        let Some((l, _)) = self.p.vars.get(n).cloned() else {
                            return self.err(format!("unknown local '{n}'"));
                        };
                        let v = self.expr(value);
                        self.store(Place::Local(l), &ty, v);
                    }
                    ExprKind::Global(n) => {
                        let Some(g) = self.global_ix.get(n).copied() else {
                            return self.err(format!("unknown global '{n}'"));
                        };
                        let v = self.expr(value);
                        self.store(Place::Global(g), &ty, v);
                    }
                    ExprKind::Field { object, index } => {
                        let (Some(o), v) = (self.expr(object), self.expr(value)) else {
                            return;
                        };
                        if let Some(v) = v {
                            self.nonnull = !self.opts.relax && matches!(object.ty, Ty::Rec(_));
                            self.fast_set(o, Slot::Const(*index as usize), &ty, v, false);
                        }
                    }
                    ExprKind::Index { list, index } if matches!(list.ty, Ty::Map(..)) => {
                        let Ty::Map(kt, vt) = list.ty.clone() else {
                            return;
                        };
                        let (Some(m), Some(k)) = (self.expr(list), self.expr(index)) else {
                            return;
                        };
                        if let Some(v) = self.expr(value) {
                            self.map_set_val(m, &kt, k, &vt, v);
                        }
                        self.check();
                    }
                    ExprKind::Index { list, index } => {
                        let (Some(l), Some(i)) = (self.expr(list), self.expr(index)) else {
                            return;
                        };
                        if let Some(v) = self.expr(value) {
                            if self.opts.threads && ty.managed() {
                                self.slot_set(l, i, &ty, v);
                                self.check();
                            } else {
                                self.excl = self.opts.threads;
                                self.fast_set(l, self.elem_slot(&ty, i), &ty, v, true);
                            }
                        } else {
                            self.check();
                        }
                    }
                    _ => self.err("cannot assign to that".into()),
                }
            }
            StmtKind::Expr(e) => {
                self.expr(e);
            }
            StmtKind::If { arms, otherwise } => self.arms(arms, otherwise),
            StmtKind::While { cond, body } => {
                let (brk, cont, head) = (self.fresh("brk"), self.fresh("next"), self.fresh("head"));
                self.label(&head);
                let mark = self.p.temps.len();
                if let Some(c) = self.expr(cond) {
                    let nc = self.not(c);
                    self.when(nc, |h| h.jmp(&brk));
                }
                self.loops_body(body, &brk, &cont);
                self.drop_temps(mark);
                self.jmp(&head);
                self.label(&brk);
            }
            StmtKind::ForRange {
                var,
                from,
                to,
                body,
            } => {
                let vl = self.local(var, &Ty::Int);
                let (Some(f), Some(t)) = (self.expr(from), self.expr(to)) else {
                    return;
                };
                let (i, limit) = (self.new_local(&Ty::Int), self.new_local(&Ty::Int));
                self.emit(Inst::StoreLocal { local: i, src: f });
                self.emit(Inst::StoreLocal {
                    local: limit,
                    src: t,
                });
                let (brk, cont, head) = (self.fresh("brk"), self.fresh("next"), self.fresh("head"));
                self.label(&head);
                let (iv, lv) = (self.load_local(i), self.load_local(limit));
                let more = self.reg(LTy::I8);
                self.emit(Inst::ICmp {
                    dst: more,
                    cmp: lir::Cmp::Lt,
                    lhs: iv,
                    rhs: lv,
                });
                let done = self.not(more);
                self.when(done, |h| h.jmp(&brk));
                let iv = self.load_local(i);
                self.emit(Inst::StoreLocal { local: vl, src: iv });
                self.loops_body(body, &brk, &cont);
                let iv = self.load_local(i);
                let one = self.int(LTy::I64, 1);
                let next = self.bin(lir::BinKind::Add, iv, one);
                self.emit(Inst::StoreLocal {
                    local: i,
                    src: next,
                });
                self.jmp(&head);
                self.label(&brk);
            }
            StmtKind::ForIn { var, list, body } => {
                let Ty::List(elem) = &list.ty else {
                    return self.err("for-in over a non-list".into());
                };
                let elem = (**elem).clone();
                let vl = self.local(var, &elem);
                let Some(src) = self.expr(list) else { return };
                // Keep the list alive even if the body reassigns its variable.
                self.emit(Inst::Retain { value: src });
                let lt = Ty::List(Box::new(elem.clone()));
                let held = self.temp_local(&lt);
                self.emit(Inst::StoreLocal { local: held, src });
                let i = self.new_local(&Ty::Int);
                let z = self.zero(LTy::I64);
                self.emit(Inst::StoreLocal { local: i, src: z });
                let (brk, cont, head) = (self.fresh("brk"), self.fresh("next"), self.fresh("head"));
                self.label(&head);
                let mark = self.p.temps.len();
                let l = self.load_local(held);
                let len = if self.opts.threads && elem.managed() {
                    self.rt("hb_len", &[l])
                } else {
                    // The length is a field of the list object.
                    let r = self.reg(LTy::I64);
                    self.emit(Inst::Load {
                        dst: r,
                        ty: LTy::I64,
                        base: l,
                        offset: lir::obj::LEN,
                    });
                    Some(r)
                };
                let iv = self.load_local(i);
                if let Some(len) = len {
                    let more = self.reg(LTy::I8);
                    self.emit(Inst::ICmp {
                        dst: more,
                        cmp: lir::Cmp::Lt,
                        lhs: iv,
                        rhs: len,
                    });
                    let done = self.not(more);
                    self.when(done, |h| h.jmp(&brk));
                }
                let (l, iv) = (self.load_local(held), self.load_local(i));
                let item = if self.opts.threads && elem.managed() {
                    self.slot_get(l, iv, &elem)
                } else {
                    self.excl = self.opts.threads;
                    self.fast_get(l, self.elem_slot(&elem, iv), &elem, true)
                };
                self.store(Place::Local(vl), &elem, item);
                self.loops_body(body, &brk, &cont);
                self.drop_temps(mark);
                let iv = self.load_local(i);
                let one = self.int(LTy::I64, 1);
                let next = self.bin(lir::BinKind::Add, iv, one);
                self.emit(Inst::StoreLocal {
                    local: i,
                    src: next,
                });
                self.jmp(&head);
                self.label(&brk);
            }
            StmtKind::Repeat { count, body } => {
                // Not produced by the checker today (the parser rewrites it into a range).
                let c = self.expr(count);
                let _ = (c, body);
                self.err("Repeat reached lowering".into());
            }
            StmtKind::Break | StmtKind::Continue => {
                let Some((depth, brk, cont)) = self.p.loops.last().cloned() else {
                    return;
                };
                self.unwind(depth);
                self.jmp(if matches!(x.kind, StmtKind::Break) {
                    &brk
                } else {
                    &cont
                });
            }
            StmtKind::Return(v) => {
                if let Some(v) = v {
                    let value = self.expr(v);
                    let ret = self.p.ret_ty.clone();
                    if let Some(r) = self.p.result {
                        self.store(Place::Local(r), &ret, value);
                    }
                }
                self.unwind(0);
                let exit = self.p.exit.clone();
                self.jmp(&exit);
            }
            StmtKind::Bukra(text) => {
                if let Some(v) = self.string_lit(text) {
                    self.rt_do("hb_bukra", &[v]);
                }
            }
            StmtKind::Raise(e) => {
                if let Some(v) = self.expr(e) {
                    self.rt_do("hb_raise", &[v]);
                }
                self.check();
            }
            StmtKind::Try {
                body,
                catch,
                finally,
                swallow,
            } => self.try_stmt(body, catch.as_ref(), finally, *swallow),
            StmtKind::Wasta(b) => {
                self.rt_do("hb_wasta", &[]);
                self.p.wasta += 1;
                self.block(b);
                self.p.wasta -= 1;
            }
            StmtKind::Scope(b) => self.block(b),
            StmtKind::Assert { cond, why } => {
                if let Some(c) = self.expr(cond) {
                    let bad = self.not(c);
                    let why = why.clone();
                    self.when(bad, |h| {
                        if let Some(m) = h.string_lit(&why) {
                            h.rt_do("hb_distrust", &[m]);
                        }
                    });
                    self.check();
                }
            }
        }
    }

    fn arms(&mut self, arms: &[(Expr, Vec<Stmt>)], otherwise: &[Stmt]) {
        let join = self.new_block();
        for (cond, body) in arms {
            let Some(c) = self.expr(cond) else { continue };
            let (then, next) = (self.new_block(), self.new_block());
            self.term(Terminator::BrIf {
                cond: c,
                then: BlockId(then as u32),
                otherwise: BlockId(next as u32),
            });
            self.switch(then);
            self.block(body);
            self.term(Terminator::Br(BlockId(join as u32)));
            self.switch(next);
        }
        self.block(otherwise);
        self.term(Terminator::Br(BlockId(join as u32)));
        self.switch(join);
    }

    fn try_stmt(&mut self, body: &[Stmt], catch: Option<&Catch>, finally: &[Stmt], swallow: bool) {
        let finally = (!finally.is_empty()).then(|| finally.to_vec());
        let after = self.fresh("fin");
        let catch_l = self.fresh("catch");
        let has_catch = catch.is_some() || swallow;
        let target = if has_catch {
            catch_l.clone()
        } else {
            after.clone()
        };
        self.p.tries.push(Try {
            handler: target,
            finally: finally.clone(),
        });
        self.block(body);
        self.p.tries.pop();
        if has_catch {
            self.jmp(&after);
            self.label(&catch_l);
            let take = self.rt("hb_error_clear", &[]);
            match (catch, take) {
                (Some(c), Some(take)) if !c.var.is_empty() => {
                    let var = self.local(&c.var, &Ty::Str);
                    // The variable takes over the error's reference.
                    let old = self.load_local(var);
                    self.emit(Inst::Release { value: old });
                    self.emit(Inst::StoreLocal {
                        local: var,
                        src: take,
                    });
                }
                (_, take) => {
                    self.owned(&Ty::Str, take);
                }
            }
            if let Some(c) = catch {
                // Errors thrown by the handler still pass through `finally`.
                self.p.tries.push(Try {
                    handler: after.clone(),
                    finally: finally.clone(),
                });
                self.block(&c.body);
                self.p.tries.pop();
            }
        }
        self.label(&after);
        if let Some(f) = finally {
            let take = self.rt("hb_error_clear", &[]);
            let pending = self.owned(&Ty::Str, take);
            self.block(&f);
            if let Some(p) = pending {
                self.rt_do("hb_error_restore", &[p]);
                let null = self.null();
                let some = self.reg(LTy::I8);
                self.emit(Inst::ICmp {
                    dst: some,
                    cmp: lir::Cmp::Ne,
                    lhs: p,
                    rhs: null,
                });
                let h = self.handler();
                self.when(some, |x| x.jmp(&h));
            }
        } else if !has_catch {
            self.check();
        }
    }

    // ------------------------------------------------------------ procedures

    /// Close the procedure: prologue zeroing, block pruning, final `LirProc`.
    fn finish(&mut self, export: bool) -> LirProc {
        // Zero every local at entry so the exit path can always release them.
        let mut prologue = Vec::new();
        let locals = self.p.locals.clone();
        for (i, ty) in locals.iter().enumerate() {
            let dst = self.reg(*ty);
            prologue.push(match ty {
                LTy::F32 | LTy::F64 => Inst::ConstFloat {
                    dst,
                    ty: *ty,
                    value: 0.0,
                },
                _ => Inst::ConstInt {
                    dst,
                    ty: *ty,
                    value: 0,
                },
            });
            prologue.push(Inst::StoreLocal {
                local: LocalId(i as u32),
                src: dst,
            });
        }
        prologue.extend(std::mem::take(&mut self.p.blocks[0].0));
        self.p.blocks[0].0 = prologue;

        // Prune blocks nothing reaches, renumbering the rest.
        let n = self.p.blocks.len();
        let succ = |t: &Option<Terminator>| -> Vec<usize> {
            match t {
                Some(Terminator::Br(b)) => vec![b.0 as usize],
                Some(Terminator::BrIf {
                    then, otherwise, ..
                }) => vec![then.0 as usize, otherwise.0 as usize],
                _ => vec![],
            }
        };
        let mut seen = vec![false; n];
        let mut stack = vec![0usize];
        while let Some(b) = stack.pop() {
            if std::mem::replace(&mut seen[b], true) {
                continue;
            }
            stack.extend(succ(&self.p.blocks[b].1));
        }
        let mut map = vec![0u32; n];
        let mut next = 0;
        for b in 0..n {
            if seen[b] {
                map[b] = next;
                next += 1;
            }
        }
        let remap = |b: BlockId| BlockId(map[b.0 as usize]);
        let blocks = std::mem::take(&mut self.p.blocks)
            .into_iter()
            .enumerate()
            .filter(|(i, _)| seen[*i])
            .map(|(_, (insts, term))| lir::Block {
                insts,
                term: match term {
                    Some(Terminator::Br(b)) => Terminator::Br(remap(b)),
                    Some(Terminator::BrIf {
                        cond,
                        then,
                        otherwise,
                    }) => Terminator::BrIf {
                        cond,
                        then: remap(then),
                        otherwise: remap(otherwise),
                    },
                    Some(t) => t,
                    None => Terminator::Unreachable,
                },
            })
            .collect();
        LirProc {
            name: self.p.name.clone(),
            params: std::mem::take(&mut self.p.params),
            ret: self.p.ret,
            locals: std::mem::take(&mut self.p.locals),
            reg_types: std::mem::take(&mut self.p.reg_types),
            blocks,
            export,
        }
    }

    /// Entry to the exit label shared by `FnDef`s and `main`.
    fn exit_path(&mut self, globals_release: bool) {
        let exit = self.p.exit.clone();
        self.label(&exit);
        // The single exit: release everything still held (releasing null is fine).
        for l in self.p.held.clone() {
            self.release_local(l);
        }
        if globals_release {
            for g in 0..self.globals.len() {
                let ty = self.global_ty[&self.globals[g].name].clone();
                if ty.managed() {
                    let old = self.place_load(Place::Global(g as u32), &ty);
                    self.emit(Inst::Release { value: old });
                    let z = self.null();
                    self.place_store(Place::Global(g as u32), &ty, z);
                }
            }
            let flag = self.reg(LTy::I8);
            self.emit(Inst::ErrFlag { dst: flag });
            self.when(flag, |h| {
                h.rt_do("hb_uncaught", &[]);
                h.term(Terminator::Unreachable);
            });
            self.rt_do("hb_report", &[]);
            let z = self.int(LTy::I32, 0);
            self.term(Terminator::Ret(Some(z)));
        } else if let Some(r) = self.p.result {
            let v = self.load_local(r);
            self.term(Terminator::Ret(Some(v)));
        } else {
            self.term(Terminator::Ret(None));
        }
    }

    fn function(&mut self, f: &FnDef) -> LirProc {
        let name = format!("fn.{}", f.name);
        let exit = self.fresh("exit");
        self.p = Proc::new(&name, f.ret.clone(), false, exit);
        if lty(&f.ret).is_some() {
            let r = self.new_local(&f.ret);
            self.p.result = Some(r);
        }
        for p in &f.params {
            let t = val_ty(&p.ty);
            let reg = self.reg(t);
            self.p.params.push((reg, t));
            let l = self.local(&p.name, &p.ty);
            self.emit(Inst::StoreLocal { local: l, src: reg });
            if p.ty.managed() {
                // A parameter is borrowed; take our own reference so it can be reassigned.
                self.emit(Inst::Retain { value: reg });
            }
        }
        self.block(&f.body);
        self.exit_path(false);
        self.finish(true)
    }

    fn main_proc(&mut self) -> LirProc {
        let exit = self.fresh("exit");
        self.p = Proc::new("main", Ty::Void, true, exit);
        self.p.ret = Some(LTy::I32);
        let argc = self.reg(LTy::I32);
        let argv = self.reg(LTy::Ptr);
        self.p.params.push((argc, LTy::I32));
        self.p.params.push((argv, LTy::Ptr));
        self.rt_do("hb_set_args", &[argc, argv]);
        if self.hir.humility_ms > 0 {
            let ms = self.int(LTy::I64, self.hir.humility_ms as i64);
            self.rt_do("hb_sleep_ms", &[ms]);
        }
        let body = self.hir.main.clone();
        self.block(&body);
        self.exit_path(true);
        self.finish(true)
    }

    /// Thread entry for a `Sabr` function: unpack the task, call, store the result.
    /// (The runtime moves the thread's pending error into the task's error slot.)
    fn thunk(&mut self, func: &str) -> LirProc {
        let (params, ret) = self.procs[func].clone();
        let exit = self.fresh("exit");
        self.p = Proc::new(&format!("task.{func}"), Ty::Void, false, exit);
        let task = self.reg(LTy::Ptr);
        self.p.params.push((task, LTy::Ptr));
        let mark = 0;
        let mut args = Vec::new();
        for (i, t) in params.iter().enumerate() {
            let ix = self.idx(i as i64 + 2);
            if let Some(v) = self.slot_get(task, ix, t) {
                args.push(v);
            }
        }
        let rty = lty(&ret);
        let dst = rty.map(|t| self.reg(t));
        self.emit(Inst::Call {
            dst,
            callee: lir::Callee::Internal(format!("fn.{func}")),
            args,
            ret: rty,
        });
        if let Some(r) = dst {
            let owned = self.owned(&ret, Some(r));
            if let Some(r) = owned {
                let i0 = self.idx(0);
                self.slot_set(task, i0, &ret, r);
            }
        }
        self.drop_temps(mark);
        self.term(Terminator::Ret(None));
        self.finish(true)
    }
}

fn collect_globals(stmts: &[Stmt], out: &mut Vec<(String, Ty)>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Let {
                name,
                ty,
                global: true,
                ..
            } => out.push((name.clone(), ty.clone())),
            StmtKind::If { arms, otherwise } => {
                for (_, b) in arms {
                    collect_globals(b, out);
                }
                collect_globals(otherwise, out);
            }
            StmtKind::While { body, .. }
            | StmtKind::ForRange { body, .. }
            | StmtKind::ForIn { body, .. }
            | StmtKind::Repeat { body, .. }
            | StmtKind::Wasta(body)
            | StmtKind::Scope(body) => collect_globals(body, out),
            StmtKind::Try {
                body,
                catch,
                finally,
                ..
            } => {
                collect_globals(body, out);
                if let Some(c) = catch {
                    collect_globals(&c.body, out);
                }
                collect_globals(finally, out);
            }
            _ => {}
        }
    }
}

/// Lower a checked module to LIR.
pub fn lower(hir: &HirModule, opts: &Options) -> Result<LirModule, Error> {
    let mut l = Lower {
        nonnull: false,
        excl: false,
        borrow_for: 0,
        borrow: false,
        opts: opts.clone(),
        hir,
        counter: 0,
        records: HashMap::new(),
        procs: HashMap::new(),
        foreign: hir.foreign.iter().map(|f| (f.name.clone(), f)).collect(),
        globals: vec![],
        global_ix: HashMap::new(),
        global_ty: HashMap::new(),
        data: vec![],
        data_ix: HashMap::new(),
        thunks: BTreeSet::new(),
        imported: Default::default(),
        extern_procs: BTreeMap::new(),
        rt_used: BTreeMap::new(),
        ajnabi: BTreeMap::new(),
        libs: vec![],
        errors: vec![],
        p: Proc::new("", Ty::Void, false, String::new()),
    };
    for r in &hir.records {
        l.records.insert(
            r.name.clone(),
            r.fields.iter().map(|f| f.ty.clone()).collect(),
        );
    }
    for imp in &hir.imports {
        for (name, fields, _) in &imp.interface.records {
            l.records
                .insert(name.clone(), fields.iter().map(|f| f.ty.clone()).collect());
        }
        for (name, params, ret, _) in &imp.interface.funcs {
            l.procs.insert(
                name.clone(),
                (params.iter().map(|p| p.ty.clone()).collect(), ret.clone()),
            );
            l.imported.insert(name.clone());
        }
    }
    for f in &hir.funcs {
        l.procs.insert(
            f.name.clone(),
            (
                f.params.iter().map(|p| p.ty.clone()).collect(),
                f.ret.clone(),
            ),
        );
    }
    let mut globals = Vec::new();
    collect_globals(&hir.main, &mut globals);
    for (name, ty) in globals {
        l.global_ix.insert(name.clone(), l.globals.len() as u32);
        l.globals.push(GlobalVar {
            name: name.clone(),
            ty: val_ty(&ty),
        });
        l.global_ty.insert(name, ty);
    }

    let mut procs = Vec::new();
    for f in &hir.funcs {
        procs.push(l.function(f));
    }
    if !hir.library {
        procs.push(l.main_proc());
    }
    // Every async function gets a thunk so that other modules can spawn it.
    for f in hir.funcs.iter().filter(|f| f.is_async) {
        l.thunks.insert(f.name.clone());
    }
    let thunks: Vec<String> = l.thunks.iter().cloned().collect();
    for t in thunks {
        procs.push(l.thunk(&t));
    }
    if !l.errors.is_empty() {
        return Err(Error(l.errors.join("; ")));
    }

    let layouts = hir
        .records
        .iter()
        .map(|r| {
            let fields: Vec<(LTy, bool)> = if r.repr_c {
                r.fields.iter().map(|f| (val_ty(&f.ty), false)).collect()
            } else {
                // Habibi records keep every slot 8 bytes wide.
                r.fields
                    .iter()
                    .map(|f| {
                        (
                            if f.ty.managed() { LTy::Ptr } else { LTy::I64 },
                            f.ty.managed(),
                        )
                    })
                    .collect()
            };
            StructLayout::c_layout(&r.name, &fields, r.repr_c)
        })
        .collect();
    let mut module = LirModule {
        name: hir.name.clone(),
        procs,
        data: l.data,
        globals: l.globals,
        layouts,
        runtime_imports: l.rt_used.into_values().collect(),
        ajnabi_imports: l.ajnabi.into_values().collect(),
        needed_libs: l.libs,
        extern_procs: l.extern_procs.into_values().collect(),
        single_threaded: !opts.threads,
    };
    crate::opt::run(&mut module);
    if opts.coro {
        // LIR names of the procedures that can wait
        let mut names = std::collections::BTreeSet::new();
        for n in &opts.blocking {
            if n == habibi_ir::visit::MAIN_NAME {
                names.insert("main".to_string());
            } else {
                names.insert(format!("fn.{n}"));
                names.insert(format!("task.{n}"));
            }
        }
        crate::coro::transform(&mut module, &names);
    }
    Ok(module)
}
