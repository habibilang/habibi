//! A small LIR interpreter. It runs a [`LirModule`] against the real `habibi-rt`
//! functions, so the lowering can be checked end to end before a code generator
//! exists. Slow, but faithful: threads are real OS threads, errors are the
//! runtime's thread-local slot, and `hb_*` calls go to the same code the
//! freestanding runtime is built from.
use habibi_ir::lir::*;
use habibi_rt as rt;
use rt::Obj;
use std::collections::HashMap;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::Mutex;

type P = *mut Obj;

extern "C" {
    fn cos(x: f64) -> f64;
    fn sin(x: f64) -> f64;
    fn sqrt(x: f64) -> f64;
    fn puts(s: *const u8) -> i32;
    fn strlen(s: *const u8) -> usize;
    fn abs(x: i32) -> i32;
    fn getpid() -> i32;
}

pub struct Interp {
    m: &'static LirModule,
    procs: HashMap<&'static str, usize>,
    globals: Vec<*mut u64>,
    /// proc index behind each thunk slot handed out by `FuncAddr`
    slots: Mutex<Vec<usize>>,
}

unsafe impl Send for Interp {}
unsafe impl Sync for Interp {}

static CURRENT: AtomicPtr<Interp> = AtomicPtr::new(std::ptr::null_mut());

macro_rules! tramps {
    ($($i:literal),*) => {
        [$({
            unsafe extern "C" fn t(task: P) {
                let me = unsafe { &*CURRENT.load(Ordering::Acquire) };
                let proc_ix = me.slots.lock().unwrap()[$i];
                me.exec(proc_ix, &[task as u64]);
            }
            t as unsafe extern "C" fn(P)
        }),*]
    };
}

const MAX_THUNKS: usize = 16;

fn trampolines() -> [unsafe extern "C" fn(P); MAX_THUNKS] {
    tramps!(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15)
}

fn signed(ty: LTy, v: u64) -> i64 {
    match ty {
        LTy::I8 => v as u8 as i64,
        LTy::I32 => v as u32 as i32 as i64,
        _ => v as i64,
    }
}

fn mask(ty: LTy, i: i64) -> u64 {
    match ty {
        LTy::I8 => i as u8 as u64,
        LTy::I32 => i as u32 as u64,
        _ => i as u64,
    }
}

fn as_f64(ty: LTy, v: u64) -> f64 {
    if ty == LTy::F32 {
        f32::from_bits(v as u32) as f64
    } else {
        f64::from_bits(v)
    }
}

fn from_f64(ty: LTy, f: f64) -> u64 {
    if ty == LTy::F32 {
        (f as f32).to_bits() as u64
    } else {
        f.to_bits()
    }
}

fn is_float(t: LTy) -> bool {
    matches!(t, LTy::F32 | LTy::F64)
}

impl Interp {
    fn new(m: &'static LirModule) -> Interp {
        let procs = m
            .procs
            .iter()
            .enumerate()
            .map(|(i, p)| (p.name.as_str(), i))
            .collect();
        let globals = m
            .globals
            .iter()
            .map(|_| Box::into_raw(Box::new(0u64)))
            .collect();
        Interp {
            m,
            procs,
            globals,
            slots: Mutex::new(Vec::new()),
        }
    }

    pub fn exec(&self, proc_ix: usize, args: &[u64]) -> Option<u64> {
        let p = &self.m.procs[proc_ix];
        let mut regs = vec![0u64; p.reg_types.len()];
        let mut locals = vec![0u64; p.locals.len()];
        for ((r, _), a) in p.params.iter().zip(args) {
            regs[r.0 as usize] = *a;
        }
        let mut b = 0usize;
        loop {
            let blk = &p.blocks[b];
            for inst in &blk.insts {
                self.step(p, inst, &mut regs, &mut locals);
            }
            match &blk.term {
                Terminator::Br(t) => b = t.0 as usize,
                Terminator::BrIf {
                    cond,
                    then,
                    otherwise,
                } => {
                    b = if regs[cond.0 as usize] & 0xff != 0 {
                        then.0
                    } else {
                        otherwise.0
                    } as usize
                }
                Terminator::Ret(v) => return v.map(|r| regs[r.0 as usize]),
                Terminator::Unreachable => panic!("reached unreachable in {}", p.name),
            }
        }
    }

