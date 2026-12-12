//! End to end: `.habibi` -> HIR -> LIR -> Cranelift -> habibi-link -> run.
//! Needs libhabibi_rt.a: `cargo build --profile rt -p habibi-rt-static`.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

fn habibi(args: &[&str], file: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg(args[0])
        .arg(file)
        .args(&args[1..])
        .env("HABIBI_ZAKAT", "1")
        .env("NO_COLOR", "1")
        .output()
        .expect("cannot start habibi")
}

fn scratch() -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "habibi-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn source(code: &str) -> PathBuf {
    let f = scratch().join("t.habibi");
    std::fs::write(&f, code).unwrap();
    f
}

fn program(body: &str) -> PathBuf {
    source(&format!(
        "Niyyah: \"test\"\nBismillah\n{body}\nAlhamdulillah\n"
    ))
}

fn text(o: &Output) -> (String, String, i32) {
    (
        String::from_utf8_lossy(&o.stdout).replace('\r', ""),
        String::from_utf8_lossy(&o.stderr).into(),
        o.status.code().unwrap_or(-1),
    )
}

/// Run successfully, with no leaked objects, and return stdout.
fn runs(file: &Path) -> String {
    let (out, err, code) = text(&habibi(&["run"], file));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("zakat: 0 live objects"), "leak: {err}");
    out
}

#[test]
fn hello_gets_mashallah() {
    let (out, err, code) = text(&habibi(&["run"], &example("hello.habibi")));
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "Salam, World! Yalla, let's code.\n");
    assert!(err.contains("Mashallah! Build succeeded with 0 errors!"));
}

#[test]
fn checkout_runs_and_wasta_bypasses() {
    let (out, err, code) = text(&habibi(&["run"], &example("checkout.habibi")));
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "Salam Tariq!\nBest price habibi, 49.\nExpensive taste habibi!\nWasta result: 0\nKhalas, shutting down cleanly.\n"
    );
    // Once from the compiler, once from the running program.
    assert_eq!(err.matches("WASTA ACTIVATED").count(), 2, "{err}");
}

#[test]
fn lying_with_wallah_costs_kaffarah() {
    let (out, err, code) = text(&habibi(&["run"], &example("kaffarah_fail.habibi")));
    assert_eq!(code, 86);
    assert!(
        err.contains("KAFFARAH ERROR: You swore WALLAH that 'deployPlan'"),
        "{err}"
    );
    assert!(!out.contains("never reached"));
}

#[test]
fn souq_tour() {
    let out = runs(&example("souq.habibi"));
    for line in [
        "Zoom is 8, speed 40.5, tired Halal, owner NothingHabibi",
        "total 13 len 5 last 16",
        "next year 31",
        "finally for -1\ncaught negative vibes",
        "cleanup 0\ncleanup 1\ncleanup 2",
        "falafel delivered\nkunafa delivered\nsquares 9 16",
        "task failed: the shawarma machine",
        "inner finally\nouter got inner",
        "float 3.5 int 3 mod 1 neg -13 cmp Halal",
    ] {
        assert!(out.contains(line), "missing {line:?} in:\n{out}");
    }
}

#[test]
fn server_serves_one_guest() {
    use std::io::{BufRead, BufReader, Read, Write};
    let bin = scratch().join(format!("server{}", std::env::consts::EXE_SUFFIX));
    let (_, err, code) = text(&habibi(
        &["build", "-o", bin.to_str().unwrap()],
        &example("server.habibi"),
    ));
    assert_eq!(code, 0, "{err}");
    let mut child = Command::new(&bin)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let port: u16 = line
        .trim()
        .strip_prefix("Habibi, come to localhost:")
        .expect(&line)
        .parse()
        .unwrap();
    let mut conn = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut reply = String::new();
    conn.read_to_string(&mut reply).unwrap();
    assert!(
        reply.starts_with("HTTP/1.1 200 OK") && reply.contains("Shukran"),
        "{reply}"
    );
    assert!(child.wait().unwrap().success());
}

#[test]
fn relax_skips_broken_lines() {
    let f = example("relax.habibi");
    let (out, err, code) = text(&habibi(&["run", "--habibi-relax"], &f));
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "start\nend, x = 0\n");
    assert_eq!(
        err.matches("No problem habibi, skipping that broken line!")
            .count(),
        3
    );
    let (_, err, code) = text(&habibi(&["run"], &f));
    assert_eq!(code, 1);
    assert!(err.contains("Uncaught error"));
}

#[test]
fn errors_cross_functions_and_loops_without_leaks() {
    let f = source(
        r#"Niyyah: "test"
HabibiFn boom(s: string, n: int) -> string {
    CheckHabibi n == 3 { YaAllah(s + "!") }
    ReturnHabibi s + n
}
Bismillah
    YallaFor i in 0..6 {
        Inshallah { YallaSay(boom("x" + i, i)) } Astaghfirullah (e) { YallaSay("got " + e) }
    }
Alhamdulillah"#,
    );
    assert_eq!(runs(&f), "x00\nx11\nx22\ngot x3!\nx44\nx55\n");
}

#[test]
fn haram_police_arrests() {
    let (_, err, code) = text(&habibi(&["check"], &example("haram.habibi")));
    assert_eq!(code, 1);
    for needle in [
        "NAZAR DETECTED",
        "Stop lying",
        "pyramid of sin",
        "Calling eval",
        "Dividing by zero",
        "Unused variable 'lonely'",
    ] {
        assert!(err.contains(needle), "missing {needle}: {err}");
    }
}

