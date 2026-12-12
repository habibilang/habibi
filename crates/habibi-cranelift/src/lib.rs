//! Cranelift backend: `habibi_ir::lir::LirModule` -> relocatable object file.
//!
//! # Code model
//! Code is generated **position independent** (`is_pic = true`):
//! * calls to imports (`hb_*` runtime, C libraries) are plain direct calls to an
//!   undefined symbol: `R_X86_64_PLT32` (x86-64 ELF), `R_AARCH64_CALL26` (arm64 ELF/Mach-O
//!   `ARM64_RELOC_BRANCH26`), `IMAGE_REL_AMD64_REL32` (COFF). The linker routes them
//!   through a PLT/stub when the target is a dynamic library, or resolves them directly
//!   when the symbol lives in `libhabibi_rt.a`;
//! * data of this module (strings, globals) is local and colocated: `R_X86_64_PC32`,
//!   `R_AARCH64_ADR_PREL_PG_HI21` + `R_AARCH64_ADD_ABS_LO12_NC`, `ARM64_RELOC_PAGE21/PAGEOFF12`;
//! * no absolute 64-bit relocations are emitted for code references.
//!
//! Symbols: procedures are named exactly as in the LIR (`export` procs get global
//! binding, the rest are local); imports are the bare C names (Mach-O underscore
//! mangling is added by the object writer).

mod cache;

pub use cache::{Cache, CacheKey};

use cranelift_codegen::ir::{
    self,
    condcodes::{FloatCC, IntCC},
    types, AbiParam, InstBuilder, MemFlagsData, Signature, TrapCode, Value,
};
use cranelift_codegen::isa::{self, CallConv};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{default_libcall_names, DataDescription, FuncId, Linkage, Module};
use cranelift_object::{ObjectBuilder, ObjectModule};
use habibi_ir::lir::*;
use std::collections::HashMap;
use std::str::FromStr;
use target_lexicon::Triple;

/// Bump when code generation changes, so stale cache entries are never reused.
pub const BACKEND_VERSION: &str = "habibi-cranelift-2";

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

fn err<T>(m: impl Into<String>) -> Result<T, Error> {
    Err(Error(m.into()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub triple: Triple,
}

pub const TARGETS: [&str; 5] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-pc-windows-msvc",
    "aarch64-apple-darwin",
    "x86_64-unknown-freebsd",
];

impl Target {
    pub fn parse(s: &str) -> Result<Target, Error> {
        match Triple::from_str(s) {
            Ok(triple) => Ok(Target { triple }),
            Err(e) => err(format!("unknown target '{s}': {e}")),
        }
    }
    pub fn all() -> Vec<Target> {
        TARGETS
            .iter()
            .map(|t| Target::parse(t).expect("built-in triple"))
            .collect()
    }
    pub fn name(&self) -> String {
        self.triple.to_string()
    }
    /// "linux", "freebsd", "macos" or "windows": the names `lir::library_file` expects.
    pub fn os(&self) -> &'static str {
        use target_lexicon::OperatingSystem as O;
        match self.triple.operating_system {
            O::Linux => "linux",
            O::Freebsd => "freebsd",
            O::Darwin(_) | O::MacOSX(_) => "macos",
            O::Windows => "windows",
            _ => "other",
        }
    }
}

fn clty(t: LTy) -> ir::Type {
    match t {
        LTy::I8 => types::I8,
        LTy::I32 => types::I32,
        LTy::I64 | LTy::Ptr => types::I64,
        LTy::F32 => types::F32,
        LTy::F64 => types::F64,
    }
}

fn is_float(t: LTy) -> bool {
    matches!(t, LTy::F32 | LTy::F64)
}

fn make_isa(target: &Target) -> Result<std::sync::Arc<dyn isa::TargetIsa>, Error> {
    let mut b = settings::builder();
    let set = |b: &mut settings::Builder, k: &str, v: &str| {
        b.set(k, v)
            .map_err(|e| Error(format!("cranelift flag {k}: {e}")))
    };
    set(&mut b, "opt_level", "speed")?;
    set(&mut b, "is_pic", "true")?;
    set(&mut b, "enable_verifier", "true")?;
    // Frame pointers keep stack walks and debuggers sane.
    set(&mut b, "preserve_frame_pointers", "true")?;
    let flags = settings::Flags::new(b);
    match isa::lookup(target.triple.clone()) {
        Ok(builder) => builder
            .finish(flags)
            .map_err(|e| Error(format!("isa: {e}"))),
        Err(e) => err(format!("target {} is not supported: {e}", target.name())),
    }
}

