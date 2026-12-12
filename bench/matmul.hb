niyyah: "bench matmul"
bismillah
    wallah n = 200
    habibi a: [[float]] = []
    habibi b: [[float]] = []
    habibi c: [[float]] = []
    for i in 0..n {
        habibi ra: [float] = []
        habibi rb: [float] = []
        habibi rc: [float] = []
        for j in 0..n {
            push(ra, toFloat(i + j) / 10.0)
            push(rb, toFloat(i - j) / 10.0)
            push(rc, 0.0)
        }
        push(a, ra)
        push(b, rb)
        push(c, rc)
    }
    for i in 0..n {
        for j in 0..n {
            habibi s = 0.0
            for k in 0..n {
                s = s + a[i][k] * b[k][j]
            }
            c[i][j] = s
        }
    }
    say(c[10][10], " ", c[199][199])
alhamdulillah
