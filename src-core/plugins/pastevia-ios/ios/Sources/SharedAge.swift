import Foundation

let sharedSuite = "group.com.pastevia.app"
let sharedFileName = "shared.json"

struct SharedItem: Codable {
    let text: String
    let at: Double
}

func freshShared(text: String?, at: Double?, now: Double) -> String? {
    guard let text, !text.isEmpty, let at else { return nil }
    let age = now - at
    return age >= 0 && age <= 600 ? text : nil
}

func saveSharedFile(_ text: String, at: Double, in dir: URL) -> Bool {
    guard let data = try? JSONEncoder().encode(SharedItem(text: text, at: at)) else { return false }
    return (try? data.write(to: dir.appendingPathComponent(sharedFileName), options: .atomic)) != nil
}

func takeSharedFile(from dir: URL, now: Double) -> String? {
    let taken = dir.appendingPathComponent("taken-\(UUID().uuidString)")
    guard (try? FileManager.default.moveItem(at: dir.appendingPathComponent(sharedFileName), to: taken)) != nil else {
        return nil
    }
    defer { try? FileManager.default.removeItem(at: taken) }
    guard let data = try? Data(contentsOf: taken),
          let item = try? JSONDecoder().decode(SharedItem.self, from: data)
    else { return nil }
    return freshShared(text: item.text, at: item.at, now: now)
}