struct Sigs<'a> {
    module: &'a LirModule,
}

impl Sigs<'_> {
    fn declared(&self, callee: &Callee) -> Option<Signature2> {
        match callee {
            Callee::Internal(n) => self
                .module
                .procs
                .iter()
                .find(|p| &p.name == n)
                .map(|p| Signature2 {
                    params: p.params.iter().map(|(_, t)| *t).collect(),
                    ret: p.ret,
                })
                .or_else(|| {
                    self.module
                        .extern_procs
                        .iter()
                        .find(|s| &s.name == n)
                        .map(|s| Signature2 {
                            params: s.params.clone(),
                            ret: s.ret,
                        })
                }),
            Callee::Runtime(n) => self
                .module
                .runtime_imports
                .iter()
                .find(|s| &s.name == n)
                .map(|s| Signature2 {
                    params: s.params.clone(),
                    ret: s.ret,
                }),
            Callee::Ajnabi { symbol, .. } => self
                .module
                .ajnabi_imports
                .iter()
                .find(|a| &a.sig.name == symbol)
                .map(|a| Signature2 {
                    params: a.sig.params.clone(),
                    ret: a.sig.ret,
                }),
        }
    }
}

#[derive(Clone)]
struct Signature2 {
    params: Vec<LTy>,
    ret: Option<LTy>,
}

/// Small integers are zero-extended to 32 bits at call boundaries, as the C ABIs that LLVM and
/// clang compile against expect; without it a `bool` argument can carry garbage in its upper bits.
fn abi(t: LTy) -> AbiParam {
    let p = AbiParam::new(clty(t));
    if t == LTy::I8 {
        p.uext()
    } else {
        p
    }
}

fn cl_sig(call_conv: CallConv, s: &Signature2) -> Signature {
    let mut sig = Signature::new(call_conv);
    for p in &s.params {
        sig.params.push(abi(*p));
    }
    if let Some(r) = s.ret {
        sig.returns.push(abi(r));
    }
    sig
}

fn callee_name(c: &Callee) -> &str {
    match c {
        Callee::Internal(n) | Callee::Runtime(n) => n,
        Callee::Ajnabi { symbol, .. } => symbol,
    }
}

/// Runtime procedures the backend itself emits calls to.
fn implicit_runtime() -> Vec<(&'static str, Signature2)> {
    vec![
        (
            "hb_retain",
            Signature2 {
                params: vec![LTy::Ptr],
                ret: Some(LTy::Ptr),
            },
        ),
        (
            "hb_release",
            Signature2 {
                params: vec![LTy::Ptr],
                ret: None,
            },
        ),
        (
            "hb_error_check",
            Signature2 {
                params: vec![],
                ret: Some(LTy::I8),
            },
        ),
    ]
}

