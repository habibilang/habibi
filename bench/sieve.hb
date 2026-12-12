niyyah: "bench sieve"
bismillah
    wallah n = 20000000
    wallah comp: [bool] = []
    for i in 0..n + 1 {
        push(comp, false)
    }
    habibi count = 0
    for i in 2..n + 1 {
        if !comp[i] {
            count += 1
            habibi j = i * i
            while j <= n {
                comp[j] = true
                j += i
            }
        }
    }
    say(count)
alhamdulillah