    fn step(&self, p: &LirProc, inst: &Inst, regs: &mut [u64], locals: &mut [u64]) {
        let ty = |r: &Reg| p.reg_types[r.0 as usize];
        match inst {
            Inst::ConstInt { dst, ty, value } => regs[dst.0 as usize] = mask(*ty, *value),
            Inst::ConstFloat { dst, ty, value } => regs[dst.0 as usize] = from_f64(*ty, *value),
            Inst::DataAddr { dst, data } => {
                regs[dst.0 as usize] = self.m.data[*data as usize].bytes.as_ptr() as u64
            }
            Inst::GlobalAddr { dst, global } => {
                regs[dst.0 as usize] = self.globals[*global as usize] as u64
            }
            Inst::FSqrt { dst, src } => {
                regs[dst.0 as usize] =
                    unsafe { sqrt(f64::from_bits(regs[src.0 as usize])) }.to_bits()
            }
            Inst::Copy { dst, src } => regs[dst.0 as usize] = regs[src.0 as usize],
            Inst::Bin {
                dst,
                kind,
                lhs,
                rhs,
            } => {
                let t = ty(lhs);
                let (a, b) = (regs[lhs.0 as usize], regs[rhs.0 as usize]);
                regs[dst.0 as usize] = if is_float(t) {
                    let (x, y) = (as_f64(t, a), as_f64(t, b));
                    from_f64(
                        t,
                        match kind {
                            BinKind::FAdd => x + y,
                            BinKind::FSub => x - y,
                            BinKind::FMul => x * y,
                            _ => x / y,
                        },
                    )
                } else {
                    let (x, y) = (signed(t, a), signed(t, b));
                    mask(
                        t,
                        match kind {
                            BinKind::Add => x.wrapping_add(y),
                            BinKind::Sub => x.wrapping_sub(y),
                            BinKind::Mul => x.wrapping_mul(y),
                            BinKind::SDiv => x.wrapping_div(y),
                            BinKind::SRem => x.wrapping_rem(y),
                            BinKind::And => x & y,
                            BinKind::Or => x | y,
                            BinKind::Xor => x ^ y,
                            BinKind::Shl => x.wrapping_shl(y as u32),
                            _ => x.wrapping_shr(y as u32),
                        },
                    )
                };
            }
            Inst::ICmp { dst, cmp, lhs, rhs } => {
                let t = ty(lhs);
                let (x, y) = (
                    signed(t, regs[lhs.0 as usize]),
                    signed(t, regs[rhs.0 as usize]),
                );
                regs[dst.0 as usize] = compare(*cmp, x.cmp(&y)) as u64;
            }
            Inst::FCmp { dst, cmp, lhs, rhs } => {
                let t = ty(lhs);
                let (x, y) = (
                    as_f64(t, regs[lhs.0 as usize]),
                    as_f64(t, regs[rhs.0 as usize]),
                );
                regs[dst.0 as usize] = match x.partial_cmp(&y) {
                    Some(o) => compare(*cmp, o),
                    None => *cmp == Cmp::Ne,
                } as u64;
            }
            Inst::Convert { dst, to, src } => {
                let from = ty(src);
                let v = regs[src.0 as usize];
                regs[dst.0 as usize] = match (is_float(from), is_float(*to)) {
                    (false, false) => mask(*to, signed(from, v)),
                    (false, true) => from_f64(*to, signed(from, v) as f64),
                    (true, false) => mask(*to, as_f64(from, v) as i64),
                    (true, true) => from_f64(*to, as_f64(from, v)),
                };
            }
            Inst::LoadLocal { dst, local } => regs[dst.0 as usize] = locals[local.0 as usize],
            Inst::StoreLocal { local, src } => locals[local.0 as usize] = regs[src.0 as usize],
            Inst::Load {
                dst,
                ty,
                base,
                offset,
            } => {
                let a = regs[base.0 as usize] + *offset as u64;
                regs[dst.0 as usize] = unsafe {
                    match ty.size() {
                        1 => (a as *const u8).read_unaligned() as u64,
                        4 => (a as *const u32).read_unaligned() as u64,
                        _ => (a as *const u64).read_unaligned(),
                    }
                };
            }
            Inst::Store {
                ty,
                base,
                offset,
                src,
            } => {
                let a = regs[base.0 as usize] + *offset as u64;
                let v = regs[src.0 as usize];
                unsafe {
                    match ty.size() {
                        1 => (a as *mut u8).write_unaligned(v as u8),
                        4 => (a as *mut u32).write_unaligned(v as u32),
                        _ => (a as *mut u64).write_unaligned(v),
                    }
                }
            }
            Inst::Call {
                dst,
                callee,
                args,
                ret,
            } => {
                let vals: Vec<u64> = args.iter().map(|r| regs[r.0 as usize]).collect();
                let out = match callee {
                    Callee::Internal(n) => self.exec(self.procs[n.as_str()], &vals),
                    Callee::Runtime(n) => self.call_rt(n, &vals),
                    Callee::Ajnabi { symbol, .. } => call_c(symbol, &vals),
                };
                if let (Some(d), Some(_)) = (dst, ret) {
                    regs[d.0 as usize] = out.unwrap_or(0);
                }
            }
            Inst::Retain { value } => unsafe {
                rt::hb_retain(regs[value.0 as usize] as P);
            },
            Inst::Release { value } => unsafe { rt::hb_release(regs[value.0 as usize] as P) },
            Inst::ErrFlag { dst } => regs[dst.0 as usize] = unsafe { rt::hb_error_check() } as u64,
            Inst::FuncAddr { dst, name } => {
                let ix = self.procs[name.as_str()];
                let mut slots = self.slots.lock().unwrap();
                let k = match slots.iter().position(|s| *s == ix) {
                    Some(k) => k,
                    None => {
                        assert!(
                            slots.len() < MAX_THUNKS,
                            "the interpreter supports {MAX_THUNKS} thread entry points"
                        );
                        slots.push(ix);
                        slots.len() - 1
                    }
                };
                regs[dst.0 as usize] = k as u64 + 1;
            }
        }
    }

