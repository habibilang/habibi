use habibi_cranelift::*;
use habibi_ir::lir::*;
use object::{Object, ObjectSymbol};
use std::path::PathBuf;

fn sig(name: &str, params: &[LTy], ret: Option<LTy>) -> Signature {
    Signature {
        name: name.into(),
        params: params.to_vec(),
        ret,
    }
}

/// add(a,b), sum_to(n) with a loop, and main() that prints a string through the runtime,
/// calls libm's cos through the C ABI and returns 55 + int(cos(0)) = 56.
fn demo() -> LirModule {
    let add = LirProc {
        name: "add".into(),
        params: vec![(Reg(0), LTy::I64), (Reg(1), LTy::I64)],
        ret: Some(LTy::I64),
        locals: vec![],
        reg_types: vec![LTy::I64; 3],
        blocks: vec![Block {
            insts: vec![Inst::Bin {
                dst: Reg(2),
                kind: BinKind::Add,
                lhs: Reg(0),
                rhs: Reg(1),
            }],
            term: Terminator::Ret(Some(Reg(2))),
        }],
        export: true,
    };
    // locals: 0 = i, 1 = total. blocks: 0 entry, 1 head, 2 body, 3 exit
    let sum_to = LirProc {
        name: "sum_to".into(),
        params: vec![(Reg(0), LTy::I64)],
        ret: Some(LTy::I64),
        locals: vec![LTy::I64, LTy::I64],
        reg_types: vec![
            LTy::I64,
            LTy::I64,
            LTy::I64,
            LTy::I8,
            LTy::I64,
            LTy::I64,
            LTy::I64,
            LTy::I64,
        ],
        blocks: vec![
            Block {
                insts: vec![],
                term: Terminator::Br(BlockId(1)),
            },
            Block {
                insts: vec![
                    Inst::LoadLocal {
                        dst: Reg(1),
                        local: LocalId(0),
                    },
                    Inst::ICmp {
                        dst: Reg(3),
                        cmp: Cmp::Le,
                        lhs: Reg(1),
                        rhs: Reg(0),
                    },
                ],
                term: Terminator::BrIf {
                    cond: Reg(3),
                    then: BlockId(2),
                    otherwise: BlockId(3),
                },
            },
            Block {
                insts: vec![
                    Inst::LoadLocal {
                        dst: Reg(4),
                        local: LocalId(1),
                    },
                    Inst::LoadLocal {
                        dst: Reg(5),
                        local: LocalId(0),
                    },
                    Inst::Bin {
                        dst: Reg(4),
                        kind: BinKind::Add,
                        lhs: Reg(4),
                        rhs: Reg(5),
                    },
                    Inst::StoreLocal {
                        local: LocalId(1),
                        src: Reg(4),
                    },
                    Inst::ConstInt {
                        dst: Reg(6),
                        ty: LTy::I64,
                        value: 1,
                    },
                    Inst::Bin {
                        dst: Reg(5),
                        kind: BinKind::Add,
                        lhs: Reg(5),
                        rhs: Reg(6),
                    },
                    Inst::StoreLocal {
                        local: LocalId(0),
                        src: Reg(5),
                    },
                ],
                term: Terminator::Br(BlockId(1)),
            },
            Block {
                insts: vec![Inst::LoadLocal {
                    dst: Reg(7),
                    local: LocalId(1),
                }],
                term: Terminator::Ret(Some(Reg(7))),
            },
        ],
        export: false,
    };
    // regs: 0 text ptr, 1 len, 2 str obj, 3 ten, 4 sum, 5 one, 6 sum+1(add), 7 zero f64,
    //       8 cos, 9 cos as int, 10 result i64 (sum + int(cos)), 11 exit code i32
    let rt = vec![
        LTy::Ptr,
        LTy::I64,
        LTy::Ptr,
        LTy::I64,
        LTy::I64,
        LTy::I64,
        LTy::I64,
        LTy::F64,
        LTy::F64,
        LTy::I64,
        LTy::I64,
        LTy::I32,
    ];
    let main = LirProc {
        name: "main".into(),
        params: vec![],
        ret: Some(LTy::I32),
        locals: vec![],
        reg_types: rt,
        blocks: vec![Block {
            insts: vec![
                Inst::DataAddr {
                    dst: Reg(0),
                    data: 0,
                },
                Inst::ConstInt {
                    dst: Reg(1),
                    ty: LTy::I64,
                    value: 5,
                },
                Inst::Call {
                    dst: Some(Reg(2)),
                    callee: Callee::Runtime("hb_str_lit".into()),
                    args: vec![Reg(0), Reg(1)],
                    ret: Some(LTy::Ptr),
                },
                Inst::Call {
                    dst: None,
                    callee: Callee::Runtime("hb_println".into()),
                    args: vec![Reg(2)],
                    ret: None,
                },
                Inst::Release { value: Reg(2) },
                Inst::ConstInt {
                    dst: Reg(3),
                    ty: LTy::I64,
                    value: 10,
                },
                Inst::Call {
                    dst: Some(Reg(4)),
                    callee: Callee::Internal("sum_to".into()),
                    args: vec![Reg(3)],
                    ret: Some(LTy::I64),
                },
                Inst::ConstFloat {
                    dst: Reg(7),
                    ty: LTy::F64,
                    value: 0.0,
                },
                Inst::Call {
                    dst: Some(Reg(8)),
                    callee: Callee::Ajnabi {
                        lib: "m".into(),
                        symbol: "cos".into(),
                    },
                    args: vec![Reg(7)],
                    ret: Some(LTy::F64),
                },
                Inst::Convert {
                    dst: Reg(9),
                    to: LTy::I64,
                    src: Reg(8),
                },
                Inst::Call {
                    dst: Some(Reg(10)),
                    callee: Callee::Internal("add".into()),
                    args: vec![Reg(4), Reg(9)],
                    ret: Some(LTy::I64),
                },
                Inst::Convert {
                    dst: Reg(11),
                    to: LTy::I32,
                    src: Reg(10),
                },
            ],
            term: Terminator::Ret(Some(Reg(11))),
        }],
        export: true,
    };
    let mut m = LirModule {
        name: "demo".into(),
        procs: vec![add, sum_to, main],
        data: vec![DataItem {
            bytes: b"Salam\0".to_vec(),
        }],
        runtime_imports: vec![
            sig("hb_str_lit", &[LTy::Ptr, LTy::I64], Some(LTy::Ptr)),
            sig("hb_println", &[LTy::Ptr], None),
        ],
        ajnabi_imports: vec![AjnabiImport {
            lib: "m".into(),
            sig: sig("cos", &[LTy::F64], Some(LTy::F64)),
        }],
        ..Default::default()
    };
    m.need_lib("m");
    m
}

