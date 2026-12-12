niyyah: "Math helpers written in Habibi++"

fn pi() -> float {
    return 3.141592653589793
}

fn clamp(x: int, low: int, high: int) -> int {
    return max(low, min(x, high))
}

fn gcd(a: int, b: int) -> int {
    habibi x = abs(a)
    habibi y = abs(b)
    while y != 0 {
        wallah t = x % y
        x = y
        y = t
    }
    return x
}

fn lcm(a: int, b: int) -> int {
    if a == 0 || b == 0 {
        return 0
    }
    return abs(a / gcd(a, b) * b)
}

fn isPrime(n: int) -> bool {
    if n < 2 {
        return false
    }
    habibi i = 2
    while i * i <= n {
        if n % i == 0 {
            return false
        }
        i += 1
    }
    return true
}

fn factorial(n: int) -> int {
    habibi out = 1
    for i in 1..n + 1 {
        out = out * i
    }
    return out
}

fn sum(xs: [int]) -> int {
    habibi t = 0
    for x in xs {
        t += x
    }
    return t
}

fn mean(xs: [float]) -> float {
    if len(xs) == 0 {
        return 0.0
    }
    habibi t = 0.0
    for x in xs {
        t += x
    }
    return t / toFloat(str(len(xs)))
}

fn hypot(a: float, b: float) -> float {
    return sqrt(a * a + b * b)
}

fn powInt(base: int, exp: int) -> int {
    habibi out = 1
    for i in 0..exp {
        out = out * base
    }
    return out
}
