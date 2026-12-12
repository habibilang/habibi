niyyah: "bench lists"
bismillah
    wallah xs: [int] = []
    for i in 0..10000000 {
        push(xs, i)
    }
    habibi t = 0
    for x in xs {
        t = t + x
    }
    for i in 0..10000000 {
        t = t + xs[i] % 3
    }
    say(t)
alhamdulillah
