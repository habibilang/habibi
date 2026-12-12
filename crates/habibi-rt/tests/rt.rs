use habibi_rt::*;

// The runtime has one global heap, so the tests take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

unsafe fn s(text: &str) -> *mut Obj {
    hb_str_lit(text.as_ptr(), text.len())
}

#[test]
fn strings_and_numbers() {
    let _turn = turn();
    unsafe {
        let a = s("Salam ");
        let b = hb_str_from_int(-42);
        let c = hb_str_concat(a, b);
        assert_eq!(hb_str_len(c), 9);
        let f = hb_str_from_float(2.5);
        assert_eq!(hb_str_to_int(hb_str_from_int(1234)), 1234);
        assert_eq!(hb_str_eq(f, s("2.5")), 1);
        assert_eq!(hb_str_eq(hb_str_from_float(3.0), s("3.0")), 1);
        assert_eq!(hb_str_eq(hb_str_from_float(1e16), s("1e+16")), 1);
        assert_eq!(hb_str_eq(hb_str_from_float(0.00001), s("1e-05")), 1);
        for x in [a, b, c, f] {
            hb_release(x);
        }
    }
}

#[test]
fn cycles_are_collected() {
    let _turn = turn();
    unsafe {
        let before = hb_live_objects();
        for _ in 0..50 {
            let x = hb_alloc_record(1, 1);
            let y = hb_alloc_record(1, 1);
            hb_set_ref(x, 0, y);
            hb_set_ref(y, 0, x);
            hb_release(x);
            hb_release(y);
        }
        assert!(
            hb_live_objects() >= before + 100,
            "cycles must leak until collected"
        );
        hb_collect_cycles();
        assert_eq!(hb_live_objects(), before);
    }
}

#[test]
fn long_chain_frees_without_recursion() {
    let _turn = turn();
    unsafe {
        let before = hb_live_objects();
        let mut head = hb_alloc_record(1, 1);
        for _ in 0..200_000 {
            let n = hb_alloc_record(1, 1);
            hb_set_ref(n, 0, head);
            hb_release(head);
            head = n;
        }
        hb_release(head);
        assert_eq!(hb_live_objects(), before);
    }
}

#[test]
fn errors_are_per_thread() {
    let _turn = turn();
    unsafe {
        assert_eq!(hb_error_check(), 0);
        let m = s("boom");
        hb_error_set(m);
        assert_eq!(hb_error_check(), 1);
        __threads_begin();
        let t = std::thread::spawn(|| hb_error_check());
        assert_eq!(t.join().unwrap(), 0);
        __threads_end();
        let got = hb_error_clear();
        assert_eq!(hb_str_eq(got, m), 1);
        hb_release(got);
        hb_release(m);
        assert_eq!(hb_error_check(), 0);
    }
}

#[test]
fn bounds_raise_an_error() {
    let _turn = turn();
    unsafe {
        let l = hb_alloc_list(0);
        hb_push(l, 7);
        assert_eq!(hb_get(l, 0, 0), 7);
        assert_eq!(hb_get(l, 5, 0), 0);
        assert_eq!(hb_error_check(), 1);
        let e = hb_error_clear();
        assert_eq!(
            hb_str_eq(e, s("Index 5 is out of bounds habibi (length 1)")),
            1
        );
        hb_release(e);
        hb_release(l);
    }
}

unsafe extern "C" fn double_it(task: *mut Obj) {
    let n = hb_get(task, 2, 0);
    if n == 13 {
        let m = s("unlucky");
        hb_error_set(m);
        hb_release(m);
    } else {
        hb_set(task, 0, n * 2);
    }
}

#[test]
fn tasks_run_on_threads_and_carry_errors() {
    let _turn = turn();
    unsafe {
        let ok = hb_alloc_record(3, 0);
        hb_set(ok, 2, 21);
        hb_spawn(ok, double_it);
        hb_await(ok);
        assert_eq!(hb_get(ok, 0, 0), 42);
        assert_eq!(hb_error_check(), 0);

        let bad = hb_alloc_record(3, 0b10);
        hb_set(bad, 2, 13);
        hb_spawn(bad, double_it);
        hb_await(bad);
        assert_eq!(hb_error_check(), 1);
        hb_release(hb_error_clear());
        hb_release(ok);
        hb_release(bad);
    }
}

