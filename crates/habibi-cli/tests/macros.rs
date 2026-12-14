//! Macros, derive, and the thread-safe library built on them (`std/sync.hb`).
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn habibi(file: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_habibi"))
        .arg("run")
        .arg(file)
        .env("HABIBI_ZAKAT", "1")
        .env("NO_COLOR", "1")
        .output()
        .expect("cannot start habibi")
}

fn source(code: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "habibi-macro-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("t.hb");
    std::fs::write(&f, code).unwrap();
    f
}

fn text(o: &Output) -> (String, String, i32) {
    (
        String::from_utf8_lossy(&o.stdout).replace('\r', ""),
        String::from_utf8_lossy(&o.stderr).into(),
        o.status.code().unwrap_or(-1),
    )
}

/// Run, expect success and no leaked objects, return stdout.
fn runs(code: &str) -> String {
    let (out, err, status) = text(&habibi(&source(code)));
    assert_eq!(status, 0, "{err}");
    assert!(err.contains("zakat: 0 live objects"), "leak: {err}");
    out
}

/// Expect a compile error and return the diagnostics.
fn fails(code: &str) -> String {
    let (_, err, status) = text(&habibi(&source(code)));
    assert_ne!(status, 0, "should not compile");
    err
}

#[test]
fn templates_hygiene_variadics_and_the_prelude() {
    let out = runs(
        r#"niyyah: "m"
macro square(x) { (($x) * ($x)) }
macro list_all(parts...) {
    $for p, i in parts {
        Say($i, ": ", $p)
    }
    Say("count ", $len(parts))
}
macro make_adder(n) {
    fn $cat(add_, n)(x: int) -> int { GiveBack x + $n }
}
make_adder!(5)
make_adder!(10)
Bismillah
    habibi a = 3
    habibi b = 4
    swap!(a, b)
    habibi t = 100
    swap!(t, a)
    Say(a, " ", b, " ", t, " ", square!(a + 1))
    list_all!("x", "y", 7)
    list_all!()
    dbg!(a * 2)
    check!(b == 3)
    assert_eq!(add_5(1), 6)
    Say(add_10(1), " ", stringify!(a + b * (c - 1)))
Alhamdulillah
"#,
    );
    assert_eq!(
        out,
        "100 3 4 10201\n0: x\n1: y\n2: 7\ncount 3\ncount 0\na * 2 = 200\n11 a + b * (c - 1)\n"
    );
}

#[test]
fn macro_mistakes_are_reported_at_the_call() {
    let e = fails(
        "niyyah: \"m\"\nmacro two(a, b) { $a + $b }\nBismillah\n    Say(two!(1))\nAlhamdulillah\n",
    );
    assert!(
        e.contains("t.hb:4:") && e.contains("wants 2 arguments, got 1"),
        "{e}"
    );
    let e =
        fails("niyyah: \"m\"\nmacro bad(a) { $b }\nBismillah\n    Say(bad!(1))\nAlhamdulillah\n");
    assert!(e.contains("no parameter 'b'"), "{e}");
    let e = fails(
        "niyyah: \"m\"\nmacro loopy(a) { loopy!($a) }\nBismillah\n    loopy!(1)\nAlhamdulillah\n",
    );
    assert!(e.contains("keeps expanding"), "{e}");
    let e = fails("niyyah: \"m\"\n@derive(debug)\nfn f() { }\nBismillah\nAlhamdulillah\n");
    assert!(e.contains("right before a HabibiType"), "{e}");
    let e =
        fails("niyyah: \"m\"\n@derive(nope)\nHabibiType A { x: int }\nBismillah\nAlhamdulillah\n");
    assert!(e.contains("Cannot derive 'nope'"), "{e}");
    // a type error inside an expansion is still a type error, shown at the call
    let e = fails("niyyah: \"m\"\nmacro plus(a, b) { ($a + $b) }\nBismillah\n    habibi x: int = plus!(1, \"s\")\nAlhamdulillah\n");
    assert!(e.contains("t.hb:4:"), "{e}");
}

