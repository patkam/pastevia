import XCTest

final class ShareUITests: XCTestCase {
    private let source = XCUIApplication()
    private let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
    private let pastevia = XCUIApplication(bundleIdentifier: "com.pastevia.app")
    private let page = "http://127.0.0.1:8099/page.html?a=1"

    override func setUp() {
        continueAfterFailure = false
        pastevia.launchArguments = ["-AppleLanguages", "(en)"]
        pastevia.terminate()
    }

    func testLinkFromSafari() {
        XCUIDevice.shared.system.open(URL(string: page)!)
        require(safari.webViews.staticTexts["pastevia-test page"], in: safari)
        let tip = safari.buttons["xmark.circle.fill"]
        if tip.waitForExistence(timeout: 10) {
            tip.tap()
        }
        require(safari.buttons["More"], in: safari).tap()
        let share = safari.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Share'")).firstMatch
        require(share, in: safari).tap()
        pickPastevia(in: safari)
        pastevia.launch()
        expectText(page)
    }

    func testParagraphWithLinkIsKeptWhole() {
        source.launch()
        share("Paragraph")
        pastevia.launch()
        expectText("อ่านต่อที่ https://example.com/story?a=1 แล้วบอกด้วย\npastevia-test second line")
    }

    func testLastOfTwoSharesWins() {
        source.launch()
        share("First")
        share("Second")
        pastevia.launch()
        expectText("pastevia-test second")
    }

    func testShareWhilePasteviaIsRunning() {
        pastevia.launch()
        require(pastevia.webViews.textViews.firstMatch, in: pastevia)
        source.launch()
        share("First")
        pastevia.activate()
        expectText("pastevia-test first")
    }

    private func share(_ button: String) {
        require(source.buttons[button], in: source).tap()
        pickPastevia(in: source)
    }

    private func pickPastevia(in app: XCUIApplication) {
        let icon = app.cells.matching(NSPredicate(format: "label == 'Pastevia'")).firstMatch
        require(icon, in: app).tap()
        let saved = app.staticTexts["Saved. Open Pastevia to choose a device and send."]
        require(saved, in: app)
        Thread.sleep(forTimeInterval: 1)
        app.buttons["OK"].firstMatch.tap()
        XCTAssertTrue(saved.waitForNonExistence(timeout: 10), app.debugDescription)
    }

    private func expectText(_ text: String) {
        let box = pastevia.webViews.textViews.firstMatch
        let filled = expectation(for: NSPredicate(format: "value == %@", text), evaluatedWith: box)
        if XCTWaiter().wait(for: [filled], timeout: 30) != .completed {
            XCTFail("want \(text)\n\(pastevia.debugDescription)")
        }
    }

    @discardableResult
    private func require(_ element: XCUIElement, in app: XCUIApplication) -> XCUIElement {
        XCTAssertTrue(element.waitForExistence(timeout: 30), "missing \(element)\n\(app.debugDescription)")
        return element
    }
}