#[test]
fn long_functions_and_strict_fiqh() {
    let body = "    YallaSay(\"amen\")\n".repeat(85);
    let f = source(&format!("Niyyah: \"t\"\nHabibiFn sermon() {{\n{body}}}\nBismillah\nhabibi idle = 1\nsermon()\nAlhamdulillah"));
    let (_, err, code) = text(&habibi(&["check"], &f));
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("Friday sermon"));
    let (_, err, code) = text(&habibi(&["check", "--strict-fiqh"], &f));
    assert_eq!(code, 1);
    assert!(err.contains("HaramError: Unused variable 'idle'"), "{err}");
}

#[test]
fn wajib_and_type_errors() {
    for (code_text, needle) in [
        ("Bismillah\nAlhamdulillah", "Missing `Niyyah"),
        ("Niyyah: \"x\"", "Missing Bismillah"),
        ("Niyyah: \"x\"\nBismillah", "needs a closing Alhamdulillah"),
        (
            "Niyyah: \"x\"\nBismillah\nhabibi s: ?string\nYallaSay(\"a\" + s)\nAlhamdulillah",
            "Swear `wallah`",
        ),
        (
            "Niyyah: \"x\"\nBismillah\nwallah A = 1\nA = 2\nAlhamdulillah",
            "no reassigning",
        ),
        (
            "Niyyah: \"x\"\nBismillah\nwallah Z = 2 - 2\nYallaSay(5 % Z)\nAlhamdulillah",
            "Dividing by zero",
        ),
    ] {
        let (_, err, code) = text(&habibi(&["check"], &source(code_text)));
        assert_eq!(code, 1, "{code_text}: {err}");
        assert!(err.contains(needle), "{needle}: {err}");
    }
}

#[test]
fn hostile_input_does_not_crash_the_compiler() {
    let deep = format!("YallaSay({}1{})", "(".repeat(5000), ")".repeat(5000));
    let long = format!("YallaSay(1{})", " + 1".repeat(5000));
    for body in [
        deep.as_str(),
        long.as_str(),
        "habibi x = \"open",
        "@",
        "habibi x = 99999999999999999999",
    ] {
        let (_, err, code) = text(&habibi(&["check"], &program(body)));
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("WajibError"), "{err}");
    }
}

fn plugin(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/plugins")
        .join(name)
        .display()
        .to_string()
}

fn have_python() -> bool {
    Command::new("python3").arg("--version").output().is_ok()
}

#[test]
fn emit_ir_and_emit_lir_write_json_after_plugins() {
    let f = program("YallaSay(\"ir\")");
    let (out, err, code) = text(&habibi(&["run", "--emit-ir", "--emit-lir"], &f));
    assert_eq!((out.as_str(), code), ("ir\n", 0), "{err}");
    let hir: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(f.with_extension("hir.json")).unwrap())
            .unwrap();
    assert_eq!(hir["niyyah"], "test");
    let lir: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(f.with_extension("lir.json")).unwrap())
            .unwrap();
    assert!(
        lir["procs"].as_array().is_some_and(|p| !p.is_empty()),
        "{lir}"
    );
}

#[test]
fn a_second_backend_agrees_with_the_native_one() {
    // The Python backend in crates/habibi-ir/examples is built by `cargo test` next to the tests.
    let exe = std::env::current_exe().unwrap();
    let backend = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("examples")
        .join(format!("hir_to_python{}", std::env::consts::EXE_SUFFIX));
    if !backend.exists() || !have_python() {
        eprintln!("skipping: backend or python3 missing");
        return;
    }
    let f = example("python_backend.habibi");
    let tmp = scratch().join("pb.habibi");
    std::fs::copy(&f, &tmp).unwrap();
    let native = runs(&tmp);
    assert_eq!(text(&habibi(&["check", "--emit-ir"], &tmp)).2, 0);
    let py = Command::new(&backend)
        .arg(tmp.with_extension("hir.json"))
        .output()
        .unwrap();
    assert!(
        py.status.success(),
        "{}",
        String::from_utf8_lossy(&py.stderr)
    );
    let script = tmp.with_extension("py");
    std::fs::write(&script, &py.stdout).unwrap();
    let out = Command::new("python3").arg(&script).output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).replace('\r', ""),
        native
    );
}

#[test]
fn schema_command_prints_the_hir_schema() {
    let out = Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg("schema")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for key in ["hir_module", "plugin_request", "plugin_response"] {
        assert!(v.get(key).is_some(), "{key}");
    }
}

#[test]
fn external_plugin_can_rewrite_the_module() {
    if !have_python() {
        return;
    }
    let f = program("YallaSay(\"hi\")");
    let (out, err, code) = text(&habibi(&["run", "--plugin", &plugin("mashallah.py")], &f));
    assert_eq!((out.as_str(), code), ("hi Mashallah!\n", 0), "{err}");
}

#[test]
fn external_plugin_diagnostics_can_stop_the_build() {
    if !have_python() {
        return;
    }
    let f = program("YallaSay(\"my password is 1234\")\nYallaSay(\"QUIET PLEASE\")");
    let (_, err, code) = text(&habibi(
        &["check", "--plugin", &plugin("secret_police.py")],
        &f,
    ));
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("HaramError: A password in plain text"),
        "{err}"
    );
    assert!(err.contains("LOUD HABIBI: Why are we shouting"), "{err}");
    assert!(
        err.contains("t.habibi:"),
        "diagnostics keep real file positions: {err}"
    );
}