fn names(obj: &object::File, undefined: bool) -> Vec<String> {
    obj.symbols()
        .filter(|s| s.is_undefined() == undefined)
        .filter_map(|s| s.name().ok().map(|n| n.trim_start_matches('_').to_string()))
        .collect()
}

#[test]
fn every_target_produces_a_parsable_object_with_the_right_symbols() {
    let m = demo();
    for t in Target::all() {
        let bytes = compile(&m, &t).unwrap_or_else(|e| panic!("{}: {e}", t.name()));
        let obj = object::File::parse(&*bytes).unwrap_or_else(|e| panic!("{}: {e}", t.name()));
        let (fmt, arch) = (obj.format(), obj.architecture());
        match t.os() {
            "linux" | "freebsd" => assert_eq!(fmt, object::BinaryFormat::Elf),
            "windows" => assert_eq!(fmt, object::BinaryFormat::Coff),
            "macos" => assert_eq!(fmt, object::BinaryFormat::MachO),
            _ => unreachable!(),
        }
        assert_eq!(
            arch,
            if t.name().starts_with("aarch64") {
                object::Architecture::Aarch64
            } else {
                object::Architecture::X86_64
            },
            "{}",
            t.name()
        );
        let defined = names(&obj, false);
        let undef = names(&obj, true);
        for want in ["add", "main"] {
            assert!(
                defined.iter().any(|n| n == want),
                "{}: {want} not defined in {defined:?}",
                t.name()
            );
        }
        for want in ["hb_str_lit", "hb_println", "hb_release", "cos"] {
            assert!(
                undef.iter().any(|n| n == want),
                "{}: {want} not undefined in {undef:?}",
                t.name()
            );
        }
        assert!(
            !undef.iter().any(|n| n == "sum_to" || n == "add"),
            "internal calls must resolve inside the object"
        );
    }
}

