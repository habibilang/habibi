#!/usr/bin/env python3
"""Differential fuzzer: random Habibi++ programs vs. a Python model of the same program.

Each program mixes int variables, helper functions (inlinable and recursive), a list, a packed
bool list, a record, text append with aliasing, nested loops and branches. Everything stays
non-negative and small so Python and Habibi++ agree exactly. Run with HABIBI_ZAKAT=1 so a leak
shows up as a non-zero live-object count.

    python3 tools/fuzz/progfuzz.py [count] [first_seed]
"""
import os, random, subprocess, sys, tempfile

HABIBI = os.environ.get("HABIBI", os.path.join(os.path.dirname(__file__), "../../target/release/habibi"))
NV = 4


class Gen:
    def __init__(self, seed):
        self.r = random.Random(seed)
        self.nf = self.r.randint(1, 3)
        self.depth = 0

    # ---- expressions: (habibi_text, python_text)
    def expr(self, d=0, loopvars=()):
        r = self.r
        k = r.random()
        if d > 2 or k < 0.25:
            c = r.random()
            if c < 0.4:
                n = r.randint(0, 20)
                return str(n), str(n)
            if c < 0.8 or not loopvars:
                i = r.randrange(NV)
                return f"v{i}", f"v{i}"
            lv = r.choice(loopvars)
            return lv, lv
        if k < 0.55:
            (a, pa), (b, pb) = self.expr(d + 1, loopvars), self.expr(d + 1, loopvars)
            op = r.choice("+*")
            return f"((({a}) {op} ({b})) % 1000)", f"((({pa}) {op} ({pb})) % 1000)"
        if k < 0.7:
            (a, pa), (b, pb) = self.expr(d + 1, loopvars), self.expr(d + 1, loopvars)
            return f"(({a}) + ({b}))", f"(({pa}) + ({pb}))"
        if k < 0.8:
            (a, pa) = self.expr(d + 1, loopvars)
            m = r.randint(2, 9)
            return f"(({a}) % {m})", f"(({pa}) % {m})"
        if k < 0.9:
            f = r.randrange(self.nf)
            (a, pa), (b, pb) = self.expr(d + 1, loopvars), self.expr(d + 1, loopvars)
            return f"f{f}({a}, {b})", f"f{f}({pa}, {pb})"
        if k < 0.95:
            return "lst[0]", "lst[0]"
        return "p.a", "p.a"

    def cond(self, loopvars):
        (a, pa), (b, pb) = self.expr(1, loopvars), self.expr(1, loopvars)
        op = self.r.choice(["<", ">", "<=", ">=", "==", "!="])
        return f"({a}) {op} ({b})", f"({pa}) {op} ({pb})"

    # ---- statements: (habibi_lines, python_lines)
    def stmt(self, ind, loopvars=()):
        r = self.r
        pad = "    " * ind
        k = r.random()
        if k < 0.25:
            i = r.randrange(NV)
            a, pa = self.expr(0, loopvars)
            return [f"{pad}v{i} = ({a}) % 1000"], [f"v{i} = (({pa}) % 1000)"]
        if k < 0.35:
            a, pa = self.expr(0, loopvars)
            return [f"{pad}push(lst, ({a}) % 1000)"], [f"lst.append(({pa}) % 1000)"]
        if k < 0.45:
            a, pa = self.expr(0, loopvars)
            b, pb = self.expr(0, loopvars)
            return [f"{pad}lst[({a}) % len(lst)] = ({b}) % 1000"], [f"lst[({pa}) % len(lst)] = (({pb}) % 1000)"]
        if k < 0.52:
            a, pa = self.expr(0, loopvars)
            return [f"{pad}push(flags, ({a}) % 2 == 0)"], [f"flags.append(({pa}) % 2 == 0)"]
        if k < 0.58:
            a, pa = self.expr(0, loopvars)
            return [f"{pad}flags[({a}) % len(flags)] = !flags[({a}) % len(flags)]"], [f"flags[({pa}) % len(flags)] = not flags[({pa}) % len(flags)]"]
        if k < 0.66:
            a, pa = self.expr(0, loopvars)
            return [f"{pad}t = t + \"x\" + str(({a}) % 10)"], [f"t = t + 'x' + str(({pa}) % 10)"]
        if k < 0.70:
            return [f"{pad}u = t", f"{pad}t = t + \"!\""], ["u = t", "t = t + '!'"]
        if k < 0.78:
            a, pa = self.expr(0, loopvars)
            return [f"{pad}p.a = ({a}) % 1000", f"{pad}p.b = p.a + 1"], [f"pa_ = (({pa}) % 1000)", "pa_ = pa_", "p_a = pa_", "p_b = p_a + 1"]
        if k < 0.86 and self.depth < 2:
            self.depth += 1
            n = r.randint(1, 6)
            v = f"i{self.depth}"
            hb, py = [f"{pad}for {v} in 0..{n} {{"], [f"for {v} in range({n}):"]
            for _ in range(r.randint(1, 3)):
                h, p = self.stmt(ind + 1, loopvars + (v,))
                hb += h
                py += ["    " + x for x in p]
            hb.append(f"{pad}}}")
            self.depth -= 1
            return hb, py
        if self.depth < 3:
            self.depth += 1
            c, pc = self.cond(loopvars)
            hb, py = [f"{pad}if {c} {{"], [f"if {pc}:"]
            h, p = self.stmt(ind + 1, loopvars)
            hb += h
            py += ["    " + x for x in p]
            hb.append(f"{pad}}} else {{")
            py.append("else:")
            h, p = self.stmt(ind + 1, loopvars)
            hb += h
            py += ["    " + x for x in p]
            hb.append(f"{pad}}}")
            self.depth -= 1
            return hb, py
        return [f"{pad}v0 = v0"], ["v0 = v0"]

    def program(self):
        r = self.r
        hb = ['niyyah: "fuzz"', "HabibiType P {", "    a: int", "    b: int", "}"]
        py = []
        for f in range(self.nf):
            # helpers: pure, small (inlinable) or branching; one may recurse a bounded amount
            kind = r.choice(["arith", "branch", "rec"])
            if kind == "arith":
                m = r.randint(2, 9)
                hb += [f"HabibiFn f{f}(x: int, y: int) -> int {{", f"    GiveBack (x * {m} + y) % 1000", "}"]
                py.append(f"def f{f}(x, y): return (x * {m} + y) % 1000")
            elif kind == "branch":
                hb += [f"HabibiFn f{f}(x: int, y: int) -> int {{", "    if x > y { GiveBack (x + 1) % 1000 }", "    if x == y { GiveBack 7 }", "    GiveBack (y + 3) % 1000", "}"]
                py.append(f"def f{f}(x, y):\n    if x > y: return (x + 1) % 1000\n    if x == y: return 7\n    return (y + 3) % 1000")
            else:
                hb += [f"HabibiFn f{f}(x: int, y: int) -> int {{", "    if x % 5 == 0 { GiveBack y % 1000 }", f"    GiveBack (f{f}(x - x % 5, y + 1) + 1) % 1000", "}"]
                py.append(f"def f{f}(x, y):\n    if x % 5 == 0: return y % 1000\n    return (f{f}(x - x % 5, y + 1) + 1) % 1000")
        hb += ["bismillah"]
        init = [r.randint(0, 50) for _ in range(NV)]
        for i, n in enumerate(init):
            hb.append(f"    habibi v{i} = {n}")
        hb += ["    habibi lst: [int] = [1, 2, 3]", "    habibi flags: [bool] = [true, false]", '    habibi t = ""', '    habibi u = ""', "    habibi p = P(a: 1, b: 2)"]
        pybody = [f"v{i} = {n}" for i, n in enumerate(init)] + ["lst = [1, 2, 3]", "flags = [True, False]", "t = ''", "u = ''", "p_a = 1", "p_b = 2"]
        for _ in range(r.randint(4, 12)):
            h, p = self.stmt(1)
            hb += h
            pybody += p
        hb += [
            "    say(v0, \" \", v1, \" \", v2, \" \", v3)",
            "    habibi s = 0",
            "    for x in lst { s = s + x }",
            "    habibi c = 0",
            "    for fl in flags { if fl { c += 1 } }",
            "    say(len(lst), \" \", s, \" \", len(flags), \" \", c)",
            "    say(t, \" \", u, \" \", p.a, \" \", p.b)",
            "alhamdulillah",
        ]
        # The python model: the record is two plain variables.
        model = "\n".join(py) + "\n"
        body = "\n".join(pybody).replace("p.a", "p_a")
        model += body + "\n"
        model += "print(v0, v1, v2, v3)\nprint(len(lst), sum(lst), len(flags), sum(1 for x in flags if x))\nprint(t, u, p_a, p_b)\n"
        return "\n".join(hb) + "\n", model


