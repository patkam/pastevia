import Foundation

@main
struct SharedAgeCheck {
    static func check(_ name: String, _ got: String?, _ want: String?) -> Bool {
        if got == want {
            print("ok \(name)")
            return true
        }
        print("FAIL \(name): got \(String(describing: got)), want \(String(describing: want))")
        return false
    }

    static func main() {
        let results = [
            check("fresh0", freshShared(text: "ก", at: 1000, now: 1000), "ก"),
            check("fresh600", freshShared(text: "a\nb", at: 1000, now: 1600), "a\nb"),
            check("stale601", freshShared(text: "a", at: 1000, now: 1601), nil),
            check("negativeAge", freshShared(text: "a", at: 1000, now: 999), nil),
            check("missingAt", freshShared(text: "a", at: nil, now: 1000), nil),
            check("missingText", freshShared(text: nil, at: 1000, now: 1000), nil),
            check("emptyText", freshShared(text: "", at: 1000, now: 1000), nil),
        ]
        exit(results.allSatisfy { $0 } ? 0 : 1)
    }
}
