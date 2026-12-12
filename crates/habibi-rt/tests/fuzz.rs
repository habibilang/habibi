//! Randomised model checks of the runtime: lists, packed bool lists, maps, text append and the
//! cycle collector are driven by a seeded generator and compared with plain Rust collections.
use habibi_rt::*;
use std::collections::HashMap;

fn turn() -> std::sync::MutexGuard<'static, ()> {
    static L: std::sync::Mutex<()> = std::sync::Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

unsafe fn text(s: &str) -> *mut u8 {
    hb_str_lit(s.as_ptr(), s.len()) as *mut u8
}

unsafe fn read_text(p: habibi_rt::P) -> String {
    let n = hb_str_len(p) as usize;
    let c = hb_str_to_cstr(p);
    String::from_utf8_lossy(std::slice::from_raw_parts(c, n)).into_owned()
}

#[test]
fn int_lists_match_a_vec() {
    let _t = turn();
    unsafe {
        for seed in 1..40u64 {
            let before = hb_live_objects();
            let mut r = Rng(seed * 0x9E3779B97F4A7C15);
            let l = hb_alloc_list(0);
            let mut m: Vec<i64> = vec![];
            for _ in 0..600 {
                match r.below(10) {
                    0..=3 => {
                        let v = r.below(1000) as i64 - 500;
                        hb_push(l, v as usize);
                        m.push(v);
                    }
                    4 if !m.is_empty() => {
                        assert_eq!(hb_list_pop(l) as i64, m.pop().unwrap());
                    }
                    5 => {
                        let i = r.below(m.len() as u64 + 1) as usize;
                        let v = r.below(100) as i64;
                        hb_list_insert(l, i as i64, v as usize);
                        m.insert(i, v);
                    }
                    6 if !m.is_empty() => {
                        let i = r.below(m.len() as u64) as usize;
                        assert_eq!(hb_list_remove_at(l, i as i64) as i64, m.remove(i));
                    }
                    7 if !m.is_empty() => {
                        let i = r.below(m.len() as u64) as usize;
                        let v = r.below(100) as i64;
                        hb_set(l, i as i64, v as usize);
                        m[i] = v;
                    }
                    8 => {
                        if r.below(2) == 0 {
                            hb_list_reverse(l);
                            m.reverse();
                        } else {
                            hb_list_sort(l, 0);
                            m.sort();
                        }
                    }
                    _ if r.below(8) == 0 => {
                        let o = hb_alloc_list(0);
                        let extra: Vec<i64> =
                            (0..r.below(20)).map(|_| r.below(50) as i64).collect();
                        for v in &extra {
                            hb_push(o, *v as usize);
                        }
                        hb_list_extend(l, o);
                        m.extend(&extra);
                        hb_release(o);
                    }
                    _ => {
                        if !m.is_empty() {
                            let v = m[r.below(m.len() as u64) as usize];
                            assert_eq!(
                                hb_list_index_of(l, v as usize, 0),
                                m.iter().position(|x| *x == v).unwrap() as i64
                            );
                        }
                    }
                }
                assert_eq!(hb_len(l), m.len() as i64);
            }
            for (i, v) in m.iter().enumerate() {
                assert_eq!(hb_get(l, i as i64, 0) as i64, *v);
            }
            hb_release(l);
            assert_eq!(hb_live_objects(), before, "seed {seed}");
        }
    }
}

#[test]
fn packed_bool_lists_match_a_vec() {
    let _t = turn();
    unsafe {
        for seed in 1..40u64 {
            let before = hb_live_objects();
            let mut r = Rng(seed * 0xD1B54A32D192ED03);
            let l = hb_alloc_list(2);
            let mut m: Vec<u8> = vec![];
            for _ in 0..500 {
                match r.below(8) {
                    0..=2 => {
                        let v = r.below(2) as u8;
                        hb_push(l, v as usize);
                        m.push(v);
                    }
                    3 if !m.is_empty() => assert_eq!(hb_list_pop(l) as u8, m.pop().unwrap()),
                    4 => {
                        let i = r.below(m.len() as u64 + 1) as usize;
                        let v = r.below(2) as u8;
                        hb_list_insert(l, i as i64, v as usize);
                        m.insert(i, v);
                    }
                    5 if !m.is_empty() => {
                        let i = r.below(m.len() as u64) as usize;
                        assert_eq!(hb_list_remove_at(l, i as i64) as u8, m.remove(i));
                    }
                    6 if !m.is_empty() => {
                        let i = r.below(m.len() as u64) as usize;
                        let v = r.below(2) as u8;
                        hb_set(l, i as i64, v as usize);
                        m[i] = v;
                    }
                    _ => {
                        hb_list_sort(l, 0);
                        m.sort();
                    }
                }
                assert_eq!(hb_len(l), m.len() as i64);
            }
            for (i, v) in m.iter().enumerate() {
                assert_eq!(hb_get(l, i as i64, 0) as u8, *v);
            }
            hb_release(l);
            assert_eq!(hb_live_objects(), before);
        }
    }
}