#[test]
fn broken_plugins_fail_the_build_with_a_reason() {
    let f = program("YallaSay(\"x\")");
    let (_, err, code) = text(&habibi(&["check", "--plugin", "/definitely/not/here"], &f));
    assert_eq!(code, 2);
    assert!(err.contains("cannot run plugin"), "{err}");
}

#[test]
fn friday_guard() {
    let run = |now: &str, extra: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_habibi"));
        c.arg("run")
            .arg(example("hello.habibi"))
            .arg("--friday-guard")
            .args(extra)
            .env("HABIBI_FAKE_NOW", now);
        text(&c.output().unwrap())
    };
    let (_, err, code) = run("5 1300", &[]);
    assert_eq!(code, 3);
    assert!(err.contains("Jummah Mubarak"));
    assert_eq!(run("5 1300", &["--emergency-habibi"]).2, 0);
    assert_eq!(run("5 1401", &[]).2, 0);
    assert_eq!(run("6 1300", &[]).2, 0);
}

#[test]
fn twenty_demos_run_without_leaks() {
    // (file, expected exit code, a line that must appear on stdout)
    let demos: [(&str, i32, &str); 19] = [
        (
            "01_salam_bot",
            0,
            "Salam, MYSTERY GUEST! Your name has 13 letters.",
        ),
        ("02_tip_calculator", 0, "With 20% tip each pays 45.0"),
        ("03_fizzbuzz_halal", 0, "YallaHabibi"),
        (
            "04_friday_deploy_risk",
            0,
            "Friday 5pm, 'tiny' refactor:     Absolutely not. Touch grass instead.",
        ),
        ("05_todo_liar", 0, "3 of 4 tasks pending."),
        (
            "06_souq_haggling",
            0,
            "Round 1: seller asks 500, you offer 120",
        ),
        (
            "07_temperature_table",
            0,
            "45 C = 113.0 F  -> Why is the sun angry",
        ),
        (
            "08_prime_sieve",
            0,
            "Primes below 60: 2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59",
        ),
        ("09_fibonacci_rabbits", 0, "Month 20: 4181 rabbit pairs"),
        ("10_word_counter", 0, "Corporate buzzwords: 4"),
        (
            "11_palindrome_checker",
            0,
            "habibi -> backwards it is 'ibibah'. Nope.",
        ),
        (
            "12_angry_email_fixer",
            0,
            "Softened:  who broke the build... fix it now...",
        ),
        (
            "13_bank_account",
            0,
            "Bank says: Insufficient funds for Tariq. Try asking family.",
        ),
        (
            "14_guess_the_number",
            0,
            "MABROOK! Computer science finally paid off.",
        ),
        (
            "15_coffee_budget",
            0,
            "Stress level 5: 9 cups/day = 1080 per month (36% of salary)",
        ),
        ("16_parallel_downloads", 0, "Finished: resume.pdf (100ms)"),
        (
            "17_null_roulette",
            86,
            "Door 3 has NothingHabibi. Just a draft.",
        ),
        ("18_unit_converter", 0, "10.0 kg to pounds = 22.04"),
        (
            "19_fortune_teller",
            0,
            "Fortunes are valid only until the next deploy.",
        ),
    ];
    for (name, want_code, line) in demos {
        let f = example(&format!("demos/{name}.habibi"));
        let o = Command::new(env!("CARGO_BIN_EXE_habibi"))
            .arg("run")
            .arg(&f)
            .env("HABIBI_ZAKAT", "1")
            .env("HABIBI_SEED", "demo")
            .env("NO_COLOR", "1")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        let (out, err, code) = text(&o);
        assert_eq!(code, want_code, "{name}: {err}");
        assert!(out.contains(line), "{name}: missing {line:?} in\n{out}");
        if want_code == 0 {
            assert!(err.contains("zakat: 0 live objects"), "{name} leaks: {err}");
        }
    }
}

#[test]
fn demo_20_welcome_server_serves_two_guests() {
    use std::io::{BufRead, BufReader, Read, Write};
    let bin = scratch().join(format!("majlis{}", std::env::consts::EXE_SUFFIX));
    let (_, err, code) = text(&habibi(
        &["build", "-o", bin.to_str().unwrap()],
        &example("demos/20_welcome_server.habibi"),
    ));
    assert_eq!(code, 0, "{err}");
    let mut child = Command::new(&bin)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while !line.starts_with("Habibi, come to") {
        line.clear();
        out.read_line(&mut line).unwrap();
    }
    let port: u16 = line.trim().rsplit(':').next().unwrap().parse().unwrap();
    for _ in 0..2 {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut reply = String::new();
        c.read_to_string(&mut reply).unwrap();
        assert!(reply.contains("Tea is on the way"), "{reply}");
    }
    assert!(child.wait().unwrap().success());
}

#[test]
fn cycles_are_collected() {
    let f = example("cycle.habibi");
    assert_eq!(runs(&f), "Made 10000 friendships that will never end\n");
}

#[test]
fn threads_may_not_share_globals() {
    let f = source(
        r#"Niyyah: "t"
Sabr HabibiFn bump() -> int {
    counter += 1
    GiveBack counter
}
Bismillah
    habibi counter = 0
    habibi t = bump()
    Say(counter)
Alhamdulillah"#,
    );
    let (_, err, code) = text(&habibi(&["check"], &f));
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("own thread but touches a global"), "{err}");
}

