niyyah: "Tour the standard library: namespaced imports of std/*.hb"
import "std/str.hb" as str
import "std/math.hb" as math
import "std/json.hb" as json
import "std/test.hb" as t

bismillah
    say(str.repeatText("ab", 3), " ", str.count("banana", "an"), " ", str.reverse("héllo"), " ", str.capitalize("salam"))
    say(math.gcd(48, 18), " ", math.lcm(4, 6), " ", math.isPrime(97), " ", math.factorial(10))
    wallah person = {"name": "Zaid", "city": "Makkah"}
    wallah text = json.encodeStrings(person)
    say(text)
    wallah back = json.parseFlat(text)
    t.eqStr(back["city"], "Makkah", "round trip")
    say("round trip ok, ", len(back), " keys")
alhamdulillah