#[test]
fn derive_debug_eq_and_json() {
    let out = runs(
        r#"niyyah: "d"
@derive(debug, eq, json)
HabibiType Inner { n: int, label: string }
@derive(debug, eq, json)
HabibiType Outer {
    id: int
    name: string
    scores: [float]
    tags: [string]
    inner: Inner
    maybe: ?int
    ok: bool
    grid: [[int]]
}
Bismillah
    wallah a = Outer(id: 1, name: "q\"z\n", scores: [1.5, 2.0], tags: ["a", "b"], inner: Inner(n: 7, label: "x"), maybe: 5, ok: Halal, grid: [[1, 2], [3]])
    wallah b = Outer(id: 1, name: "q\"z\n", scores: [1.5, 2.0], tags: ["a", "b"], inner: Inner(n: 7, label: "x"), maybe: NothingHabibi, ok: Halal, grid: [[1, 2], [3]])
    wallah c = Outer(id: 1, name: "q\"z\n", scores: [1.5, 2.0], tags: ["a", "b"], inner: Inner(n: 8, label: "x"), maybe: 5, ok: Halal, grid: [[1, 2], [3]])
    Say(Outer_json(a))
    Say(Outer_json(b))
    Say(Outer_eq(a, a), " ", Outer_eq(a, b), " ", Outer_eq(a, c))
    Say(Inner_debug(a.inner))
Alhamdulillah
"#,
    );
    let want = "{\"id\":1,\"name\":\"q\\\"z\\n\",\"scores\":[1.5,2.0],\"tags\":[\"a\",\"b\"],\"inner\":{\"n\":7,\"label\":\"x\"},\"maybe\":5,\"ok\":true,\"grid\":[[1,2],[3]]}";
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], want);
    assert_eq!(lines[1], want.replace("\"maybe\":5", "\"maybe\":null"));
    assert_eq!(lines[2], "Halal Haram Haram");
    assert_eq!(lines[3], "Inner{n: 7, label: \"x\"}");
}

const PRODUCERS: &str = r#"niyyah: "c"
import "std/sync.hb"
channel!(Jobs, int, 0)
Sabr HabibiFn producer(c: Jobs, base: int, n: int) -> int {
    YallaFor i in 0..n { Jobs_send(c, base + i) }
    GiveBack n
}
Sabr HabibiFn consumer(c: Jobs, seen: [int]) -> int {
    habibi total = 0
    while Halal {
        wallah v = Jobs_recv(c)
        if v == NothingHabibi { Khalas }
        total += v wallah
        atomicAdd(seen, 0, 1)
    }
    GiveBack total
}
"#;

