let sharedSuite = "group.com.pastevia.app"
let sharedKey = "shared"
let sharedAtKey = "sharedAt"

func freshShared(text: String?, at: Double?, now: Double) -> String? {
    guard let text, !text.isEmpty, let at else { return nil }
    let age = now - at
    return age >= 0 && age <= 600 ? text : nil
}

func saveSharedFile(_ text: String, at: Double, in dir: URL) -> Bool {
    return false
}

func takeSharedFile(from dir: URL, now: Double) -> String? {
    return nil
}
