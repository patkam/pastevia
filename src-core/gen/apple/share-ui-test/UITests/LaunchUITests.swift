import XCTest

final class LaunchUITests: XCTestCase {
    func testPageAppearsOnEveryLaunch() {
        continueAfterFailure = false
        let pastevia = XCUIApplication(bundleIdentifier: "com.pastevia.app")
        pastevia.launchArguments = ["-AppleLanguages", "(en)"]
        for round in 1...20 {
            pastevia.terminate()
            pastevia.launch()
            requirePage(of: pastevia, "launch \(round)")
        }
    }
}

extension XCTestCase {
    func requirePage(of app: XCUIApplication, _ name: String) {
        let box = app.webViews.textViews.firstMatch
        let start = Date()
        if box.waitForExistence(timeout: 45) {
            print("page shown after \(Int(Date().timeIntervalSince(start))) s, \(name)")
            return
        }
        printScreen(name)
        let late = box.waitForExistence(timeout: 60)
        printScreen(name)
        XCTFail("page blank for 45 s, \(name), appeared later: \(late)\n\(app.debugDescription)")
    }

    private func printScreen(_ name: String) {
        let image = XCUIScreen.main.screenshot().image
        let size = CGSize(width: 200, height: 200 * image.size.height / image.size.width)
        let small = UIGraphicsImageRenderer(size: size).jpegData(withCompressionQuality: 0.5) { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }
        print("screen \(name): \(small.base64EncodedString())")
    }
}