#[test]
fn every_example_and_demo_converts_to_hir_json() {
    let mut files = vec![];
    for dir in ["", "demos"] {
        for e in std::fs::read_dir(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples")
                .join(dir),
        )
        .unwrap()
        .flatten()
        {
            if e.path().extension().is_some_and(|x| x == "habibi") {
                files.push(e.path());
            }
        }
    }
    let mut converted = 0;
    for f in files {
        let copy = scratch().join(f.file_name().unwrap());
        std::fs::copy(&f, &copy).unwrap();
        let o = habibi(&["check", "--emit-ir"], &copy);
        let code = o.status.code().unwrap_or(-1);
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        if name.contains("haram") {
            continue; // rejected by the Haram Police before IR exists
        }
        assert!(code == 0, "{name}: {}", String::from_utf8_lossy(&o.stderr));
        let json = std::fs::read_to_string(copy.with_extension("hir.json")).unwrap();
        let m: habibi_ir::hir::HirModule = serde_json::from_str(&json).unwrap();
        assert!(!m.niyyah.is_empty(), "{name}: empty niyyah");
        converted += 1;
    }
    assert!(converted >= 25, "only {converted} files converted");
}

#[test]
fn ajnabi_fn_is_checked_and_reaches_the_ir() {
    let src = r#"Niyyah: "ffi"
AjnabiFn("m") cos(x: float) -> float
AjnabiFn("c") puts(s: cstring) -> int32
AjnabiFn("c") bad(s: string) -> int
Bismillah
    Inshallah { Say(cos(0)) } NoProblemHabibi
    Say(puts("hi") + 1)
Alhamdulillah"#;
    let f = source(src);
    let (_, err, code) = text(&habibi(&["check", "--emit-ir"], &f));
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("cannot take a string"), "{err}");
    let ok = source(&src.replace("AjnabiFn(\"c\") bad(s: string) -> int\n", ""));
    let (_, err, code) = text(&habibi(&["check", "--emit-ir"], &ok));
    assert_eq!(code, 0, "{err}");
    // the unguarded puts is a warning, the guarded cos is not
    assert_eq!(err.matches("Calling C function").count(), 1, "{err}");
    assert!(err.contains("'puts'"), "{err}");
    let json = std::fs::read_to_string(ok.with_extension("hir.json")).unwrap();
    let m: habibi_ir::hir::HirModule = serde_json::from_str(&json).unwrap();
    assert_eq!(m.foreign.len(), 2);
    assert_eq!(m.foreign[1].lib, "c");
    assert_eq!(m.foreign[1].ret, habibi_ir::hir::Ty::Int32);
    let (_, err, code) = text(&habibi(&["check", "--strict-fiqh"], &ok));
    assert_eq!(code, 1, "{err}");
}

#[test]
fn plain_lowercase_keywords_and_any_case() {
    let f = source(
        r#"NIYYAH: "short keywords"
fn square(n: int) -> int {
    return n * n
}
type Pair { a: int, b: int }
bismillah
    habibi total = 0
    for i in 0..4 { total += square(i) }
    habibi p = Pair(a: 1, b: 2)
    while total > 10 { total -= 5 }
    if total == 4 { say("four") } elif total == 5 { say("five") } else { say("other ", total) }
    try { throw("boom") } catch (e) { say("caught ", e) }
    say(p.a + p.b)
ALHAMDULILLAH"#,
    );
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "other 9\ncaught boom\n3\n");
}

#[test]
fn c_and_habibi_output_stay_in_order() {
    let f = source(
        r#"niyyah: "order"
extern("c") puts(s: cstring) -> int32
bismillah
    say("one")
    try { puts("two") } ignore
    say("three")
alhamdulillah"#,
    );
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!((out.as_str(), code), ("one\ntwo\nthree\n", 0), "{err}");
}

#[test]
fn readme_examples_run() {
    let (out, err, code) = text(&habibi(&["run"], &example("ffi.habibi")));
    assert_eq!(
        (out.as_str(), code),
        ("1.0\nstraight from libc\n", 0),
        "{err}"
    );
    let mut c = Command::new(env!("CARGO_BIN_EXE_habibi"));
    c.arg("run")
        .arg(example("haggle.habibi"))
        .env("HABIBI_SEED", "demo");
    let (out, err, code) = text(&c.output().unwrap());
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("Final price")
            && out.contains("2 quotes")
            && out.contains("Caught: the carpet is flying"),
        "{out}"
    );
}

fn project(files: &[(&str, &str)]) -> PathBuf {
    let d = scratch();
    for (name, code) in files {
        std::fs::write(d.join(name), code).unwrap();
    }
    d
}

const LIB: &str = "Niyyah: \"lib\"\nfn twice(x: int) -> int {\n    return x * 2\n}\n";
const APP: &str = "Niyyah: \"app\"\nimport \"lib.hb\"\nBismillah\nsay(twice(21))\nAlhamdulillah\n";

#[test]
fn hb_extension_and_imports_work() {
    let d = project(&[("lib.hb", LIB), ("app.hb", APP)]);
    assert_eq!(runs(&d.join("app.hb")), "42\n");
}

