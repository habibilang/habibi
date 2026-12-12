niyyah: "Shared helpers for the souq"

type Item { name: string, price: int }

fn total(items: [Item]) -> int {
    habibi sum = 0
    for it in items {
        sum += it.price
    }
    return sum
}

fn discount(price: int, percent: int) -> int {
    return price - price * percent / 100
}

async fn slowSum(a: int, b: int) -> int {
    Relax(5)
    return a + b
}
