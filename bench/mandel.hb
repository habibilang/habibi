niyyah: "bench mandelbrot"
bismillah
    habibi inside = 0
    for py in 0..600 {
        for px in 0..800 {
            wallah cr = toFloat(px) / 800.0 * 3.5 - 2.5
            wallah ci = toFloat(py) / 600.0 * 2.0 - 1.0
            habibi zr = 0.0
            habibi zi = 0.0
            habibi k = 0
            while k < 200 && zr * zr + zi * zi < 4.0 {
                wallah t = zr * zr - zi * zi + cr
                zi = 2.0 * zr * zi + ci
                zr = t
                k += 1
            }
            if k == 200 {
                inside += 1
            }
        }
    }
    say(inside)
alhamdulillah
