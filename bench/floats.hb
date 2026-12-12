niyyah: "bench float loop"
bismillah
    habibi x = 0.0
    for i in 0..50000000 {
        x = x + sqrt(1.0 + 0.5 * x) / 3.0
    }
    say(fixed(x, 4))
alhamdulillah