    fn call_rt(&self, name: &str, a: &[u64]) -> Option<u64> {
        let p = |i: usize| a[i] as P;
        let f = |i: usize| f64::from_bits(a[i]);
        unsafe {
            Some(match name {
                "hb_str_lit" => rt::hb_str_lit(a[0] as *const u8, a[1] as usize) as u64,
                "hb_str_concat" => rt::hb_str_concat(p(0), p(1)) as u64,
                "hb_note_store" => return rt::hb_note_store(p(0), p(1)).none(),
                "hb_str_append" => rt::hb_str_append(p(0), p(1)) as u64,
                "hb_str_eq" => rt::hb_str_eq(p(0), p(1)) as u64,
                "hb_str_cmp" => rt::hb_str_cmp(p(0), p(1)) as u64,
                "hb_str_from_int" => rt::hb_str_from_int(a[0] as i64) as u64,
                "hb_str_from_float" => rt::hb_str_from_float(f(0)) as u64,
                "hb_str_from_bool" => rt::hb_str_from_bool(a[0] as u8) as u64,
                "hb_str_to_cstr" => rt::hb_str_to_cstr(p(0)) as u64,
                "hb_nothing" => rt::hb_nothing() as u64,
                "hb_str_or_nothing" => rt::hb_str_or_nothing(p(0)) as u64,
                "hb_println" => return rt::hb_println(p(0)).none(),
                "hb_mabrook" => return rt::hb_mabrook(p(0)).none(),
                "hb_bukra" => return rt::hb_bukra(p(0)).none(),
                "hb_distrust" => return rt::hb_distrust(p(0)).none(),
                "hb_read_line" => rt::hb_read_line(p(0)) as u64,
                "hb_sleep_ms" => return rt::hb_sleep_ms(a[0] as i64).none(),
                "hb_set_args" => return None,
                "hb_alloc_record" => rt::hb_alloc_record(a[0] as usize, a[1]) as u64,
                "hb_alloc_list" => rt::hb_alloc_list(a[0] as u32) as u64,
                "hb_len" => rt::hb_len(p(0)) as u64,
                "hb_get" => rt::hb_get(p(0), a[1] as i64, a[2] as u32) as u64,
                "hb_set" => return rt::hb_set(p(0), a[1] as i64, a[2] as usize).none(),
                "hb_set_ref" => return rt::hb_set_ref(p(0), a[1] as i64, p(2)).none(),
                "hb_push" => return rt::hb_push(p(0), a[1] as usize).none(),
                "hb_push_ref" => return rt::hb_push_ref(p(0), p(1)).none(),
                "hb_get_float" => rt::hb_get_float(p(0), a[1] as i64).to_bits(),
                "hb_set_float" => return rt::hb_set_float(p(0), a[1] as i64, f(2)).none(),
                "hb_push_float" => return rt::hb_push_float(p(0), f(1)).none(),
                "hb_retain" => rt::hb_retain(p(0)) as u64,
                "hb_release" => return rt::hb_release(p(0)).none(),
                "hb_error_check" => rt::hb_error_check() as u64,
                "hb_error_clear" => rt::hb_error_clear() as u64,
                "hb_raise" => return rt::hb_raise(p(0)).none(),
                "hb_error_restore" => return rt::hb_error_restore(p(0)).none(),
                "hb_kaffarah_panic" => rt::hb_kaffarah_panic(p(0)),
                "hb_relax_skip" => return rt::hb_relax_skip().none(),
                "hb_wasta" => return rt::hb_wasta().none(),
                "hb_uncaught" => rt::hb_uncaught(),
                "hb_report" => return rt::hb_report().none(),
                "hb_spawn" => {
                    let k = a[1] as usize - 1;
                    rt::hb_spawn(p(0), trampolines()[k]) as u64
                }
                "hb_await" => return rt::hb_await(p(0)).none(),
                "hb_join" => return rt::hb_join(p(0)).none(),
                "hb_serve_port" => return rt::hb_serve_port(a[0] as i64, p(1), a[2] as i64).none(),
                "hb_div_int" => rt::hb_div_int(a[0] as i64, a[1] as i64) as u64,
                "hb_mod_int" => rt::hb_mod_int(a[0] as i64, a[1] as i64) as u64,
                "hb_div_float" => rt::hb_div_float(f(0), f(1)).to_bits(),
                "hb_bargain" => rt::hb_bargain(f(0)) as u64,
                "hb_naseeb" => rt::hb_naseeb().to_bits(),
                "hb_dice" => rt::hb_dice(a[0] as i64) as u64,
                "hb_to_int" => rt::hb_to_int(p(0)) as u64,
                "hb_upper" => rt::hb_upper(p(0)) as u64,
                "hb_lower" => rt::hb_lower(p(0)) as u64,
                "hb_has" => rt::hb_has(p(0), p(1)) as u64,
                "hb_slice" => rt::hb_slice(p(0), a[1] as i64, a[2] as i64) as u64,
                "hb_split" => rt::hb_split(p(0), p(1)) as u64,
                "hb_join_text" => rt::hb_join_text(p(0), p(1)) as u64,
                "hb_echo" => rt::hb_echo(p(0), a[1] as i64) as u64,
                other => panic!("interpreter does not know runtime function {other}"),
            })
        }
    }
}

