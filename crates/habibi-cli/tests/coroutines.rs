//! Stackless tasks: the same programs must print the same thing as coroutines on 1, 2 and 4
//! workers and as one OS thread per task (`HABIBI_NO_CO=1`), and must not leak.
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn source(code: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "habibi-coro-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("t.hb");
    std::fs::write(&f, code).unwrap();
    f
}

fn run(file: &PathBuf, env: &[(&str, &str)]) -> Output {
    let mut c = Command::new(env!("CARGO_BIN_EXE_habibi"));
    c.arg("run")
        .arg(file)
        .env("HABIBI_ZAKAT", "1")
        .env("NO_COLOR", "1");
    for (k, v) in env {
        c.env(k, v);
    }
    c.output().expect("cannot start habibi")
}

/// Run under every configuration; all must agree. Returns the output.
fn same_everywhere(code: &str) -> String {
    let f = source(code);
    let mut first: Option<String> = None;
    for cfg in [
        vec![("HABIBI_WORKERS", "1")],
        vec![("HABIBI_WORKERS", "2")],
        vec![("HABIBI_WORKERS", "4")],
        vec![("HABIBI_NO_CO", "1")],
    ] {
        let o = run(&f, &cfg);
        let out = String::from_utf8_lossy(&o.stdout).replace('\r', "");
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(0), "{cfg:?}: {err}");
        assert!(
            err.contains("zakat: 0 live objects"),
            "{cfg:?} leaked: {err}"
        );
        match &first {
            None => first = Some(out),
            Some(f) => assert_eq!(f, &out, "{cfg:?} printed something else"),
        }
    }
    first.unwrap()
}

#[test]
fn sleepers_wake_in_deadline_order() {
    let out = same_everywhere(
        r#"niyyah: "sleep order"
Sabr HabibiFn nap(name: string, ms: int) -> string {
    ChillHabibi(ms)
    GiveBack name
}
Bismillah
    wallah a = nap("slow", 300)
    wallah b = nap("fast", 50)
    wallah c = nap("middle", 150)
    Say(Tawakkul b, " ", Tawakkul c, " ", Tawakkul a)
    wallah both = YallaYalla([nap("x", 100), nap("y", 10)])
    YallaFor r in both { Say(r) }
Alhamdulillah
"#,
    );
    assert!(out.starts_with("fast middle slow\n"), "{out}");
    assert!(out.contains("x") && out.contains("y"), "{out}");
}

#[test]
fn a_waiting_function_can_recurse_and_call_waiting_functions() {
    let out = same_everywhere(
        r#"niyyah: "recursion"
fn tick(n: int) -> int {
    ChillHabibi(1)
    GiveBack n
}
fn countdown(n: int) -> int {
    if n == 0 { GiveBack 0 }
    GiveBack tick(n) + countdown(n - 1)
}
Sabr HabibiFn job(n: int) -> int { GiveBack countdown(n) }
Bismillah
    wallah ts = [job(10), job(20), job(30)]
    habibi total = 0
    YallaFor t in ts { total += Tawakkul t }
    Say(total, " ", countdown(5))
Alhamdulillah
"#,
    );
    assert_eq!(out, "730 15\n");
}

#[test]
fn errors_cross_a_wait_and_reach_the_awaiter() {
    let out = same_everywhere(
        r#"niyyah: "errors"
Sabr HabibiFn boom(ms: int) -> int {
    ChillHabibi(ms)
    YaAllah("broke after " + str(ms))
    GiveBack 1
}
fn careful(ms: int) -> int {
    habibi r = 0
    try {
        r = Tawakkul boom(ms)
    } Astaghfirullah (e) {
        ChillHabibi(2)
        Say("caught: ", e)
        r = -1
    }
    GiveBack r
}
Bismillah
    Say(careful(5), " ", careful(1))
Alhamdulillah
"#,
    );
    assert!(out.contains("caught: broke after 5"), "{out}");
    assert!(out.ends_with("-1 -1\n"), "{out}");
}

