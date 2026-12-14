#!/usr/bin/env python3
"""Channel fuzzer: random single-threaded operation sequences against a Python model, then
random multi-threaded producer/consumer runs whose totals must match exactly.

    python3 tools/fuzz/chanfuzz.py [seq_programs] [first_seed] [thread_runs]
"""
import os, random, subprocess, sys, tempfile, collections

HABIBI = os.environ.get("HABIBI", os.path.join(os.path.dirname(__file__), "../../target/release/habibi"))


def run(src, d, name="f.hb"):
    path = os.path.join(d, name)
    open(path, "w").write(src)
    env = dict(os.environ, HABIBI_ZAKAT="1", NO_COLOR="1")
    try:
        r = subprocess.run([HABIBI, "run", path], capture_output=True, text=True, env=env, timeout=60)
    except subprocess.TimeoutExpired:
        return 124, "", "hang: no answer in 60 s", []
    live = [l for l in r.stderr.splitlines() if l.startswith("zakat:")]
    out = r.stdout
    return r.returncode, out, r.stderr, live


def sequence(seed):
    r = random.Random(seed)
    text = r.random() < 0.5
    room = r.randint(1, 6)
    zero, ty = ('""', "string") if text else ("0", "int")
    lit = lambda v: '"s%d"' % v if text else str(v)
    show = lambda v: "s%d" % v if text else str(v)
    q = collections.deque()
    closed = False
    lines, want = [], []
    for _ in range(r.randint(10, 80)):
        k = r.random()
        v = r.randint(0, 99)
        if k < 0.3:  # trySend
            if closed:
                lines.append(f'    Inshallah {{ C_trySend(c, {lit(v)}) }} Astaghfirullah (e) {{ Say("E") }}')
                want.append("E")
            else:
                ok = len(q) < room
                if ok:
                    q.append(v)
                lines.append(f"    Say(C_trySend(c, {lit(v)}))")
                want.append("Halal" if ok else "Haram")
        elif k < 0.55:  # tryRecv
            lines.append("    habibi r = C_tryRecv(c)")
            lines.append('    if r == NothingHabibi { Say("none") } else { Say(r wallah) }')
            want.append(show(q.popleft()) if q else "none")
        elif k < 0.65 and q and not closed:  # send that cannot block
            if len(q) < room:
                lines.append(f"    C_send(c, {lit(v)})")
                q.append(v)
        elif k < 0.75 and q:  # recv that cannot block
            lines.append("    Say(C_recv(c) wallah)")
            want.append(show(q.popleft()))
        elif k < 0.8:
            lines.append("    C_close(c)")
            closed = True
        elif k < 0.9:
            lines.append("    Say(C_len(c), \" \", C_isClosed(c), \" \", C_drained(c))")
            want.append(f"{len(q)} {'Halal' if closed else 'Haram'} {'Halal' if closed and not q else 'Haram'}")
        else:
            lines.append("    habibi r2 = C_tryRecv(c)")
            lines.append('    if r2 == NothingHabibi { Say("none") } else { Say(r2 wallah) }')
            want.append(show(q.popleft()) if q else "none")
    if closed and not q:
        lines.append("    Say(C_recv(c) == NothingHabibi)")
        want.append("Halal")
    # every `habibi r` redeclares; give each its own name
    n = 0
    out = []
    for l in lines:
        if "habibi r " in l or "habibi r2 " in l:
            n += 1
            nm = f"r{n}"
            out.append(l.replace("habibi r2 ", f"habibi {nm} ").replace("habibi r ", f"habibi {nm} "))
            cur = nm
        elif "r == NothingHabibi" in l or "r2 == NothingHabibi" in l:
            out.append(l.replace("r2", cur).replace("r ", cur + " ").replace("(r wallah)", f"({cur} wallah)"))
        else:
            out.append(l)
    prog = f'niyyah: "cf"\nimport "std/sync.hb"\nchannel!(C, {ty}, {zero})\nBismillah\n    wallah c = C_make({room})\n' + "\n".join(out) + "\nAlhamdulillah\n"
    return prog, "\n".join(want) + ("\n" if want else "")


def threads(seed):
    r = random.Random(seed)
    P, Qn, room = r.randint(1, 4), r.randint(1, 4), r.randint(1, 8)
    n = r.randint(200, 3000)
    prog = f'''niyyah: "ct"
import "std/sync.hb"
channel!(J, int, 0)
Sabr HabibiFn prod(c: J, base: int, n: int) -> int {{
    YallaFor i in 0..n {{ J_send(c, base + i) }}
    GiveBack n
}}
Sabr HabibiFn cons(c: J) -> int {{
    habibi t = 0
    while Halal {{
        wallah v = J_recv(c)
        if v == NothingHabibi {{ Khalas }}
        t += v wallah
    }}
    GiveBack t
}}
Bismillah
    wallah c = J_make({room})
'''
    for i in range(P):
        prog += f"    wallah p{i} = prod(c, {i * 1000000}, {n})\n"
    for i in range(Qn):
        prog += f"    wallah q{i} = cons(c)\n"
    for i in range(P):
        prog += f"    Tawakkul p{i}\n"
    prog += "    J_close(c)\n    habibi total = 0\n"
    for i in range(Qn):
        prog += f"    total += Tawakkul q{i}\n"
    prog += "    Say(total)\nAlhamdulillah\n"
    want = sum(i * 1000000 * n + n * (n - 1) // 2 for i in range(P))
    return prog, f"{want}\n"


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 60
    first = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    tr = int(sys.argv[3]) if len(sys.argv) > 3 else 20
    bad = 0
    with tempfile.TemporaryDirectory() as d:
        for seed in range(first, first + count):
            prog, want = sequence(seed)
            code, out, err, live = run(prog, d)
            if code != 0 or out != want or not live or not live[-1].startswith("zakat: 0 "):
                bad += 1
                keep = f"/tmp/chan_fail_{seed}.hb"
                open(keep, "w").write(prog)
                print(f"sequence seed {seed}: MISMATCH ({keep})\n  want {want!r}\n  got  {out!r}\n  {live[-1:] or err[-300:]}")
        for seed in range(first, first + tr):
            prog, want = threads(seed)
            code, out, err, live = run(prog, d, "t.hb")
            if code != 0 or out != want or not live or not live[-1].startswith("zakat: 0 "):
                bad += 1
                keep = f"/tmp/chan_thread_fail_{seed}.hb"
                open(keep, "w").write(prog)
                print(f"thread seed {seed}: MISMATCH ({keep})\n  want {want!r}\n  got  {out!r}\n  {live[-1:] or err[-300:]}")
    print(f"{count + tr - bad}/{count + tr} channel programs agreed with the model")
    sys.exit(1 if bad else 0)


main()
