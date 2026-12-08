import Foundation

@main
struct PasteReplyCheck {
    static func check(_ name: String, _ got: PasteReply, _ want: PasteReply) -> Bool {
        if got == want {
            print("ok \(name)")
            return true
        }
        print("FAIL \(name): got \(got), want \(want)")
        return false
    }

    static func main() {
        let results = [
            check("noStrings", pasteReply(hasStrings: false, string: nil), .empty),
            check("denied", pasteReply(hasStrings: true, string: nil), .denied),
            check("thai", pasteReply(hasStrings: true, string: "สวัสดี"), .text("สวัสดี")),
            check("emoji", pasteReply(hasStrings: true, string: "👍🏽"), .text("👍🏽")),
            check("multiline", pasteReply(hasStrings: true, string: "a\nb\n"), .text("a\nb\n")),
            check("emptyString", pasteReply(hasStrings: true, string: ""), .empty),
        ]
        exit(results.allSatisfy { $0 } ? 0 : 1)
    }
}