#[test]
fn x86_64_linux_object_uses_the_documented_relocations() {
    use object::{ObjectSection, RelocationKind};
    let bytes = compile(&demo(), &Target::parse("x86_64-unknown-linux-gnu").unwrap()).unwrap();
    let obj = object::File::parse(&*bytes).unwrap();
    let mut kinds = std::collections::BTreeSet::new();
    for s in obj.sections() {
        for (_, r) in s.relocations() {
            kinds.insert(format!("{:?}", r.kind()));
            assert_ne!(
                format!("{:?}", r.kind()),
                format!("{:?}", RelocationKind::Absolute),
                "no absolute code relocations expected"
            );
        }
    }
    assert!(!kinds.is_empty(), "expected relocations");
}

fn rt_archive() -> Option<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lib = root.join("target/rt/libhabibi_rt.a");
    if !lib.exists() {
        let ok = std::process::Command::new(env!("CARGO"))
            .args(["build", "--profile", "rt", "-p", "habibi-rt-static"])
            .current_dir(&root)
            .status()
            .ok()?
            .success();
        if !ok {
            return None;
        }
    }
    lib.exists().then_some(lib)
}

/// Oracle only: the system `cc` links our object with the runtime archive and we run it.
#[test]
fn linked_with_the_system_cc_it_runs_and_gives_the_right_answer() {
    // The object is x86-64; the system linker on an arm64 host cannot take it.
    if !cfg!(target_arch = "x86_64") {
        eprintln!("skipped: not an x86-64 host");
        return;
    }
    let Some(rt) = rt_archive() else {
        eprintln!("skipped: libhabibi_rt.a could not be built");
        return;
    };
    if std::process::Command::new("cc")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipped: no cc");
        return;
    }
    let dir = std::env::temp_dir().join(format!("habibi-cl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let obj = compile(&demo(), &Target::parse("x86_64-unknown-linux-gnu").unwrap()).unwrap();
    std::fs::write(dir.join("demo.o"), obj).unwrap();
    let exe = dir.join("demo");
    let link = std::process::Command::new("cc")
        .arg(dir.join("demo.o"))
        .arg(&rt)
        .arg("-lm")
        .arg("-o")
        .arg(&exe)
        .output()
        .unwrap();
    assert!(
        link.status.success(),
        "{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let run = std::process::Command::new(&exe).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "Salam\n");
    assert_eq!(run.status.code(), Some(56));
}

#[test]
fn float_int_and_struct_memory_operations() {
    // fn f(p: ptr, x: f64) -> f64 { p[8] = x * 2.0; return p[8] + (i32 p[0] as f64) }
    let f = LirProc {
        name: "f".into(),
        params: vec![(Reg(0), LTy::Ptr), (Reg(1), LTy::F64)],
        ret: Some(LTy::F64),
        locals: vec![],
        reg_types: vec![
            LTy::Ptr,
            LTy::F64,
            LTy::F64,
            LTy::F64,
            LTy::F64,
            LTy::I32,
            LTy::F64,
            LTy::F64,
        ],
        blocks: vec![Block {
            insts: vec![
                Inst::ConstFloat {
                    dst: Reg(2),
                    ty: LTy::F64,
                    value: 2.0,
                },
                Inst::Bin {
                    dst: Reg(3),
                    kind: BinKind::FMul,
                    lhs: Reg(1),
                    rhs: Reg(2),
                },
                Inst::Store {
                    ty: LTy::F64,
                    base: Reg(0),
                    offset: 8,
                    src: Reg(3),
                },
                Inst::Load {
                    dst: Reg(4),
                    ty: LTy::F64,
                    base: Reg(0),
                    offset: 8,
                },
                Inst::Load {
                    dst: Reg(5),
                    ty: LTy::I32,
                    base: Reg(0),
                    offset: 0,
                },
                Inst::Convert {
                    dst: Reg(6),
                    to: LTy::F64,
                    src: Reg(5),
                },
                Inst::Bin {
                    dst: Reg(7),
                    kind: BinKind::FAdd,
                    lhs: Reg(4),
                    rhs: Reg(6),
                },
            ],
            term: Terminator::Ret(Some(Reg(7))),
        }],
        export: true,
    };
    let m = LirModule {
        name: "mem".into(),
        procs: vec![f],
        ..Default::default()
    };
    for t in Target::all() {
        compile(&m, &t).unwrap_or_else(|e| panic!("{}: {e}", t.name()));
    }
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    let mut m = demo();
    m.procs[2].blocks[0].insts.push(Inst::Call {
        dst: None,
        callee: Callee::Internal("ghost".into()),
        args: vec![],
        ret: None,
    });
    let e = compile(&m, &Target::parse("x86_64-unknown-linux-gnu").unwrap()).unwrap_err();
    assert!(e.0.contains("ghost"), "{e}");
    assert!(Target::parse("not-a-target").is_err());
}

#[test]
fn incremental_cache_skips_lowering_and_codegen_on_a_hit() {
    let dir = std::env::temp_dir().join(format!("habibi-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cache = Cache::new(&dir);
    let t = Target::parse("x86_64-unknown-linux-gnu").unwrap();
    let lowered = std::cell::Cell::new(0);
    let run = |hir: &[u8], imports: &[String], target: &Target| {
        cache
            .compile_cached(
                &CacheKey {
                    module: "demo",
                    hir,
                    import_interface_hashes: imports,
                },
                target,
                || -> Result<LirModule, String> {
                    lowered.set(lowered.get() + 1);
                    Ok(demo())
                },
            )
            .unwrap()
    };
    let a = run(b"hir v1", &["i1".into()], &t);
    assert_eq!(
        (
            cache.hits.load(std::sync::atomic::Ordering::Relaxed),
            cache.misses.load(std::sync::atomic::Ordering::Relaxed),
            lowered.get()
        ),
        (0, 1, 1)
    );
    let b = run(b"hir v1", &["i1".into()], &t);
    assert_eq!(
        (
            cache.hits.load(std::sync::atomic::Ordering::Relaxed),
            lowered.get()
        ),
        (1, 1),
        "unchanged module must not be lowered again"
    );
    assert_eq!(a, b);
    run(b"hir v2", &["i1".into()], &t); // body changed
    run(b"hir v2", &["i2".into()], &t); // an imported interface changed
    run(
        b"hir v2",
        &["i2".into()],
        &Target::parse("aarch64-unknown-linux-gnu").unwrap(),
    ); // other target
    assert_eq!(lowered.get(), 4);
    run(
        b"hir v2",
        &["i2".into()],
        &Target::parse("aarch64-unknown-linux-gnu").unwrap(),
    );
    assert_eq!(lowered.get(), 4, "each target keeps its own entry");
    assert!(dir.join("x86_64-unknown-linux-gnu/demo.o").exists());
    assert!(dir.join("x86_64-unknown-linux-gnu/demo.hir.bin").exists());
    // A deleted object file is a miss, not an error.
    std::fs::remove_file(dir.join("aarch64-unknown-linux-gnu/demo.o")).unwrap();
    run(
        b"hir v2",
        &["i2".into()],
        &Target::parse("aarch64-unknown-linux-gnu").unwrap(),
    );
    assert_eq!(lowered.get(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}
