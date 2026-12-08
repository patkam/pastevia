import SwiftRs
import Tauri
import UIKit

struct WriteTextArgs: Decodable {
    let text: String
}

class PasteviaPlugin: Plugin {
    @objc public func readText(_ invoke: Invoke) {
        let board = UIPasteboard.general
        let hasStrings = board.hasStrings
        switch pasteReply(hasStrings: hasStrings, string: hasStrings ? board.string : nil) {
        case .empty:
            invoke.resolve([:])
        case .denied:
            invoke.reject("denied")
        case .text(let text):
            invoke.resolve(["text": text])
        }
    }

    @objc public func writeText(_ invoke: Invoke) {
        guard let args = try? invoke.parseArgs(WriteTextArgs.self) else {
            invoke.reject("unavailable")
            return
        }
        UIPasteboard.general.string = args.text
        invoke.resolve()
    }

    @objc public func takeShared(_ invoke: Invoke) {
        guard FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: sharedSuite) != nil,
              let defaults = UserDefaults(suiteName: sharedSuite)
        else {
            invoke.reject("unavailable")
            return
        }
        let text = defaults.string(forKey: sharedKey)
        let at = defaults.object(forKey: sharedAtKey) as? Double
        defaults.removeObject(forKey: sharedKey)
        defaults.removeObject(forKey: sharedAtKey)
        if let fresh = freshShared(text: text, at: at, now: Date().timeIntervalSince1970) {
            invoke.resolve(["text": fresh])
        } else {
            invoke.resolve([:])
        }
    }
}

@_cdecl("init_plugin_pastevia")
func initPlugin() -> Plugin {
    return PasteviaPlugin()
}
