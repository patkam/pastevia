import Foundation

@main
struct SharedAgeCheck {
    static func check<T: Equatable>(_ name: String, _ got: T, _ want: T) -> Bool {
        if got == want {
            print("ok \(name)")
            return true
        }
        print("FAIL \(name): got \(String(describing: got)), want \(String(describing: want))")
        return false
    }

    static func main() {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let missing = dir.appendingPathComponent("missing")
        let results = [
            check("fresh0", freshShared(text: "ก", at: 1000, now: 1000), "ก"),
            check("fresh600", freshShared(text: "a\nb", at: 1000, now: 1600), "a\nb"),
            check("stale601", freshShared(text: "a", at: 1000, now: 1601), nil),
            check("negativeAge", freshShared(text: "a", at: 1000, now: 999), nil),
            check("missingAt", freshShared(text: "a", at: nil, now: 1000), nil),
            check("missingText", freshShared(text: nil, at: 1000, now: 1000), nil),
            check("emptyText", freshShared(text: "", at: 1000, now: 1000), nil),
            check("saveWorks", saveSharedFile("ก\nข", at: 1000, in: dir), true),
            check("roundTrip", takeSharedFile(from: dir, now: 1000), "ก\nข"),
            check("takenOnce", takeSharedFile(from: dir, now: 1000), nil),
            check("lastWins", saveSharedFile("A", at: 1000, in: dir) && saveSharedFile("B", at: 1001, in: dir) ? takeSharedFile(from: dir, now: 1001) : "save failed", "B"),
            check("staleFile", saveSharedFile("a", at: 1000, in: dir) ? takeSharedFile(from: dir, now: 1601) : "save failed", nil),
            check("staleRemoved", takeSharedFile(from: dir, now: 1000), nil),
            check("noLeftovers", (try? FileManager.default.contentsOfDirectory(atPath: dir.path).count) ?? -1, 0),
            check("saveFailsWithoutDir", saveSharedFile("a", at: 1000, in: missing), false),
            check("takeWithoutDir", takeSharedFile(from: missing, now: 1000), nil),
        ]
        try? FileManager.default.removeItem(at: dir)
        exit(results.allSatisfy { $0 } ? 0 : 1)
    }
}
