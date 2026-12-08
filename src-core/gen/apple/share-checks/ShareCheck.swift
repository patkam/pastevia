import Foundation

@main
struct ShareCheck {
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
            check("urlWinsOverText", sharedPick(url: "https://example.com/?a=1", text: "Example"), "https://example.com/?a=1"),
            check("textOnly", sharedPick(url: nil, text: "สวัสดี\nบรรทัดสอง"), "สวัสดี\nบรรทัดสอง"),
            check("emoji", sharedPick(url: nil, text: "👍🏽"), "👍🏽"),
            check("blankText", sharedPick(url: nil, text: " \n\t"), nil),
            check("blankUrlUsesText", sharedPick(url: "", text: "a"), "a"),
            check("none", sharedPick(url: nil, text: nil), nil),
            check("thaiSaved", shareMessage(languages: ["th-TH", "en"], saved: true), "บันทึกแล้ว เปิด Pastevia เพื่อเลือกอุปกรณ์และส่ง"),
            check("englishSaved", shareMessage(languages: ["en-US"], saved: true), "Saved. Open Pastevia to choose a device and send."),
            check("thaiNothing", shareMessage(languages: ["th"], saved: false), "ไม่มีข้อความให้แชร์"),
            check("englishNothing", shareMessage(languages: [], saved: false), "Nothing to share."),
        ]
        exit(results.allSatisfy { $0 } ? 0 : 1)
    }
}
