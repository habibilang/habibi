//! Run the examples through front end -> HIR -> LIR -> interpreter and compare with
//! the golden lines of the old pipeline's end-to-end tests (crates/habibi-cli/tests/e2e.rs).
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

fn run(file: &Path, args: &[&str]) -> (String, String, i32) {
    let o: Output = Command::new(env!("CARGO_BIN_EXE_lirrun"))
        .args(args)
        .arg(file)
        .env("HABIBI_ZAKAT", "1")
        .env("HABIBI_SEED", "demo")
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        String::from_utf8_lossy(&o.stdout).into(),
        String::from_utf8_lossy(&o.stderr).into(),
        o.status.code().unwrap_or(-1),
    )
}

fn source(code: &str) -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "habibi-lower-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("t.habibi");
    std::fs::write(&f, code).unwrap();
    f
}

/// Succeeds, leak free, returns stdout.
fn runs(file: &Path) -> String {
    let (out, err, code) = run(file, &[]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("zakat: 0 live objects"), "leak: {err}");
    out
}

#[test]
fn hello_and_checkout() {
    assert_eq!(
        runs(&example("hello.habibi")),
        "Salam, World! Yalla, let's code.\n"
    );
    let (out, err, code) = run(&example("checkout.habibi"), &[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "Salam Tariq!\nBest price habibi, 49.\nExpensive taste habibi!\nWasta result: 0\nKhalas, shutting down cleanly.\n"
    );
    assert_eq!(err.matches("WASTA ACTIVATED").count(), 2, "{err}");
}

#[test]
fn kaffarah_costs_exit_86() {
    let (out, err, code) = run(&example("kaffarah_fail.habibi"), &[]);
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
fn relax_skips_broken_lines() {
    let f = example("relax.habibi");
    let (out, err, code) = run(&f, &["--habibi-relax"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "start\nend, x = 0\n");
    assert_eq!(
        err.matches("No problem habibi, skipping that broken line!")
            .count(),
        3
    );
    let (_, err, code) = run(&f, &[]);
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
fn cycles_are_collected() {
    assert_eq!(
        runs(&example("cycle.habibi")),
        "Made 10000 friendships that will never end\n"
    );
}

#[test]
fn nineteen_demos_match_their_goldens() {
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
    let mut failures = Vec::new();
    for (name, want_code, line) in demos {
        let (out, err, code) = run(&example(&format!("demos/{name}.habibi")), &[]);
        if code != want_code {
            failures.push(format!("{name}: exit {code}, wanted {want_code}\n{err}"));
        } else if !out.contains(line) {
            failures.push(format!("{name}: missing {line:?} in\n{out}"));
        } else if want_code == 0 && !err.contains("zakat: 0 live objects") {
            failures.push(format!("{name} leaks: {err}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}

#[test]
fn servers_lower_without_running() {
    for f in ["server.habibi", "demos/20_welcome_server.habibi"] {
        let (out, err, code) = run(&example(f), &["--dump"]);
        assert_eq!(code, 0, "{f}: {err}");
        assert!(out.contains("hb_serve_port"), "{f}");
    }
}

#[test]
fn ajnabi_calls_c_through_the_interpreter() {
    let f = source(
        r#"Niyyah: "ffi"
AjnabiFn("m") sqrt(x: float) -> float
AjnabiFn("c") strlen(s: cstring) -> int
AjnabiFn("c") abs(n: int32) -> int32
Bismillah
    Inshallah {
        YallaSay(sqrt(2.25))
        YallaSay(strlen("habibi"))
        habibi n: int = abs(0 - 7)
        YallaSay(n)
    } NoProblemHabibi
Alhamdulillah"#,
    );
    let (out, err, code) = run(&f, &[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, "1.5\n6\n7\n");
    assert!(err.contains("zakat: 0 live objects"), "{err}");
    let (dump, _, _) = run(&f, &["--dump"]);
    assert!(
        dump.contains("Ajnabi")
            && dump.contains("needed_libs")
            && dump.contains("\"m\"")
            && dump.contains("\"c\""),
        "{dump}"
    );
}