/// Translate one module to a relocatable object file for `target`.
pub fn compile(module: &LirModule, target: &Target) -> Result<Vec<u8>, Error> {
    let isa = make_isa(target)?;
    let call_conv = CallConv::triple_default(&target.triple);
    let builder = ObjectBuilder::new(isa, module.name.clone(), default_libcall_names())
        .map_err(|e| Error(format!("object builder: {e}")))?;
    let mut om = ObjectModule::new(builder);
    let sigs = Sigs { module };

    // Data objects.
    let mut data_ids = Vec::new();
    for (i, d) in module.data.iter().enumerate() {
        let id = om
            .declare_data(
                &format!(".Lhabibi.{}.{i}", module.name),
                Linkage::Local,
                false,
                false,
            )
            .map_err(|e| Error(e.to_string()))?;
        let mut desc = DataDescription::new();
        desc.define(d.bytes.clone().into_boxed_slice());
        om.define_data(id, &desc)
            .map_err(|e| Error(e.to_string()))?;
        data_ids.push(id);
    }
    let mut global_ids = Vec::new();
    for g in &module.globals {
        let id = om
            .declare_data(&format!("hb_g_{}", g.name), Linkage::Export, true, false)
            .map_err(|e| Error(e.to_string()))?;
        let mut desc = DataDescription::new();
        desc.define_zeroinit(g.ty.size() as usize);
        desc.set_align(g.ty.size() as u64);
        om.define_data(id, &desc)
            .map_err(|e| Error(e.to_string()))?;
        global_ids.push(id);
    }

    // Declare all procedures first so calls can refer to any of them.
    let mut funcs: HashMap<String, FuncId> = HashMap::new();
    for p in &module.procs {
        let s = Signature2 {
            params: p.params.iter().map(|(_, t)| *t).collect(),
            ret: p.ret,
        };
        let id = om
            .declare_function(
                &p.name,
                if p.export {
                    Linkage::Export
                } else {
                    Linkage::Local
                },
                &cl_sig(call_conv, &s),
            )
            .map_err(|e| Error(format!("declare {}: {e}", p.name)))?;
        funcs.insert(p.name.clone(), id);
    }

    for s in &module.extern_procs {
        let sig = Signature2 {
            params: s.params.clone(),
            ret: s.ret,
        };
        let id = om
            .declare_function(&s.name, Linkage::Import, &cl_sig(call_conv, &sig))
            .map_err(|e| Error(format!("import {}: {e}", s.name)))?;
        funcs.insert(s.name.clone(), id);
    }

    let mut fctx = FunctionBuilderContext::new();
    let mut ctx = om.make_context();
    for p in &module.procs {
        ctx.clear();
        let s = Signature2 {
            params: p.params.iter().map(|(_, t)| *t).collect(),
            ret: p.ret,
        };
        ctx.func.signature = cl_sig(call_conv, &s);
        ctx.func.name = ir::UserFuncName::user(0, funcs[&p.name].as_u32());
        {
            let mut b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
            translate_proc(
                &mut om,
                &mut b,
                module,
                &sigs,
                p,
                call_conv,
                &mut funcs,
                &data_ids,
                &global_ids,
            )?;
            b.seal_all_blocks();
            b.finalize(om.isa().frontend_config());
        }
        om.define_function(funcs[&p.name], &mut ctx)
            .map_err(|e| Error(format!("codegen {}: {e:?}", p.name)))?;
    }

    let product = om.finish();
    product
        .emit()
        .map_err(|e| Error(format!("emit object: {e}")))
}

