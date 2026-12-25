import UIKit

final class SourceController: UIViewController {
    private let items: [(String, [Any])] = [
        ("Paragraph", [
            "อ่านต่อที่ https://example.com/story?a=1 แล้วบอกด้วย\npastevia-test second line",
            URL(string: "https://example.com/story?a=1")!,
        ]),
        ("First", ["pastevia-test first"]),
        ("Second", ["pastevia-test second"]),
    ]

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        let stack = UIStackView()
        stack.axis = .vertical
        stack.spacing = 24
        for (title, content) in items {
            let action = UIAction(title: title) { [weak self] _ in self?.share(content) }
            stack.addArrangedSubview(UIButton(configuration: .filled(), primaryAction: action))
        }
        stack.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(stack)
        NSLayoutConstraint.activate([
            stack.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            stack.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 24),
        ])
    }

    private func share(_ content: [Any]) {
        present(UIActivityViewController(activityItems: content, applicationActivities: nil), animated: true)
    }
}

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {
    var window: UIWindow?

    func application(
        _ application: UIApplication,
        didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?
    ) -> Bool {
        window = UIWindow(frame: UIScreen.main.bounds)
        window?.rootViewController = SourceController()
        window?.makeKeyAndVisible()
        return true
    }
}
