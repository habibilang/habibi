niyyah: "bench sort"
bismillah
    wallah xs: [int] = []
    habibi seed = 12345
    for i in 0..2000000 {
        seed = (seed * 1103515245 + 12345) % 2147483648
        push(xs, seed)
    }
    sort(xs)
    say(xs[0], " ", xs[1000000], " ", xs[1999999])
alhamdulillah