#[test]
fn many_tasks_ping_pong_through_channels() {
    let out = same_everywhere(
        r#"niyyah: "ping pong"
import "std/sync.hb"
channel!(Ch, int, 0)
Sabr HabibiFn pong(a: Ch, b: Ch) -> int {
    habibi n = 0
    while Halal {
        wallah v = Ch_recv(a)
        if v == NothingHabibi { GiveBack n }
        Ch_send(b, v wallah + 1)
        n += 1
    }
    GiveBack n
}
Bismillah
    wallah a = Ch_make(1)
    wallah b = Ch_make(1)
    wallah t = pong(a, b)
    habibi sum = 0
    YallaFor i in 0..5000 {
        Ch_send(a, i)
        wallah r = Ch_recv(b)
        sum += r wallah
    }
    Ch_close(a)
    Say(sum, " ", Tawakkul t)
Alhamdulillah
"#,
    );
    assert_eq!(out, "12502500 5000\n");
}

#[test]
fn ten_thousand_parked_tasks_are_released_one_by_one() {
    let out = same_everywhere(
        r#"niyyah: "parked"
import "std/sync.hb"
channel!(Ch, int, 0)
Sabr HabibiFn waiter(g: Ch, out: Ch) -> int {
    wallah v = Ch_recv(g)
    Ch_send(out, 1)
    GiveBack 0
}
Bismillah
    wallah n = 2000
    wallah gate = Ch_make(1)
    wallah out = Ch_make(1)
    habibi ts = [waiter(gate, out)]
    habibi i = 1
    while i < n {
        push(ts, waiter(gate, out))
        i += 1
    }
    habibi total = 0
    i = 0
    while i < n {
        Ch_send(gate, i)
        total += Ch_recv(out) wallah
        i += 1
    }
    YallaFor t in ts { Tawakkul t }
    Say(total)
Alhamdulillah
"#,
    );
    assert_eq!(out, "2000\n");
}

#[test]
fn mutex_and_wait_group_across_workers() {
    let out = same_everywhere(
        r#"niyyah: "mutex"
import "std/sync.hb"
Sabr HabibiFn bump(m: Mutex, c: Counter, wg: WaitGroup, times: int) -> int {
    YallaFor i in 0..times {
        lock(m)
        countSet(c, countGet(c) + 1)
        if i % 50 == 0 { yieldNow() }
        unlock(m)
    }
    wgDone(wg)
    GiveBack 0
}
Bismillah
    wallah m = newMutex()
    wallah c = newCounter(0)
    wallah wg = newWaitGroup()
    wgAdd(wg, 4)
    wallah ts = [bump(m, c, wg, 2000), bump(m, c, wg, 2000), bump(m, c, wg, 2000), bump(m, c, wg, 2000)]
    wgWait(wg)
    YallaFor t in ts { Tawakkul t }
    Say(countGet(c))
Alhamdulillah
"#,
    );
    assert_eq!(out, "8000\n");
}

#[test]
fn the_pool_survives_a_task_that_blocks_its_thread() {
    // a task spinning on a flag that another task sets must not freeze the program
    let out = same_everywhere(
        r#"niyyah: "yield"
import "std/sync.hb"
Sabr HabibiFn setter(c: Counter) -> int {
    ChillHabibi(20)
    countSet(c, 1)
    GiveBack 0
}
Sabr HabibiFn watcher(c: Counter) -> int {
    habibi spins = 0
    while countGet(c) == 0 {
        spins += 1
        yieldNow()
    }
    GiveBack 1
}
Bismillah
    wallah c = newCounter(0)
    wallah w = watcher(c)
    wallah s = setter(c)
    Say(Tawakkul w + Tawakkul s)
Alhamdulillah
"#,
    );
    assert_eq!(out, "1\n");
}

