niyyah: "Split a program across files and rebuild only what changed"

import "souq_math.hb"

bismillah
    wallah cart = [Item(name: "carpet", price: 200), Item(name: "tea", price: 20)]
    say("total: ", total(cart))
    say("with 10% off: ", discount(total(cart), 10))
    wallah t = slowSum(40, 2)
    say("async across modules: ", await t)
alhamdulillah
