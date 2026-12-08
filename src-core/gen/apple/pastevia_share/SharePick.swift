import Foundation

func sharedPick(url: String?, text: String?) -> String? {
    let web = url.flatMap { $0.isEmpty || URL(string: $0)?.isFileURL == true ? nil : $0 }
    let words = text.flatMap { $0.contains(where: { !$0.isWhitespace }) ? $0 : nil }
    if let web, let words, words.contains(web) {
        return words
    }
    return web ?? words
}

func shareMessage(languages: [String], saved: Bool) -> String {
    let thai = languages.first?.hasPrefix("th") ?? false
    switch (thai, saved) {
    case (true, true):
        return "บันทึกแล้ว เปิด Pastevia เพื่อเลือกอุปกรณ์และส่ง"
    case (false, true):
        return "Saved. Open Pastevia to choose a device and send."
    case (true, false):
        return "ไม่มีข้อความให้แชร์"
    case (false, false):
        return "Nothing to share."
    }
}

func sharedString(_ item: Any?) -> String? {
    switch item {
    case let string as String:
        return string
    case let url as URL:
        return url.absoluteString
    case let data as Data:
        return String(data: data, encoding: .utf8)
    case let attributed as NSAttributedString:
        return attributed.string
    default:
        return nil
    }
}
