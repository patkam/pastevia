import UIKit
import UniformTypeIdentifiers

class ShareViewController: UIViewController {
    private var started = false
    private var sharedURL: String?
    private var sharedText: String?

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !started else { return }
        started = true
        let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? [])
            .flatMap { $0.attachments ?? [] }
        let group = DispatchGroup()
        if let provider = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.url.identifier) }) {
            group.enter()
            provider.loadItem(forTypeIdentifier: UTType.url.identifier) { item, _ in
                DispatchQueue.main.async {
                    self.sharedURL = sharedString(item)
                    group.leave()
                }
            }
        }
        if let provider = providers.first(where: { $0.hasItemConformingToTypeIdentifier(UTType.plainText.identifier) }) {
            group.enter()
            provider.loadItem(forTypeIdentifier: UTType.plainText.identifier) { item, _ in
                DispatchQueue.main.async {
                    self.sharedText = sharedString(item)
                    group.leave()
                }
            }
        }
        group.notify(queue: .main) {
            self.finish(sharedPick(url: self.sharedURL, text: self.sharedText))
        }
    }

    private func finish(_ text: String?) {
        let suite = "group.com.pastevia.app"
        let groupReady = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: suite) != nil
        let saved = canSave(text: text, groupReady: groupReady)
        if saved, let text, let defaults = UserDefaults(suiteName: suite) {
            defaults.set(text, forKey: "shared")
            defaults.set(Date().timeIntervalSince1970, forKey: "sharedAt")
        }
        let alert = UIAlertController(
            title: "Pastevia",
            message: shareMessage(languages: Locale.preferredLanguages, saved: saved),
            preferredStyle: .alert
        )
        alert.addAction(UIAlertAction(title: "OK", style: .default) { _ in
            if saved {
                self.extensionContext?.completeRequest(returningItems: nil)
            } else {
                self.extensionContext?.cancelRequest(withError: NSError(domain: "pastevia", code: 0))
            }
        })
        present(alert, animated: true)
    }
}