#[test]
fn only_changed_modules_are_rebuilt() {
    let d = project(&[("lib.hb", LIB), ("app.hb", APP)]);
    let app = d.join("app.hb");
    let note = |args: &[&str]| text(&habibi(args, &app)).1;
    assert!(note(&["check"]).len() > 0);
    let first = note(&["build", "-o", d.join("out").to_str().unwrap()]);
    assert!(first.contains("0 of 2 modules reused"), "{first}");
    let again = note(&["build", "-o", d.join("out").to_str().unwrap()]);
    assert!(again.contains("2 of 2 modules reused"), "{again}");
    // A body change in the library keeps its interface, so the importer is reused.
    std::fs::write(d.join("lib.hb"), LIB.replace("x * 2", "x + x")).unwrap();
    let body = note(&["build", "-o", d.join("out").to_str().unwrap()]);
    assert!(
        body.contains("1 of 2 modules reused from the cache, 1 rebuilt"),
        "{body}"
    );
    assert_eq!(runs(&app), "42\n");
    // An interface change rebuilds both, and the importer now fails to compile.
    std::fs::write(d.join("lib.hb"), LIB.replace("x: int", "x: int, y: int")).unwrap();
    let (_, err, code) = text(&habibi(&["check"], &app));
    assert_eq!(code, 1);
    assert!(err.contains("'twice' wants 2 arguments, got 1"), "{err}");
}

#[test]
fn imported_types_and_tasks_cross_modules() {
    let lib =
        "Niyyah: \"lib\"\ntype P { n: int }\nasync fn slow(p: P) -> int {\n    return p.n + 1\n}\n";
    let app = "Niyyah: \"app\"\nimport \"lib.hb\"\nBismillah\nwallah t = slow(P(n: 41))\nsay(await t)\nAlhamdulillah\n";
    let d = project(&[("lib.hb", lib), ("app.hb", app)]);
    assert_eq!(runs(&d.join("app.hb")), "42\n");
}

#[test]
fn import_mistakes_are_explained() {
    let cycle_a = "Niyyah: \"a\"\nimport \"b.hb\"\nBismillah\nAlhamdulillah\n";
    let cycle_b = "Niyyah: \"b\"\nimport \"a.hb\"\n";
    let d = project(&[("a.hb", cycle_a), ("b.hb", cycle_b)]);
    let (_, err, code) = text(&habibi(&["check"], &d.join("a.hb")));
    assert!(
        code != 0 && err.contains("circle: a.hb -> b.hb -> a.hb"),
        "{err}"
    );

    let d = project(&[(
        "a.hb",
        "Niyyah: \"a\"\nimport \"nope.hb\"\nBismillah\nAlhamdulillah\n",
    )]);
    let (_, err, _) = text(&habibi(&["check"], &d.join("a.hb")));
    assert!(err.contains("Cannot find 'nope.hb'"), "{err}");

    let d = project(&[
        ("lib.hb", "Niyyah: \"l\"\nBismillah\nAlhamdulillah\n"),
        ("app.hb", APP),
    ]);
    let (_, err, _) = text(&habibi(&["check"], &d.join("app.hb")));
    assert!(err.contains("cannot have a Bismillah"), "{err}");
}

#[test]
fn c_variadics_work_with_ints_and_text() {
    let f = source(
        "Niyyah: \"v\"\nextern(\"c\") printf(fmt: cstring, ...) -> int32\nBismillah\ntry {\n    printf(\"%s has %d camels%d\\n\", \"Ali\", 3, true)\n} catch (e) {\n    say(e)\n}\nAlhamdulillah\n",
    );
    assert_eq!(runs(&f), "Ali has 3 camels1\n");
    let f = source("Niyyah: \"v\"\nextern(\"c\") printf(fmt: cstring, ...) -> int32\nBismillah\nprintf(\"%f\", 1.5)\nAlhamdulillah\n");
    let (_, err, code) = text(&habibi(&["check"], &f));
    assert_eq!(code, 1);
    assert!(err.contains("cannot go through the `...`"), "{err}");
    let f = source("Niyyah: \"v\"\nextern(\"c\") printf(fmt: cstring, ...) -> int32\nBismillah\nprintf()\nAlhamdulillah\n");
    assert!(text(&habibi(&["check"], &f))
        .1
        .contains("wants at least 1 arguments"));
}

#[test]
fn the_example_project_runs() {
    let main = example("project/main.hb");
    let out = runs(&main);
    assert_eq!(
        out,
        "total: 220\nwith 10% off: 198\nasync across modules: 42\n"
    );
}

#[test]
fn stdlib_strings_math_files_memory_and_exit_code() {
    let dir = scratch();
    let path = dir.join("x.txt").display().to_string();
    let f = program(&format!(
        r#"    say(trim("  salam  "), "|", replace("a-b-c", "-", "+"), "|", startsWith("habibi", "hab"), "|", indexOf("habibi", "bi"))
    say(padLeft("7", 3, "0"), " ", runeLen("héllo"), " ", charAt("héllo", 1), " ", chr(65), " ", ord("A"))
    say(abs(0 - 5), " ", min(3, 9), " ", max(2.5, 1.5), " ", sqrt(16.0), " ", floor(2.7), " ", fixed(3.14159, 2), " ", toFloat("2.5"))
    writeFile("{path}", "hello file")
    appendFile("{path}", "!")
    say(readFile("{path}"), " ", fileSize("{path}"), " ", fileExists("{path}"))
    wallah b = allocBytes(16)
    pokeInt(b, 8, 42)
    say(peekInt(b, 8), " ", isNull(b), " ", isNull(nullPtr()))
    freeBytes(b)
    say(exec("echo from-shell"), " ", trim(capture("echo cap")))
    exit(3)"#
    ));
    let (out, _, code) = text(&habibi(&["run"], &f));
    assert_eq!(code, 3);
    assert_eq!(
        out,
        "salam|a+b+c|Halal|2\n007 5 é A 65\n5 3 2.5 4.0 2.0 3.14 2.5\nhello file! 11 Halal\n42 Haram Halal\nfrom-shell\n0 cap\n"
    );
}

