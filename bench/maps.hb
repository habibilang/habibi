niyyah: "bench maps"
bismillah
    wallah m: {int: int} = {}
    for i in 0..1000000 {
        m[i * 7] = i
    }
    habibi t = 0
    for i in 0..1000000 {
        t = t + m[i * 7]
    }
    wallah w: {string: int} = {}
    for i in 0..200000 {
        w["key" + str(i)] = i
    }
    for i in 0..200000 {
        t = t + w["key" + str(i)]
    }
    say(t, " ", len(m), " ", len(w))
alhamdulillah
