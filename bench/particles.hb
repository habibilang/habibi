niyyah: "bench particles"
HabibiType P { x: float
 y: float
 vx: float
 vy: float }
bismillah
    habibi ps: [P] = []
    for i in 0..1000 {
        push(ps, P(x: toFloat(i), y: toFloat(i) * 0.5, vx: 1.0, vy: -0.5))
    }
    for step in 0..5000 {
        for p in ps {
            p.x = p.x + p.vx * 0.01
            p.y = p.y + p.vy * 0.01
            if p.x > 500.0 { p.vx = 0.0 - p.vx }
            if p.y < 0.0 { p.vy = 0.0 - p.vy }
        }
    }
    habibi sx = 0.0
    for p in ps { sx = sx + p.x + p.y }
    say(sx)
alhamdulillah