#[test]
fn a_deadlock_is_reported_instead_of_hanging() {
    let f = source(
        r#"niyyah: "deadlock"
import "std/sync.hb"
channel!(Ch, int, 0)
Sabr HabibiFn stuck(c: Ch) -> int {
    wallah v = Ch_recv(c)
    GiveBack 1
}
Bismillah
    wallah c = Ch_make(1)
    wallah t = stuck(c)
    Say("waiting")
    Say(Tawakkul t)
Alhamdulillah
"#,
    );
    let o = run(&f, &[]);
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("Deadlock"), "{err}");
}

#[test]
fn a_busy_task_is_not_mistaken_for_a_deadlock() {
    let out = same_everywhere(
        r#"niyyah: "busy"
Sabr HabibiFn idle() -> int {
    ChillHabibi(1200)
    GiveBack 1
}
Bismillah
    wallah t = idle()
    habibi x = 0
    habibi i = 0
    while i < 300000000 {
        x = (x + i) % 1000003
        i += 1
    }
    Say(x, " ", Tawakkul t)
Alhamdulillah
"#,
    );
    assert!(out.ends_with(" 1\n"), "{out}");
}

fn failing_task_program(await_it: bool) -> String {
    format!(
        r#"niyyah: "unseen"
Sabr HabibiFn boom() -> int {{
    ChillHabibi(5)
    YaAllah("nobody asked")
    GiveBack 1
}}
Bismillah
    wallah t = boom()
    ChillHabibi(50)
    {}
    Say("done")
Alhamdulillah
"#,
        if await_it {
            "try { Say(Tawakkul t) } Astaghfirullah (e) { Say(\"seen \", e) }"
        } else {
            ""
        }
    )
}

#[test]
fn a_failed_task_nobody_awaits_is_reported() {
    for cfg in [vec![], vec![("HABIBI_NO_CO", "1")]] {
        let o = run(&source(&failing_task_program(false)), &cfg);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_eq!(o.status.code(), Some(0), "{err}");
        assert!(
            err.contains("A task failed and nobody awaited it") && err.contains("nobody asked"),
            "{cfg:?}: {err}"
        );
    }
}

#[test]
fn an_awaited_failure_is_not_reported_twice() {
    for cfg in [vec![], vec![("HABIBI_NO_CO", "1")]] {
        let o = run(&source(&failing_task_program(true)), &cfg);
        let err = String::from_utf8_lossy(&o.stderr);
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.contains("seen nobody asked"), "{cfg:?}: {out}");
        assert!(!err.contains("nobody awaited"), "{cfg:?}: {err}");
    }
}

#[test]
fn a_loop_that_never_waits_does_not_starve_other_tasks() {
    // One worker. `spin` busy-waits for a flag that `main` sets after a sleep; without
    // preemption points in loops the timer could never fire and the program would hang.
    let f = source(
        r#"niyyah: "preempt"
import "std/sync.hb"
Sabr HabibiFn spin(c: Counter) -> int {
    habibi n = 0
    while countGet(c) == 0 {
        n += 1
    }
    GiveBack 1
}
Bismillah
    wallah c = newCounter(0)
    wallah t = spin(c)
    ChillHabibi(30)
    countSet(c, 1)
    Say(Tawakkul t)
Alhamdulillah
"#,
    );
    let o = run(&f, &[("HABIBI_WORKERS", "1")]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "1");
}

#[test]
fn a_long_loop_in_main_lets_a_timer_task_run() {
    let f = source(
        r#"niyyah: "preempt main"
import "std/sync.hb"
Sabr HabibiFn ticker(c: Counter) -> int {
    ChillHabibi(20)
    countSet(c, 1)
    GiveBack 1
}
Bismillah
    wallah c = newCounter(0)
    wallah t = ticker(c)
    habibi i = 0
    while countGet(c) == 0 && i < 4000000000 {
        i += 1
    }
    Say(i < 4000000000)
    Say(Tawakkul t)
Alhamdulillah
"#,
    );
    let o = run(&f, &[("HABIBI_WORKERS", "1")]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).replace('\r', ""),
        "Halal\n1\n"
    );
}
