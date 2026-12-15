import Foundation

@main
struct ShareCheck {
    static func check<T: Equatable>(_ name: String, _ got: T, _ want: T) -> Bool {
        if got == want {
            print("ok \(name)")
            return true
        }
        print("FAIL \(name): got \(String(describing: got)), want \(String(describing: want))")
        return false
    }

    static func main() {
        let results = [
            check("urlWinsOverText", sharedPick(url: "https://example.com/?a=1", text: "Example"), "https://example.com/?a=1"),
            check("textOnly", sharedPick(url: nil, text: "สวัสดี\nบรรทัดสอง"), "สวัสดี\nบรรทัดสอง"),
            check("emoji", sharedPick(url: nil, text: "👍🏽"), "👍🏽"),
            check("blankText", sharedPick(url: nil, text: " \n\t"), nil),
            check("blankUrlUsesText", sharedPick(url: "", text: "a"), "a"),
            check("none", sharedPick(url: nil, text: nil), nil),
            check("fileUrlIgnored", sharedPick(url: "file:///private/var/mobile/a.txt", text: nil), nil),
            check("fileUrlUsesText", sharedPick(url: "file:///a.txt", text: "a"), "a"),
            check("textHoldingUrlKept", sharedPick(url: "https://example.com/x", text: "ดู https://example.com/x นะ"), "ดู https://example.com/x นะ"),
            check("thaiSaved", shareMessage(languages: ["th-TH", "en"], saved: true), "บันทึกแล้ว เปิด Pastevia เพื่อเลือกอุปกรณ์และส่ง"),
            check("englishSaved", shareMessage(languages: ["en-US"], saved: true), "Saved. Open Pastevia to choose a device and send."),
            check("thaiNothing", shareMessage(languages: ["th"], saved: false), "ไม่มีข้อความให้แชร์"),
            check("englishNothing", shareMessage(languages: [], saved: false), "Nothing to share."),
            check("stringItem", sharedString("a"), "a"),
            check("dataItem", sharedString(Data("ก\nข".utf8)), "ก\nข"),
            check("attributedItem", sharedString(NSAttributedString(string: "b")), "b"),
            check("urlItem", sharedString(URL(string: "https://example.com/?a=1")!), "https://example.com/?a=1"),
            check("otherItem", sharedString(5), nil),
            check("missingItem", sharedString(nil), nil),
            check("savedWithGroup", canSave(text: "a", groupReady: true), true),
            check("notSavedWithoutGroup", canSave(text: "a", groupReady: false), false),
            check("notSavedWithoutText", canSave(text: nil, groupReady: true), false),
        ]
        exit(results.allSatisfy { $0 } ? 0 : 1)
    }
}