def main():
    count = int(sys.argv[1]) if len(sys.argv) > 1 else 100
    first = int(sys.argv[2]) if len(sys.argv) > 2 else 1
    bad = 0
    with tempfile.TemporaryDirectory() as d:
        for seed in range(first, first + count):
            hb, model = Gen(seed).program()
            src = os.path.join(d, "f.hb")
            open(src, "w").write(hb)
            exp = subprocess.run([sys.executable, "-I", "-c", model], capture_output=True, text=True)
            if exp.returncode != 0:
                print(f"seed {seed}: model failed: {exp.stderr.strip()[-200:]}")
                bad += 1
                continue
            env = dict(os.environ, HABIBI_ZAKAT="1")
            got = subprocess.run([HABIBI, "run", src], capture_output=True, text=True, env=env, timeout=120)
            out = "\n".join(l for l in got.stdout.splitlines() if not l.startswith(("Bismillah", "Alhamdulillah", "🕌", "🤲")))
            live = [l for l in got.stderr.splitlines() if l.startswith("zakat:")]
            ok = out.strip().endswith(exp.stdout.strip()) and got.returncode == 0 and live and live[-1].startswith("zakat: 0 ")
            if not ok:
                bad += 1
                keep = f"/tmp/fuzz_fail_{seed}.hb"
                open(keep, "w").write(hb)
                print(f"seed {seed}: MISMATCH (program kept in {keep})\n  expected: {exp.stdout.strip()!r}\n  got:      {out.strip()[-200:]!r}\n  {live[-1:] or got.stderr[-200:]}")
    print(f"{count - bad}/{count} programs agreed with the model")
    sys.exit(1 if bad else 0)


main()