trait None_ {
    fn none(self) -> Option<u64>;
}
impl None_ for () {
    fn none(self) -> Option<u64> {
        None
    }
}

fn compare(c: Cmp, o: std::cmp::Ordering) -> bool {
    use std::cmp::Ordering::*;
    match c {
        Cmp::Eq => o == Equal,
        Cmp::Ne => o != Equal,
        Cmp::Lt => o == Less,
        Cmp::Le => o != Greater,
        Cmp::Gt => o == Greater,
        Cmp::Ge => o != Less,
    }
}

/// A few well-known C functions, enough to test `AjnabiFn` end to end.
fn call_c(symbol: &str, a: &[u64]) -> Option<u64> {
    unsafe {
        Some(match symbol {
            "cos" => cos(f64::from_bits(a[0])).to_bits(),
            "sin" => sin(f64::from_bits(a[0])).to_bits(),
            "sqrt" => sqrt(f64::from_bits(a[0])).to_bits(),
            "puts" => puts(a[0] as *const u8) as u32 as u64,
            "strlen" => strlen(a[0] as *const u8) as u64,
            "abs" => abs(a[0] as u32 as i32) as u32 as u64,
            "getpid" => getpid() as u32 as u64,
            other => panic!("interpreter cannot call C function {other}"),
        })
    }
}

/// Run `main`; returns its exit code. Uses a big stack for deep user recursion.
pub fn run(module: LirModule) -> i32 {
    let module: &'static LirModule = Box::leak(Box::new(module));
    let me: &'static Interp = Box::leak(Box::new(Interp::new(module)));
    CURRENT.store(me as *const Interp as *mut Interp, Ordering::Release);
    let entry = *me.procs.get("main").expect("module has no main");
    std::thread::Builder::new()
        .stack_size(512 << 20)
        .spawn(move || me.exec(entry, &[0, 0]).unwrap_or(0) as u32 as i32)
        .expect("cannot start the interpreter thread")
        .join()
        .unwrap_or(70)
}
