niyyah: "bench nbody-ish"
HabibiType P {
    x: float
    y: float
    vx: float
    vy: float
}
bismillah
    wallah a = P(x: 0.0, y: 0.0, vx: 0.0, vy: 0.1)
    wallah b = P(x: 1.0, y: 0.0, vx: 0.0, vy: 0.0)
    for i in 0..20000000 {
        wallah dx = b.x - a.x
        wallah dy = b.y - a.y
        wallah d2 = dx * dx + dy * dy + 0.01
        wallah inv = 0.001 / (d2 * sqrt(d2))
        a.vx = a.vx + dx * inv
        a.vy = a.vy + dy * inv
        b.vx = b.vx - dx * inv
        b.vy = b.vy - dy * inv
        a.x = a.x + a.vx * 0.01
        a.y = a.y + a.vy * 0.01
        b.x = b.x + b.vx * 0.01
        b.y = b.y + b.vy * 0.01
    }
    say(fixed(a.x, 4), " ", fixed(b.y, 4))
alhamdulillah
