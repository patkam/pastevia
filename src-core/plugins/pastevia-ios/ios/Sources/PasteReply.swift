enum PasteReply: Equatable {
    case empty
    case denied
    case text(String)
}

func pasteReply(hasStrings: Bool, string: String?) -> PasteReply {
    guard hasStrings else { return .empty }
    guard let string else { return .denied }
    return string.isEmpty ? .empty : .text(string)
}
