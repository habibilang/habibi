niyyah: "JSON text helpers. The type system has no variant type, so this covers encoding and flat objects."

fn quote(s: string) -> string {
    habibi out = "\""
    for i in 0..len(s) {
        wallah c = slice(s, i, i + 1)
        if c == "\"" {
            out = out + "\\\""
        } elif c == "\\" {
            out = out + "\\\\"
        } elif c == "\n" {
            out = out + "\\n"
        } elif c == "\t" {
            out = out + "\\t"
        } else {
            out = out + c
        }
    }
    return out + "\""
}

fn encodeStrings(m: {string: string}) -> string {
    wallah parts: [string] = []
    for k in keys(m) {
        push(parts, quote(k) + ":" + quote(m[k]))
    }
    return "{" + join(parts, ",") + "}"
}

fn encodeInts(m: {string: int}) -> string {
    wallah parts: [string] = []
    for k in keys(m) {
        push(parts, quote(k) + ":" + str(m[k]))
    }
    return "{" + join(parts, ",") + "}"
}

fn encodeList(xs: [string]) -> string {
    wallah parts: [string] = []
    for x in xs {
        push(parts, quote(x))
    }
    return "[" + join(parts, ",") + "]"
}

fn skipSpace(s: string, at: int) -> int {
    habibi i = at
    while i < len(s) && (slice(s, i, i + 1) == " " || slice(s, i, i + 1) == "\n" || slice(s, i, i + 1) == "\t" || slice(s, i, i + 1) == "\r") {
        i += 1
    }
    return i
}

// Reads the string literal starting at s[at] (which must be a quote). The decoded text goes
// to out[0] and the index after the closing quote to out[1].
fn readString(s: string, at: int, out: [string], next: [int]) {
    habibi i = at + 1
    habibi text = ""
    while i < len(s) {
        wallah c = slice(s, i, i + 1)
        if c == "\"" {
            next[0] = i + 1
            out[0] = text
            return
        }
        if c == "\\" && i + 1 < len(s) {
            wallah e = slice(s, i + 1, i + 2)
            if e == "n" {
                text = text + "\n"
            } elif e == "t" {
                text = text + "\t"
            } else {
                text = text + e
            }
            i += 2
        } else {
            text = text + c
            i += 1
        }
    }
    YaAllah("JSON string never ends habibi")
}

// Parses a flat object like {"a": "x", "n": 3, "ok": true}. Every value comes back as text
// (strings decoded, numbers and literals as written). Nested objects and arrays raise an error.
fn parseFlat(s: string) -> {string: string} {
    wallah out: {string: string} = {}
    habibi i = skipSpace(s, 0)
    if i >= len(s) || slice(s, i, i + 1) != "{" {
        YaAllah("JSON object must start with { habibi")
    }
    i = skipSpace(s, i + 1)
    if slice(s, i, i + 1) == "}" {
        return out
    }
    wallah buf = [""]
    wallah next = [0]
    while true {
        i = skipSpace(s, i)
        if slice(s, i, i + 1) != "\"" {
            YaAllah("JSON key must be a string habibi")
        }
        readString(s, i, buf, next)
        wallah key = buf[0]
        i = skipSpace(s, next[0])
        if slice(s, i, i + 1) != ":" {
            YaAllah("JSON needs a : after the key habibi")
        }
        i = skipSpace(s, i + 1)
        wallah c = slice(s, i, i + 1)
        if c == "\"" {
            readString(s, i, buf, next)
            out[key] = buf[0]
            i = next[0]
        } elif c == "{" || c == "[" {
            YaAllah("parseFlat does not read nested JSON habibi")
        } else {
            habibi j = i
            while j < len(s) && slice(s, j, j + 1) != "," && slice(s, j, j + 1) != "}" {
                j += 1
            }
            out[key] = trim(slice(s, i, j))
            i = j
        }
        i = skipSpace(s, i)
        wallah d = slice(s, i, i + 1)
        if d == "," {
            i += 1
        } elif d == "}" {
            return out
        } else {
            YaAllah("JSON expected , or } habibi")
        }
    }
    return out
}