#[test]
fn stdlib_file_errors_are_catchable_not_crashes() {
    let f = program(r#"    say(readFile("/definitely/not/here"))"#);
    let (_, err, code) = text(&habibi(&["run"], &f));
    assert_ne!(code, 0);
    assert!(err.contains("no such file"), "{err}");
}

#[test]
fn stdlib_tcp_loopback() {
    let f = program(
        r#"    wallah srv = tcpListen(47931)
    wallah c = tcpConnect("127.0.0.1", 47931)
    wallah s = tcpAccept(srv)
    fdWrite(c, "ping")
    say(fdRead(s, 16))
    fdClose(c)
    fdClose(s)
    fdClose(srv)"#,
    );
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "ping\n");
}

#[test]
fn bitwise_operators_follow_rust_precedence() {
    let f = program(
        r#"    say(12 & 10, " ", 12 | 3, " ", 12 ^ 10, " ", ~5, " ", 1 << 10, " ", (0 - 16) >> 2, " ", 1 + 2 << 3, " ", 6 & 3 == 2)"#,
    );
    assert_eq!(runs(&f), "8 15 6 -6 1024 -4 24 Halal\n");
}

#[test]
fn text_append_is_linear_and_keeps_aliases() {
    let f = program(
        r#"    habibi s = ""
    habibi t = ""
    for i in 0..300000 {
        s = s + "ab"
        if i == 5 { t = s }
    }
    say(len(s), " ", len(t), " ", t)
    habibi u = "x"
    u = u + u
    u = u + u + "!" + u
    say(u)"#,
    );
    assert_eq!(runs(&f), "600000 12 abababababab\nxxxx!xx\n");
}

#[test]
fn tasks_sharing_lists_stay_correct() {
    let f = source(concat!(
        "Niyyah: \"t\"\nHabibiType Box { items: [int] }\n",
        "Sabr HabibiFn fill(b: Box, n: int) -> int {\n    for i in 0..n { push(b.items, i) }\n    return n\n}\n",
        "Sabr HabibiFn fill2(l: [int], n: int) -> int {\n    for i in 0..n { push(l, i) }\n    l[0] = 7\n    return n\n}\n",
        "Bismillah\n",
        r#"    wallah b = Box(items: [])
    wallah l: [int] = [0]
    wallah t1 = fill(b, 50000)
    wallah t2 = fill(b, 50000)
    wallah u1 = fill2(l, 50000)
    wallah u2 = fill2(l, 50000)
    say(Tawakkul t1 + Tawakkul t2, " ", len(b.items))
    say(Tawakkul u1 + Tawakkul u2, " ", len(l), " ", l[0])
"#,
        "Alhamdulillah\n"
    ));
    assert_eq!(runs(&f), "100000 100000\n100000 100001 7\n");
}

#[test]
fn many_tasks_stress_leaves_nothing_behind() {
    let f = source(concat!(
        "Niyyah: \"t\"\nHabibiType Node { v: int\n next: ?Node }\n",
        "Sabr HabibiFn work(seed: int) -> int {\n",
        "    habibi l: [int] = []\n    habibi s = \"\"\n    habibi head: ?Node = NothingHabibi\n",
        "    for i in 0..2000 {\n        push(l, (i * seed) % 97)\n        s = s + \"a\"\n        head = Node(v: i, next: head)\n    }\n",
        "    habibi total = 0\n    for x in l { total += x }\n    habibi n = 0\n    habibi cur: ?Node = head\n",
        "    while cur != NothingHabibi {\n        n += 1\n        wallah node: Node = cur wallah\n        cur = node.next\n    }\n",
        "    return total + len(s) + n\n}\n",
        "Sabr HabibiFn share(l: [int]) -> int {\n    for i in 0..3000 { push(l, i) }\n    return 1\n}\n",
        "Bismillah\n",
        r#"    wallah shared: [int] = []
    habibi sum = 0
    for round in 0..20 {
        wallah a = work(round + 1)
        wallah b = work(round + 2)
        wallah c = work(round + 3)
        wallah d = work(round + 4)
        wallah e = share(shared)
        wallah f = share(shared)
        sum += Tawakkul a + Tawakkul b + Tawakkul c + Tawakkul d + Tawakkul e + Tawakkul f
    }
    say(sum, " ", len(shared))
"#,
        "Alhamdulillah\n"
    ));
    let mut expect = 0i64;
    for round in 0..20 {
        for k in 1..=4 {
            let seed = round + k;
            expect += (0..2000i64).map(|i| (i * seed) % 97).sum::<i64>() + 4000;
        }
        expect += 2;
    }
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!(code, 0, "{err}");
    assert!(out.contains(&format!("{} 120000", expect)), "{out}");
    assert!(err.contains("zakat: 0 live"), "leak: {err}");
}