#[test]
fn channels_deliver_every_item_exactly_once() {
    let code = format!(
        "{PRODUCERS}Bismillah
    wallah c = Jobs_make(4)
    wallah seen: [int] = [0]
    wallah p0 = producer(c, 0, 20000)
    wallah p1 = producer(c, 100000, 20000)
    wallah p2 = producer(c, 200000, 20000)
    wallah q0 = consumer(c, seen)
    wallah q1 = consumer(c, seen)
    wallah q2 = consumer(c, seen)
    Tawakkul p0
    Tawakkul p1
    Tawakkul p2
    Jobs_close(c)
    Say(Tawakkul q0 + Tawakkul q1 + Tawakkul q2, \" \", seen[0], \" \", Jobs_len(c), \" \", Jobs_isClosed(c))
Alhamdulillah
"
    );
    let n: i64 = 20000;
    let want = 3 * (n * (n - 1) / 2) + 20000 * 100000 + 20000 * 200000;
    for _ in 0..3 {
        assert_eq!(runs(&code), format!("{want} 60000 0 Halal\n"));
    }
}

#[test]
fn channel_edges_close_full_empty_and_text_items() {
    let out = runs(
        r#"niyyah: "c"
import "std/sync.hb"
channel!(Names, string, "")
HabibiType Msg { id: int, body: string }
channel!(Msgs, Msg, Msg(id: 0, body: ""))
Bismillah
    wallah n = Names_make(2)
    Say(Names_tryRecv(n) == NothingHabibi)
    Say(Names_trySend(n, "a"), " ", Names_trySend(n, "b"), " ", Names_trySend(n, "c"))
    Say(Names_len(n), " ", Names_recv(n) wallah, " ", Names_recv(n) wallah)
    Names_send(n, "last")
    Names_close(n)
    Say(Names_drained(n), " ", Names_recv(n) wallah, " ", Names_drained(n), " ", Names_recv(n) == NothingHabibi)
    Inshallah { Names_send(n, "late") } Astaghfirullah (e) { Say("error: ", e) }
    wallah m = Msgs_make(3)
    Msgs_send(m, Msg(id: 9, body: "hello"))
    wallah got = Msgs_recv(m) wallah
    Say(got.id, " ", got.body)
Alhamdulillah
"#,
    );
    assert_eq!(
        out,
        "Halal\nHalal Halal Haram\n2 a b\nHaram last Halal Halal\nerror: send on a closed channel\n9 hello\n"
    );
}

#[test]
fn mutex_wait_group_counter_and_once() {
    let out = runs(
        r#"niyyah: "s"
import "std/sync.hb"
Sabr HabibiFn worker(m: Mutex, shared: [int], wg: WaitGroup, c: Counter, o: Once, n: int) -> int {
    habibi firsts = 0
    if onceFirst(o) { firsts = 1 }
    YallaFor i in 0..n {
        locked!(m, {
            // a read-modify-write that is only safe because of the lock
            shared[0] = shared[0] + 1
        })
        countAdd(c, 2)
    }
    wgDone(wg)
    GiveBack firsts
}
Bismillah
    wallah m = newMutex()
    wallah wg = newWaitGroup()
    wallah c = newCounter(5)
    wallah o = newOnce()
    wallah shared: [int] = [0]
    wgAdd(wg, 4)
    wallah w0 = worker(m, shared, wg, c, o, 5000)
    wallah w1 = worker(m, shared, wg, c, o, 5000)
    wallah w2 = worker(m, shared, wg, c, o, 5000)
    wallah w3 = worker(m, shared, wg, c, o, 5000)
    wgWait(wg)
    Say(shared[0], " ", countGet(c), " ", Tawakkul w0 + Tawakkul w1 + Tawakkul w2 + Tawakkul w3)
    Say(tryLock(m), " ", tryLock(m))
    unlock(m)
    Inshallah { unlock(m) } Astaghfirullah (e) { Say("caught: ", e) }
Alhamdulillah
"#,
    );
    assert_eq!(out, "20000 40005 1\nHalal Haram\ncaught: Trust was broken: unlock of a mutex that was not locked\n");
}

#[test]
fn select_waits_on_several_channels() {
    let out = runs(
        r#"niyyah: "sel"
import "std/sync.hb"
channel!(Nums, int, 0)
channel!(Words, string, "")
Sabr HabibiFn feed(a: Nums, b: Words) -> int {
    YallaFor i in 0..50 {
        Nums_send(a, i)
        if i % 10 == 0 { Words_send(b, "w" + str(i)) }
    }
    Nums_close(a)
    Words_close(b)
    GiveBack 0
}
Bismillah
    wallah a = Nums_make(2)
    wallah b = Words_make(2)
    wallah f = feed(a, b)
    habibi sum = 0
    habibi words = 0
    habibi open = 2
    while open > 0 {
        select! {
            recv Nums a as n { sum += n }
            recv Words b as w { words += len(w) }
            closed Nums a { open -= 1
                Nums_close(a) }
            timeout 5000 { Say("stuck")
                open = 0 }
        }
        if Nums_drained(a) && Words_drained(b) { open = 0 }
    }
    Tawakkul f
    Say(sum, " ", words)
    wallah quiet = Nums_make(1)
    select! {
        recv Nums quiet as x { Say("no") }
        default { Say("nothing yet") }
    }
    select! {
        send Nums quiet 7 { Say("sent") }
        default { Say("full") }
    }
    select! {
        send Nums quiet 8 { Say("sent") }
        default { Say("full") }
    }
    select! {
        recv Nums quiet as x { Say("got ", x) }
        timeout 50 { Say("late") }
    }
Alhamdulillah
"#,
    );
    // 0..50 sum is 1225; the words are w0 w10 w20 w30 w40: 2 + 4 * 3 = 14
    assert_eq!(out, "1225 14\nnothing yet\nsent\nfull\ngot 7\n");
}

#[test]
fn a_blocked_receiver_wakes_when_the_sender_arrives() {
    // the receiver starts first and has to wait; nothing is sent for a while
    let out = runs(
        r#"niyyah: "w"
import "std/sync.hb"
channel!(Nums, int, 0)
Sabr HabibiFn slow(c: Nums) -> int {
    ChillHabibi(60)
    Nums_send(c, 42)
    GiveBack 0
}
Sabr HabibiFn waiter(c: Nums) -> int { GiveBack Nums_recv(c) wallah }
Bismillah
    wallah c = Nums_make(1)
    wallah w = waiter(c)
    wallah s = slow(c)
    Say(Tawakkul w)
    Tawakkul s
Alhamdulillah
"#,
    );
    assert_eq!(out, "42\n");
}
