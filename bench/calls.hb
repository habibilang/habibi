niyyah: "bench small calls"
HabibiFn sq(x: int) -> int { GiveBack x * x }
HabibiFn clamp(x: int, lo: int, hi: int) -> int {
    if x < lo { GiveBack lo }
    if x > hi { GiveBack hi }
    GiveBack x
}
bismillah
    habibi t = 0
    for i in 0..100000000 {
        t = t + clamp(sq(i % 1000), 10, 500000)
    }
    say(t)
alhamdulillah
