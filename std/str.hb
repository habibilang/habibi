niyyah: "Text helpers written in Habibi++ on top of the builtins"

// "ab" repeated 3 times is "ababab"
fn repeatText(s: string, n: int) -> string {
    habibi out = ""
    for i in 0..n {
        out = out + s
    }
    return out
}

// How many times `sub` appears in `s` without overlapping.
fn count(s: string, sub: string) -> int {
    if len(sub) == 0 {
        return 0
    }
    habibi n = 0
    habibi at = 0
    while at <= len(s) - len(sub) {
        if slice(s, at, at + len(sub)) == sub {
            n += 1
            at += len(sub)
        } else {
            at += 1
        }
    }
    return n
}

fn isDigit(c: string) -> bool {
    return len(c) == 1 && ord(c) >= 48 && ord(c) <= 57
}

fn isAlpha(c: string) -> bool {
    if len(c) != 1 {
        return false
    }
    wallah o = ord(c)
    return (o >= 65 && o <= 90) || (o >= 97 && o <= 122)
}

// Reverses by characters, so Arabic and emoji stay intact.
fn reverse(s: string) -> string {
    habibi out = ""
    for i in 0..runeLen(s) {
        out = charAt(s, i) + out
    }
    return out
}

fn capitalize(s: string) -> string {
    if len(s) == 0 {
        return s
    }
    return shout(charAt(s, 0)) + slice(s, len(charAt(s, 0)), len(s))
}

fn center(s: string, width: int) -> string {
    wallah n = runeLen(s)
    if width <= n {
        return s
    }
    wallah left = (width - n) / 2
    return padRight(padLeft(s, n + left, " "), width, " ")
}

// Splits on newlines, dropping a trailing empty line.
fn lines(s: string) -> [string] {
    wallah parts = split(s, "\n")
    wallah out: [string] = []
    for p in parts {
        push(out, p)
    }
    if len(out) > 0 && out[len(out) - 1] == "" {
        pop(out)
    }
    return out
}