#[test]
fn maps_match_a_hashmap() {
    let _t = turn();
    unsafe {
        for text_keys in [false, true] {
            for seed in 1..25u64 {
                let before = hb_live_objects();
                let mut r = Rng(seed * 0xA24BAED4963EE407 + text_keys as u64);
                let m = hb_map_new(text_keys as u32, 0);
                let mut model: HashMap<u64, i64> = HashMap::new();
                let key = |k: u64| -> (usize, i64, Option<*mut u8>) {
                    if text_keys {
                        let t = text(&format!("k{k}"));
                        (t as usize, 1, Some(t))
                    } else {
                        (k as usize, 0, None)
                    }
                };
                for _ in 0..700 {
                    let k = r.below(60);
                    let (kw, kind, t) = key(k);
                    match r.below(4) {
                        0 | 1 => {
                            let v = r.below(1000) as i64;
                            hb_map_set(m, kw, kind, v as usize);
                            model.insert(k, v);
                        }
                        2 => {
                            hb_map_del(m, kw, kind);
                            model.remove(&k);
                        }
                        _ => {
                            assert_eq!(hb_map_has(m, kw, kind) != 0, model.contains_key(&k));
                            if let Some(v) = model.get(&k) {
                                assert_eq!(hb_map_get(m, kw, kind, 0) as i64, *v);
                            }
                        }
                    }
                    if let Some(t) = t {
                        hb_release(t as habibi_rt::P);
                    }
                    assert_eq!(hb_map_len(m), model.len() as i64);
                }
                let (keys, vals) = (hb_map_keys(m), hb_map_values(m));
                assert_eq!(hb_len(keys), model.len() as i64);
                assert_eq!(hb_len(vals), model.len() as i64);
                let sum: i64 = (0..hb_len(vals)).map(|i| hb_get(vals, i, 0) as i64).sum();
                assert_eq!(sum, model.values().sum::<i64>());
                hb_release(keys);
                hb_release(vals);
                hb_release(m);
                assert_eq!(hb_live_objects(), before, "seed {seed} text={text_keys}");
            }
        }
    }
}

#[test]
fn text_append_keeps_every_alias() {
    let _t = turn();
    unsafe {
        for seed in 1..60u64 {
            let before = hb_live_objects();
            let mut r = Rng(seed * 0x2545F4914F6CDD1D);
            // A few variables that sometimes alias one another.
            let mut vars: Vec<(*mut u8, String)> =
                (0..4).map(|_| (text(""), String::new())).collect();
            for _ in 0..300 {
                let i = r.below(4) as usize;
                match r.below(4) {
                    0 | 1 => {
                        let piece = "ab".repeat(r.below(6) as usize);
                        let p = text(&piece);
                        let n = hb_str_append(vars[i].0 as habibi_rt::P, p as habibi_rt::P);
                        hb_release(p as habibi_rt::P);
                        hb_release(vars[i].0 as habibi_rt::P);
                        vars[i].0 = n as *mut u8;
                        vars[i].1.push_str(&piece);
                    }
                    2 => {
                        // alias: j now shares i's text
                        let j = r.below(4) as usize;
                        let keep = hb_retain(vars[i].0 as habibi_rt::P);
                        hb_release(vars[j].0 as habibi_rt::P);
                        vars[j] = (keep as *mut u8, vars[i].1.clone());
                    }
                    _ => {
                        // append a variable to itself
                        let n = hb_str_append(vars[i].0 as habibi_rt::P, vars[i].0 as habibi_rt::P);
                        hb_release(vars[i].0 as habibi_rt::P);
                        vars[i].0 = n as *mut u8;
                        let s = vars[i].1.clone();
                        vars[i].1.push_str(&s);
                        if vars[i].1.len() > 20000 {
                            hb_release(vars[i].0 as habibi_rt::P);
                            vars[i] = (text(""), String::new());
                        }
                    }
                }
                for (p, s) in &vars {
                    assert_eq!(read_text(*p as habibi_rt::P), *s);
                }
            }
            for (p, _) in vars {
                hb_release(p as habibi_rt::P);
            }
            assert_eq!(hb_live_objects(), before);
        }
    }
}

#[test]
fn random_graphs_are_collected_and_survivors_stay_intact() {
    let _t = turn();
    unsafe {
        for seed in 1..60u64 {
            let before = hb_live_objects();
            let mut r = Rng(seed * 0xC2B2AE3D27D4EB4F);
            // Records with two managed slots and one number.
            let n = 5 + r.below(60) as usize;
            let nodes: Vec<habibi_rt::P> = (0..n)
                .map(|i| {
                    let x = hb_alloc_record(3, 0b011);
                    hb_set(x, 2, i);
                    x
                })
                .collect();
            let mut edges: Vec<[Option<usize>; 2]> = vec![[None, None]; n];
            for _ in 0..n * 2 {
                let (a, b, s) = (
                    r.below(n as u64) as usize,
                    r.below(n as u64) as usize,
                    r.below(2) as usize,
                );
                hb_set_ref(nodes[a], s as i64, nodes[b]);
                edges[a][s] = Some(b);
            }
            // Keep a random subset alive by handle; drop the rest.
            let mut kept = vec![];
            for (i, x) in nodes.iter().enumerate() {
                if r.below(4) == 0 {
                    kept.push(i);
                } else {
                    hb_release(*x);
                }
            }
            if r.below(2) == 0 {
                hb_collect_cycles();
            }
            // What can still be reached from the kept nodes must be intact.
            let mut seen = vec![false; n];
            let mut stack = kept.clone();
            while let Some(i) = stack.pop() {
                if std::mem::replace(&mut seen[i], true) {
                    continue;
                }
                assert_eq!(hb_get(nodes[i], 2, 0), i, "seed {seed}");
                for s in 0..2 {
                    let got = hb_get(nodes[i], s as i64, 0) as habibi_rt::P;
                    match edges[i][s] {
                        Some(j) => {
                            assert_eq!(got, nodes[j], "seed {seed}");
                            stack.push(j);
                        }
                        None => assert!(got.is_null()),
                    }
                }
            }
            for i in kept {
                hb_release(nodes[i]);
            }
            hb_collect_cycles();
            assert_eq!(hb_live_objects(), before, "seed {seed}");
        }
    }
}
