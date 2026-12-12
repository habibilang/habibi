niyyah: "bench text map"
bismillah
    habibi m: {string: int} = {}
    for i in 0..300000 {
        wallah k = "key" + str(i % 5000)
        if has(m, k) { m[k] = m[k] + 1 } else { m[k] = 1 }
    }
    say(len(m))
alhamdulillah
