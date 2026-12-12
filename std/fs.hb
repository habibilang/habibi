niyyah: "File helpers written in Habibi++ on top of readFile/writeFile"

fn readLines(path: string) -> [string] {
    wallah out: [string] = []
    for line in split(readFile(path), "\n") {
        push(out, line)
    }
    if len(out) > 0 && out[len(out) - 1] == "" {
        pop(out)
    }
    return out
}

fn writeLines(path: string, lines: [string]) {
    writeFile(path, join(lines, "\n") + "\n")
}

fn copy(from: string, to: string) {
    writeFile(to, readFile(from))
}

fn readOr(path: string, fallback: string) -> string {
    if fileExists(path) {
        return readFile(path)
    }
    return fallback
}

fn join2(a: string, b: string) -> string {
    if len(a) > 0 && slice(a, len(a) - 1, len(a)) == "/" {
        return a + b
    }
    return a + "/" + b
}