#[allow(clippy::too_many_arguments)]
fn translate_proc(
    om: &mut ObjectModule,
    b: &mut FunctionBuilder,
    module: &LirModule,
    sigs: &Sigs,
    p: &LirProc,
    call_conv: CallConv,
    funcs: &mut HashMap<String, FuncId>,
    data_ids: &[cranelift_module::DataId],
    global_ids: &[cranelift_module::DataId],
) -> Result<(), Error> {
    if p.blocks.is_empty() {
        return err(format!("procedure {} has no blocks", p.name));
    }
    let mut regs: Vec<Variable> = Vec::new();
    for t in &p.reg_types {
        regs.push(b.declare_var(clty(*t)));
    }
    let mut locals: Vec<Variable> = Vec::new();
    for t in &p.locals {
        locals.push(b.declare_var(clty(*t)));
    }
    let blocks: Vec<ir::Block> = p.blocks.iter().map(|_| b.create_block()).collect();

    let reg = |r: Reg| -> Result<Variable, Error> {
        regs.get(r.0 as usize)
            .copied()
            .ok_or_else(|| Error(format!("{}: bad register r{}", p.name, r.0)))
    };
    let rty = |r: Reg| -> Result<LTy, Error> {
        p.reg_types
            .get(r.0 as usize)
            .copied()
            .ok_or_else(|| Error(format!("{}: bad register r{}", p.name, r.0)))
    };

    b.append_block_params_for_function_params(blocks[0]);
    b.switch_to_block(blocks[0]);
    // Locals start at zero so every read is defined.
    for (i, t) in p.locals.iter().enumerate() {
        let z = zero(b, *t);
        b.def_var(locals[i], z);
    }
    let params: Vec<Value> = b.block_params(blocks[0]).to_vec();
    for (i, (r, _)) in p.params.iter().enumerate() {
        b.def_var(reg(*r)?, params[i]);
    }

    let mut implicit: HashMap<&str, Signature2> = HashMap::new();
    for (n, s) in implicit_runtime() {
        implicit.insert(n, s);
    }

    for (bi, blk) in p.blocks.iter().enumerate() {
        if bi != 0 {
            b.switch_to_block(blocks[bi]);
        }
        for inst in &blk.insts {
            match inst {
                Inst::ConstInt { dst, ty, value } => {
                    let v = b.ins().iconst(clty(*ty), *value);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::ConstFloat { dst, ty, value } => {
                    let v = if *ty == LTy::F32 {
                        b.ins().f32const(*value as f32)
                    } else {
                        b.ins().f64const(*value)
                    };
                    b.def_var(reg(*dst)?, v);
                }
                Inst::DataAddr { dst, data } => {
                    let id = *data_ids
                        .get(*data as usize)
                        .ok_or_else(|| Error(format!("{}: bad data index {data}", p.name)))?;
                    let gv = om.declare_data_in_func(id, b.func);
                    let v = b.ins().symbol_value(types::I64, gv);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::GlobalAddr { dst, global } => {
                    let id = *global_ids
                        .get(*global as usize)
                        .ok_or_else(|| Error(format!("{}: bad global index {global}", p.name)))?;
                    let gv = om.declare_data_in_func(id, b.func);
                    let v = b.ins().symbol_value(types::I64, gv);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::FSqrt { dst, src } => {
                    let x = b.use_var(reg(*src)?);
                    let v = b.ins().sqrt(x);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::Copy { dst, src } => {
                    let v = b.use_var(reg(*src)?);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::Bin {
                    dst,
                    kind,
                    lhs,
                    rhs,
                } => {
                    let (x, y) = (b.use_var(reg(*lhs)?), b.use_var(reg(*rhs)?));
                    let v = match kind {
                        BinKind::Add => b.ins().iadd(x, y),
                        BinKind::Sub => b.ins().isub(x, y),
                        BinKind::Mul => b.ins().imul(x, y),
                        BinKind::SDiv => b.ins().sdiv(x, y),
                        BinKind::SRem => b.ins().srem(x, y),
                        BinKind::And => b.ins().band(x, y),
                        BinKind::Or => b.ins().bor(x, y),
                        BinKind::Xor => b.ins().bxor(x, y),
                        BinKind::Shl => b.ins().ishl(x, y),
                        BinKind::Shr => b.ins().sshr(x, y),
                        BinKind::FAdd => b.ins().fadd(x, y),
                        BinKind::FSub => b.ins().fsub(x, y),
                        BinKind::FMul => b.ins().fmul(x, y),
                        BinKind::FDiv => b.ins().fdiv(x, y),
                    };
                    b.def_var(reg(*dst)?, v);
                }
                Inst::ICmp { dst, cmp, lhs, rhs } => {
                    let cc = match cmp {
                        Cmp::Eq => IntCC::Equal,
                        Cmp::Ne => IntCC::NotEqual,
                        Cmp::Lt => IntCC::SignedLessThan,
                        Cmp::Le => IntCC::SignedLessThanOrEqual,
                        Cmp::Gt => IntCC::SignedGreaterThan,
                        Cmp::Ge => IntCC::SignedGreaterThanOrEqual,
                    };
                    let (x, y) = (b.use_var(reg(*lhs)?), b.use_var(reg(*rhs)?));
                    let v = b.ins().icmp(cc, x, y);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::FCmp { dst, cmp, lhs, rhs } => {
                    let cc = match cmp {
                        Cmp::Eq => FloatCC::Equal,
                        Cmp::Ne => FloatCC::NotEqual,
                        Cmp::Lt => FloatCC::LessThan,
                        Cmp::Le => FloatCC::LessThanOrEqual,
                        Cmp::Gt => FloatCC::GreaterThan,
                        Cmp::Ge => FloatCC::GreaterThanOrEqual,
                    };
                    let (x, y) = (b.use_var(reg(*lhs)?), b.use_var(reg(*rhs)?));
                    let v = b.ins().fcmp(cc, x, y);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::Convert { dst, to, src } => {
                    let from = rty(*src)?;
                    let x = b.use_var(reg(*src)?);
                    let v = convert(b, x, from, *to);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::LoadLocal { dst, local } => {
                    let l = *locals
                        .get(local.0 as usize)
                        .ok_or_else(|| Error(format!("{}: bad local {}", p.name, local.0)))?;
                    let v = b.use_var(l);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::StoreLocal { local, src } => {
                    let l = *locals
                        .get(local.0 as usize)
                        .ok_or_else(|| Error(format!("{}: bad local {}", p.name, local.0)))?;
                    let v = b.use_var(reg(*src)?);
                    b.def_var(l, v);
                }
                Inst::Load {
                    dst,
                    ty,
                    base,
                    offset,
                } => {
                    let a = b.use_var(reg(*base)?);
                    let v = b
                        .ins()
                        .load(clty(*ty), MemFlagsData::new(), a, *offset as i32);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::Store {
                    ty: _,
                    base,
                    offset,
                    src,
                } => {
                    let a = b.use_var(reg(*base)?);
                    let v = b.use_var(reg(*src)?);
                    b.ins().store(MemFlagsData::new(), v, a, *offset as i32);
                }
                Inst::Call {
                    dst,
                    callee,
                    args,
                    ret,
                } => {
                    let name = callee_name(callee).to_string();
                    let argv: Vec<Value> = args
                        .iter()
                        .map(|a| reg(*a).map(|v| b.use_var(v)))
                        .collect::<Result<_, _>>()?;
                    let s = match sigs.declared(callee) {
                        Some(s) => s,
                        None => Signature2 {
                            params: args.iter().map(|a| rty(*a)).collect::<Result<_, _>>()?,
                            ret: *ret,
                        },
                    };
                    // A C variadic is declared once with its fixed parameters; each call site
                    // then supplies its own signature through an indirect call.
                    let variadic =
                        matches!(callee, Callee::Ajnabi { .. }) && argv.len() > s.params.len();
                    if s.params.len() != argv.len() && !variadic {
                        return err(format!(
                            "{}: call to {name} passes {} arguments, expected {}",
                            p.name,
                            argv.len(),
                            s.params.len()
                        ));
                    }
                    let id = func_id(om, funcs, &name, callee, &s, call_conv)?;
                    let fr = om.declare_func_in_func(id, b.func);
                    let call = if variadic {
                        let site = Signature2 {
                            params: args.iter().map(|a| rty(*a)).collect::<Result<_, _>>()?,
                            ret: *ret,
                        };
                        let sref = b.import_signature(cl_sig(call_conv, &site));
                        let addr = b.ins().func_addr(types::I64, fr);
                        b.ins().call_indirect(sref, addr, &argv)
                    } else {
                        b.ins().call(fr, &argv)
                    };
                    if let Some(d) = dst {
                        let results = b.inst_results(call);
                        if results.is_empty() {
                            return err(format!(
                                "{}: {name} returns nothing but a result is used",
                                p.name
                            ));
                        }
                        let r = results[0];
                        b.def_var(reg(*d)?, r);
                    }
                }
                Inst::Retain { value } if module.single_threaded => {
                    // if x != null { x.rc += 1 }
                    let x = b_use(b, reg(*value)?);
                    let (inc, cont) = (b.create_block(), b.create_block());
                    b.ins().brif(x, inc, &[], cont, &[]);
                    b.switch_to_block(inc);
                    let rc = b.ins().load(types::I64, MemFlagsData::new(), x, 0);
                    let up = b.ins().iadd_imm_s(rc, 1);
                    b.ins().store(MemFlagsData::new(), up, x, 0);
                    b.ins().jump(cont, &[]);
                    b.switch_to_block(cont);
                }
                Inst::Release { value } if module.single_threaded => {
                    // if x != null { if x.rc == 1 { hb_release(x) } else { x.rc -= 1 } }
                    let x = b_use(b, reg(*value)?);
                    let (chk, last, dec, cont) = (
                        b.create_block(),
                        b.create_block(),
                        b.create_block(),
                        b.create_block(),
                    );
                    b.ins().brif(x, chk, &[], cont, &[]);
                    b.switch_to_block(chk);
                    let rc = b.ins().load(types::I64, MemFlagsData::new(), x, 0);
                    let is_last = b.ins().icmp_imm_s(IntCC::Equal, rc, 1);
                    b.ins().brif(is_last, last, &[], dec, &[]);
                    b.switch_to_block(dec);
                    let down = b.ins().iadd_imm_s(rc, -1);
                    b.ins().store(MemFlagsData::new(), down, x, 0);
                    b.ins().jump(cont, &[]);
                    b.switch_to_block(last);
                    b.set_cold_block(last);
                    runtime_call(om, b, funcs, &implicit, "hb_release", &[x], call_conv)?;
                    b.ins().jump(cont, &[]);
                    b.switch_to_block(cont);
                }
                Inst::Retain { value } => {
                    let x = b_use(b, reg(*value)?);
                    runtime_call(om, b, funcs, &implicit, "hb_retain", &[x], call_conv)?;
                }
                Inst::Release { value } => {
                    let x = b_use(b, reg(*value)?);
                    runtime_call(om, b, funcs, &implicit, "hb_release", &[x], call_conv)?;
                }
                Inst::FuncAddr { dst, name } => {
                    let id = *funcs.get(name).ok_or_else(|| {
                        Error(format!(
                            "{}: FuncAddr of unknown procedure '{name}'",
                            p.name
                        ))
                    })?;
                    let fr = om.declare_func_in_func(id, b.func);
                    let v = b.ins().func_addr(types::I64, fr);
                    b.def_var(reg(*dst)?, v);
                }
                Inst::ErrFlag { dst } => {
                    let r =
                        runtime_call(om, b, funcs, &implicit, "hb_error_check", &[], call_conv)?;
                    b.def_var(
                        reg(*dst)?,
                        r.ok_or_else(|| Error("hb_error_check returned nothing".into()))?,
                    );
                }
            }
        }
        match &blk.term {
            Terminator::Br(t) => {
                b.ins().jump(blocks[t.0 as usize], &[]);
            }
            Terminator::BrIf {
                cond,
                then,
                otherwise,
            } => {
                let c = b.use_var(reg(*cond)?);
                b.ins().brif(
                    c,
                    blocks[then.0 as usize],
                    &[],
                    blocks[otherwise.0 as usize],
                    &[],
                );
            }
            Terminator::Ret(v) => match v {
                Some(r) => {
                    let x = b.use_var(reg(*r)?);
                    b.ins().return_(&[x]);
                }
                None => {
                    b.ins().return_(&[]);
                }
            },
            Terminator::Unreachable => {
                b.ins().trap(TrapCode::unwrap_user(1));
            }
        }
    }
    let _ = module;
    Ok(())
}

fn b_use(b: &mut FunctionBuilder, v: Variable) -> Value {
    b.use_var(v)
}

fn zero(b: &mut FunctionBuilder, t: LTy) -> Value {
    match t {
        LTy::F32 => b.ins().f32const(0.0),
        LTy::F64 => b.ins().f64const(0.0),
        other => b.ins().iconst(clty(other), 0),
    }
}

fn func_id(
    om: &mut ObjectModule,
    funcs: &mut HashMap<String, FuncId>,
    name: &str,
    callee: &Callee,
    s: &Signature2,
    cc: CallConv,
) -> Result<FuncId, Error> {
    if let Some(id) = funcs.get(name) {
        return Ok(*id);
    }
    if matches!(callee, Callee::Internal(_)) {
        return err(format!("call to unknown procedure '{name}'"));
    }
    let id = om
        .declare_function(name, Linkage::Import, &cl_sig(cc, s))
        .map_err(|e| Error(format!("import {name}: {e}")))?;
    funcs.insert(name.to_string(), id);
    Ok(id)
}

fn runtime_call(
    om: &mut ObjectModule,
    b: &mut FunctionBuilder,
    funcs: &mut HashMap<String, FuncId>,
    implicit: &HashMap<&str, Signature2>,
    name: &str,
    args: &[Value],
    cc: CallConv,
) -> Result<Option<Value>, Error> {
    let s = implicit[name].clone();
    let id = func_id(om, funcs, name, &Callee::Runtime(name.to_string()), &s, cc)?;
    let fr = om.declare_func_in_func(id, b.func);
    let call = b.ins().call(fr, args);
    Ok(b.inst_results(call).first().copied())
}

fn convert(b: &mut FunctionBuilder, x: Value, from: LTy, to: LTy) -> Value {
    let (ff, tf) = (is_float(from), is_float(to));
    match (ff, tf) {
        (false, false) => {
            let (fs, ts) = (from.size(), to.size());
            if fs == ts {
                x
            } else if fs < ts {
                // Bytes are booleans (unsigned); wider ints are signed.
                if from == LTy::I8 {
                    b.ins().uextend(clty(to), x)
                } else {
                    b.ins().sextend(clty(to), x)
                }
            } else {
                b.ins().ireduce(clty(to), x)
            }
        }
        (false, true) => b.ins().fcvt_from_sint(clty(to), x),
        (true, false) => b.ins().fcvt_to_sint_sat(clty(to), x),
        (true, true) => {
            if from == to {
                x
            } else if from == LTy::F32 {
                b.ins().fpromote(types::F64, x)
            } else {
                b.ins().fdemote(types::F32, x)
            }
        }
    }
}
