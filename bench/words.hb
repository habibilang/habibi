niyyah: "bench words"
bismillah
    habibi parts: [string] = []
    for i in 0..300000 {
        push(parts, "word" + str(i % 1000))
    }
    wallah text = join(parts, " ")
    wallah back = split(text, " ")
    wallah counts: {string: int} = {}
    for w in back {
        if has(counts, w) {
            counts[w] = counts[w] + 1
        } else {
            counts[w] = 1
        }
    }
    say(len(text), " ", len(back), " ", len(counts), " ", counts["word7"])
alhamdulillah