#[test]
fn cycles_are_collected_and_warned_about() {
    let f = source(concat!(
        "Niyyah: \"t\"\nHabibiType Friend { name: string\n contacts: [Friend] }\n",
        "HabibiFn pair(n: int) -> int {\n",
        "    habibi a = Friend(name: \"a\", contacts: [])\n    habibi b = Friend(name: \"b\", contacts: [])\n",
        "    push(a.contacts, b)\n    push(b.contacts, a)\n    GiveBack n\n}\n",
        "Bismillah\n    habibi t = 0\n    YallaFor i in 0..5000 { t += pair(i) }\n    Say(t)\nAlhamdulillah\n"
    ));
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!((out.as_str(), code), ("12497500\n", 0), "{err}");
    assert!(err.contains("Zakat warning"), "no warning on stderr: {err}");
}

#[test]
fn small_functions_inline_correctly() {
    let f = source(concat!(
        "Niyyah: \"t\"\n",
        "HabibiFn clamp(x: int, lo: int, hi: int) -> int {\n    if x < lo { GiveBack lo }\n    if x > hi { GiveBack hi }\n    GiveBack x\n}\n",
        "HabibiFn tag(n: int) -> string {\n    habibi s = \"n\"\n    s = s + str(n)\n    GiveBack s\n}\n",
        "HabibiFn bump(l: [int], v: int) -> int {\n    habibi t = 0\n    t = t + v\n    push(l, t)\n    GiveBack len(l)\n}\n",
        "Bismillah\n",
        "    habibi total = 0\n    habibi l: [int] = []\n    habibi names = \"\"\n",
        "    YallaFor i in 0..1000 {\n        total = total + clamp(i, 10, 500) + bump(l, i)\n        if i % 400 == 0 { names = names + tag(i) }\n    }\n",
        "    Say(total, \" \", len(l), \" \", names)\nAlhamdulillah\n"
    ));
    assert_eq!(runs(&f), "875305 1000 n0n400n800\n");
}

#[test]
fn packed_bool_lists() {
    let f = program(
        r#"    habibi b: [bool] = [true, false, true]
    push(b, false)
    b[1] = true
    insert(b, 0, false)
    say(len(b), " ", removeAt(b, 2), " ", pop(b), " ", indexOf(b, true), " ", contains(b, false))
    reverse(b)
    sort(b)
    say(b[0], " ", b[1], " ", b[2])
    habibi m: {string: bool} = {"a": true, "b": false}
    m["c"] = true
    wallah vs = values(m)
    say(vs[0], " ", vs[1], " ", vs[2], " ", m["b"])
    habibi c: [bool] = []
    extend(c, b)
    say(len(c))
    Inshallah { say(b[10]) } Astaghfirullah (e) { say("caught: ", e) }"#,
    );
    assert_eq!(
        runs(&f),
        "5 Halal Haram 1 Halal\nHaram Halal Halal\nHalal Haram Halal Haram\n3\ncaught: Index 10 is out of bounds habibi (length 3)\n"
    );
}

#[test]
fn list_methods_on_ints_text_and_floats() {
    let f = program(
        r#"    wallah xs = [5, 3, 9, 1]
    sort(xs)
    say(xs[0], xs[1], xs[2], xs[3], " ", pop(xs), " ", len(xs))
    insert(xs, 1, 42)
    say(xs[0], " ", xs[1], " ", removeAt(xs, 0), " ", contains(xs, 42), " ", indexOf(xs, 9), " ", contains(xs, 7))
    reverse(xs)
    extend(xs, [7, 8])
    say(xs[0], " ", xs[1], " ", xs[2], " ", xs[3], " ", len(xs))
    clear(xs)
    say(len(xs))
    wallah names = ["zaid", "amr", "bilal"]
    sort(names)
    say(join(names, ","), " ", pop(names), " ", contains(names, "amr"), " ", indexOf(names, "amr"))
    insert(names, 0, "omar")
    say(join(names, ","))
    wallah fs = [2.5, 1.5]
    sort(fs)
    insert(fs, 1, 2.0)
    say(fs[0], " ", fs[1], " ", pop(fs), " ", contains(fs, 1.5))"#,
    );
    assert_eq!(
        runs(&f),
        "1359 9 3\n1 42 1 Halal -1 Haram\n5 3 42 7 5\n0\namr,bilal,zaid zaid Halal 0\nomar,amr,bilal\n1.5 2.0 2.5 Halal\n"
    );
}

#[test]
fn popping_an_empty_list_is_an_error() {
    let f = program("    wallah xs = [1]\n    pop(xs)\n    pop(xs)");
    let (_, err, code) = text(&habibi(&["run"], &f));
    assert_ne!(code, 0);
    assert!(err.contains("empty list"), "{err}");
}

#[test]
fn maps_with_text_and_int_keys_records_floats_and_no_leaks() {
    let f = source(
        r#"Niyyah: "maps"
HabibiType Camel {
    name: string
    speed: float
}
Bismillah
    wallah ages = {"zaid": 30, "amr": 25}
    ages["bilal"] = 41
    ages["zaid"] += 1
    say(ages["zaid"], " ", ages["bilal"], " ", len(ages), " ", ages.len, " ", has(ages, "amr"), " ", has(ages, "omar"))
    del(ages, "amr")
    say(len(ages), " ", has(ages, "amr"), " ", join(keys(ages), ","))
    wallah squares: {int: int} = {}
    for i in 0..2000 {
        squares[i] = i * i
    }
    habibi total = 0
    for i in 0..2000 {
        total += squares[i]
    }
    say(len(squares), " ", total, " ", squares[1999])
    for i in 0..1000 {
        del(squares, i * 2)
    }
    say(len(squares), " ", has(squares, 4), " ", has(squares, 5), " ", squares[1999])
    wallah herd: {string: Camel} = {"a": Camel(name: "Abu", speed: 1.5)}
    herd["b"] = Camel(name: "Bo", speed: 2.5)
    herd["a"] = Camel(name: "Abu2", speed: 9.0)
    say(herd["b"].name, " ", herd["a"].speed, " ", len(values(herd)))
    wallah fm = {"pi": 3.14}
    fm["e"] = 2.71
    say(fm["pi"] + fm["e"])
    wallah words: {string: int} = {}
    for i in 0..3000 {
        words["w" + str(i)] = i
    }
    for i in 0..3000 {
        del(words, "w" + str(i))
    }
    say(len(words))
Alhamdulillah
"#,
    );
    assert_eq!(
        runs(&f),
        "31 41 3 3 Halal Haram\n2 Haram zaid,bilal\n2000 2664667000 3996001\n1000 Haram Halal 3996001\nBo 9.0 2\n5.85\n0\n"
    );
}

