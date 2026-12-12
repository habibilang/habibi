niyyah: "A tiny test kit: failures raise an error and stop the program"

fn ok(cond: bool, why: string) {
    TrustButVerify(cond, why)
}

fn eqInt(got: int, want: int, why: string) {
    TrustButVerify(got == want, why + ": got " + str(got) + ", wanted " + str(want))
}

fn eqStr(got: string, want: string, why: string) {
    TrustButVerify(got == want, why + ": got '" + got + "', wanted '" + want + "'")
}

fn eqFloat(got: float, want: float, why: string) {
    TrustButVerify(abs(got - want) < 0.000001, why + ": got " + str(got) + ", wanted " + str(want))
}