#[test]
fn server_answers_two_guests() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Command, Stdio};
    let _turn = turn();
    // Run the server in a child process of this very test binary so its stdout can be read.
    if std::env::var("HB_SERVE_CHILD").is_ok() {
        unsafe { hb_serve_port(0, s("Ahlan from Rust"), 2) };
        return;
    }
    let exe = std::env::current_exe().unwrap();
    let mut child = Command::new(exe)
        .args([
            "server_answers_two_guests",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("HB_SERVE_CHILD", "1")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let port = loop {
        let mut l = String::new();
        assert!(out.read_line(&mut l).unwrap() > 0, "server never announced");
        if let Some(i) = l.find("Habibi, come to localhost:") {
            break l[i + 26..].trim().parse::<u16>().unwrap();
        }
    };
    for _ in 0..2 {
        let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut r = String::new();
        c.read_to_string(&mut r).unwrap();
        assert!(
            r.starts_with("HTTP/1.1 200 OK") && r.ends_with("Ahlan from Rust\n"),
            "{r}"
        );
    }
    assert!(child.wait().unwrap().success());
}

#[test]
fn builtin_helpers() {
    let _turn = turn();
    unsafe {
        let eq = |a: *mut Obj, text: &str| {
            let r = hb_str_eq(a, s(text));
            hb_release(a);
            r == 1
        };
        assert!(eq(hb_upper(s("Salam 12 habibi")), "SALAM 12 HABIBI"));
        assert!(eq(hb_lower(s("HaBiBi")), "habibi"));
        assert!(eq(hb_slice(s("falafel"), 2, 5), "laf"));
        assert!(eq(hb_slice(s("falafel"), -3, 100), "falafel"));
        assert!(eq(hb_echo(s("ab"), 3), "ababab"));
        assert_eq!(hb_has(s("shawarma"), s("war")), 1);
        assert_eq!(hb_has(s("shawarma"), s("xyz")), 0);

        let parts = hb_split(s("a,b,,c"), s(","));
        assert_eq!(hb_len(parts), 4);
        assert!(eq(hb_join_text(parts, s("+")), "a+b++c"));
        hb_release(parts);
        let none = hb_split(s("abc"), s(""));
        assert_eq!(hb_error_check(), 1);
        hb_release(hb_error_clear());
        hb_release(none);

        assert_eq!(hb_to_int(s("-42")), -42);
        assert_eq!(hb_error_check(), 0);
        assert_eq!(hb_to_int(s("4x2")), 0);
        let e = hb_error_clear();
        assert!(eq(e, "'4x2' is not a number habibi"));

        assert_eq!(hb_div_int(7, 2), 3);
        assert_eq!(hb_div_int(i64::MIN, -1), i64::MIN);
        assert_eq!(hb_mod_int(7, 0), 0);
        assert_eq!(hb_error_check(), 1);
        hb_release(hb_error_clear());
        assert_eq!(hb_dice(0), 0);
        hb_release(hb_error_clear());
        for _ in 0..200 {
            let d = hb_dice(6);
            assert!((1..=6).contains(&d));
            let f = hb_naseeb();
            assert!((0.0..1.0).contains(&f));
        }

        let l = hb_alloc_list(0);
        hb_push_float(l, 2.5);
        assert_eq!(hb_get_float(l, 0), 2.5);
        hb_release(l);
        assert!(eq(hb_str_or_nothing(std::ptr::null_mut()), "NothingHabibi"));
    }
}

#[test]
fn raise_replaces_and_restore_puts_back() {
    let _turn = turn();
    unsafe {
        hb_raise(s("one"));
        hb_raise(s("two"));
        let e = hb_error_clear();
        assert_eq!(hb_str_eq(e, s("two")), 1);
        hb_error_restore(e);
        assert_eq!(hb_error_check(), 1);
        hb_release(e);
        hb_release(hb_error_clear());
        hb_error_restore(std::ptr::null_mut());
        assert_eq!(hb_error_check(), 0);
    }
}

#[test]
fn heap_object_layout_matches_what_the_compiler_emits() {
    assert_eq!(habibi_rt::OBJ_LEN_OFFSET as u32, habibi_ir::lir::obj::LEN);
    assert_eq!(habibi_rt::OBJ_DATA_OFFSET as u32, habibi_ir::lir::obj::DATA);
    assert_eq!(habibi_rt::OBJ_CAP_OFFSET as u32, habibi_ir::lir::obj::CAP);
    assert_eq!(
        habibi_rt::OBJ_HEADER_SIZE as u32,
        habibi_ir::lir::obj::HEADER
    );
    assert_eq!(
        habibi_rt::OBJ_FLAGS_OFFSET as u32,
        habibi_ir::lir::obj::FLAGS
    );
    assert_eq!(habibi_rt::F_SHARED as i64, habibi_ir::lir::obj::SHARED);
}

#[test]
#[ignore]
fn bench_alloc_free() {
    use habibi_rt::*;
    unsafe {
        let t = std::time::Instant::now();
        for _ in 0..2_000_000 {
            let r = hb_alloc_record(2, 3);
            hb_release(r);
        }
        eprintln!("alloc+free x20M: {:?}", t.elapsed());
    }
}
