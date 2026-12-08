import Foundation

func sharedPick(url: String?, text: String?) -> String? {
    if let url, !url.isEmpty {
        return url
    }
    if let text, text.contains(where: { !$0.isWhitespace }) {
        return text
    }
    return nil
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
    return nil
}

func canSave(text: String?, groupReady: Bool) -> Bool {
    return text != nil
}
