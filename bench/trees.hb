niyyah: "bench binary trees"
HabibiType Node {
    left: ?Node
    right: ?Node
}
fn build(d: int) -> Node {
    if d == 0 {
        return Node(left: NothingHabibi, right: NothingHabibi)
    }
    return Node(left: build(d - 1), right: build(d - 1))
}
fn check(n: Node) -> int {
    habibi c = 1
    if n.left != NothingHabibi {
        c = c + check(n.left wallah)
    }
    if n.right != NothingHabibi {
        c = c + check(n.right wallah)
    }
    return c
}
bismillah
    habibi total = 0
    for i in 0..20 {
        total = total + check(build(18))
    }
    say(total)
alhamdulillah