#[test]
fn missing_map_key_is_an_error() {
    let f = program("    wallah m = {\"a\": 1}\n    say(m[\"b\"])");
    let (_, err, code) = text(&habibi(&["run"], &f));
    assert_ne!(code, 0);
    assert!(err.contains("Key 'b' is not in the map"), "{err}");
}

#[test]
fn std_tour_example_runs() {
    let out = runs(&example("std_tour.hb"));
    assert_eq!(out, "ababab 2 olléh Salam\n6 12 Halal 3628800\n{\"name\":\"Zaid\",\"city\":\"Makkah\"}\nround trip ok, 2 keys\n");
}

#[test]
fn namespaces_keep_same_named_functions_apart() {
    let d = scratch();
    std::fs::write(
        d.join("a.hb"),
        "niyyah: \"a\"\nfn helper() -> string {\n    return \"from a\"\n}\n",
    )
    .unwrap();
    std::fs::write(
        d.join("b.hb"),
        "niyyah: \"b\"\nfn helper() -> string {\n    return \"from b\"\n}\n",
    )
    .unwrap();
    let main = d.join("main.hb");
    std::fs::write(&main, "niyyah: \"m\"\nimport \"a.hb\" as a\nimport \"b.hb\" as b\nfn helper() -> string {\n    return \"from main\"\n}\nbismillah\n    say(a.helper(), \", \", b.helper(), \", \", helper())\nalhamdulillah\n").unwrap();
    assert_eq!(runs(&main), "from a, from b, from main\n");
}

#[test]
fn indirect_imports_do_not_leak_into_scope() {
    let d = scratch();
    std::fs::write(
        d.join("inner.hb"),
        "niyyah: \"i\"\nfn secret() -> int {\n    return 7\n}\n",
    )
    .unwrap();
    std::fs::write(d.join("outer.hb"), "niyyah: \"o\"\nimport \"inner.hb\" as inner\nfn open() -> int {\n    return inner.secret() + 1\n}\n").unwrap();
    let main = d.join("main.hb");
    std::fs::write(&main, "niyyah: \"m\"\nimport \"outer.hb\"\nbismillah\n    say(open())\n    say(secret())\nalhamdulillah\n").unwrap();
    let (_, err, code) = text(&habibi(&["check"], &main));
    assert_ne!(code, 0);
    assert!(err.contains("No function called 'secret'"), "{err}");
}

#[test]
fn inline_division_keeps_its_errors_and_edge_cases() {
    let f = source(
        &("Niyyah: \"t\"\nfn div(a: int, b: int) -> int {\n    return a / b\n}\nBismillah\n"
            .to_owned()
            + r#"    wallah a = 17
    wallah b = 5
    wallah m = 0 - 1
    say(a / b, " ", a % b, " ", (0 - 17) / b, " ", (0 - 17) % b, " ", a / 4, " ", a % 4, " ", a / m, " ", a % m)
    say(9223372036854775807 / m, " ", (0 - 9223372036854775807 - 1) / m, " ", (0 - 9223372036854775807 - 1) % m)
    say(7.0 / 2.0, " ", 1.0 / 4.0)
    say(div(a, 3 - 3))
Alhamdulillah
"#),
    );
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_ne!(code, 0);
    assert_eq!(
        out,
        "3 2 -3 -2 4 1 -17 0\n-9223372036854775807 -9223372036854775808 0\n3.5 0.25\n"
    );
    assert!(err.to_lowercase().contains("divi"), "{err}");
}

#[test]
fn calls_that_cannot_fail_do_not_hide_failures_in_calls_that_can() {
    let f = source(
        "Niyyah: \"t\"\nfn safe(x: int) -> int {\n    return x + 1\n}\nfn risky(x: int) -> int {\n    return 10 / x + safe(x)\n}\nBismillah\n    say(safe(3))\n    say(risky(2))\n    say(risky(0))\nAlhamdulillah\n",
    );
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!(out, "4\n8\n");
    assert_ne!(code, 0, "{err}");
}

#[test]
fn records_and_lists_survive_inline_access_with_tasks_and_without() {
    // No tasks: lists and fields are read and written inline.
    let f = program(
        r#"    wallah xs = [1, 2, 3]
    xs[1] = xs[0] + xs[2]
    habibi t = 0
    for x in xs {
        t = t + x
    }
    say(t, " ", xs[1])
    say(xs[3])"#,
    );
    let (out, err, code) = text(&habibi(&["run"], &f));
    assert_eq!(out, "8 4\n");
    assert_ne!(code, 0);
    assert!(err.contains("out of bounds"), "{err}");
}
