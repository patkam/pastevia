let sharedSuite = "group.com.pastevia.app"
let sharedKey = "shared"
let sharedAtKey = "sharedAt"

func freshShared(text: String?, at: Double?, now: Double) -> String? {
    guard let text, !text.isEmpty, let at else { return nil }
    let age = now - at
    return age >= 0 && age <= 600 ? text : nil
}
