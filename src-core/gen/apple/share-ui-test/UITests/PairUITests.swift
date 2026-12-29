import XCTest

final class PairUITests: XCTestCase {
    private let pastevia = XCUIApplication(bundleIdentifier: "com.pastevia.app")

    override func setUp() {
        continueAfterFailure = false
        pastevia.launchArguments = ["-AppleLanguages", "(en)"]
    }

    func testPairThenSendBothWays() {
        let address = mac("address")
        mac("open")
        mac("wait")

        pastevia.launch()
        requirePage(of: pastevia, "first launch")
        Thread.sleep(forTimeInterval: 2)
        button("Devices").tap()
        let field = pastevia.webViews.textFields.firstMatch
        if !field.waitForExistence(timeout: 10) {
            print("the Devices tap did nothing, tapping again")
            button("Devices").tap()
        }
        require(field)
        field.tap()
        field.typeText(address)
        closeKeyboard()
        XCTAssertEqual(field.value as? String, address)
        button("Add").tap()
        button("Pair \(address)").tap()

        let digits = pastevia.staticTexts.matching(NSPredicate(format: "label MATCHES '[0-9]{3}'"))
        require(digits.element(boundBy: 1))
        let code = digits.element(boundBy: 0).label + digits.element(boundBy: 1).label
        mac("match", code)
        button("Codes match").tap()
        require(pastevia.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Paired with'")).firstMatch)
        mac("paired")
        print("ok paired with the same code")

        button("Send").tap()
        let box = require(pastevia.webViews.textViews.firstMatch)
        box.tap()
        box.typeText("pastevia-test from iPhone")
        waitUntil(box, "value CONTAINS 'from iPhone'")
        let typed = box.value as? String ?? ""
        closeKeyboard()
        let send = buttonStarting("Send to")
        waitUntil(send, "isEnabled == true")
        send.tap()
        mac("received", typed)
        print("ok iPhone to Mac: \(typed)")

        pastevia.terminate()
        mac("quit")
        pastevia.launch()
        requirePage(of: pastevia, "second launch")
        let text = "pastevia-test from Mac สวัสดี"
        mac("send", text)
        require(pastevia.staticTexts[text])
        print("ok Mac to iPhone, still paired after both apps restarted")
    }

    @discardableResult
    private func mac(_ step: String, _ text: String = "") -> String {
        var url = URLComponents(string: "http://127.0.0.1:8098/\(step)")!
        url.queryItems = [URLQueryItem(name: "text", value: text)]
        var request = URLRequest(url: url.url!)
        request.timeoutInterval = 400
        let done = expectation(description: step)
        var answer = "no answer"
        var status = 0
        URLSession.shared.dataTask(with: request) { data, response, error in
            status = (response as? HTTPURLResponse)?.statusCode ?? 0
            answer = data.flatMap { String(data: $0, encoding: .utf8) } ?? String(describing: error)
            done.fulfill()
        }.resume()
        wait(for: [done], timeout: 420)
        XCTAssertEqual(status, 200, "\(step): \(answer)\n\(pastevia.debugDescription)")
        return answer
    }

    @discardableResult
    private func button(_ label: String) -> XCUIElement {
        require(pastevia.webViews.buttons[label].firstMatch)
    }

    private func buttonStarting(_ label: String) -> XCUIElement {
        require(pastevia.webViews.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", label)).firstMatch)
    }

    private func closeKeyboard() {
        let keyboardTip = pastevia.buttons["Continue"].firstMatch
        if keyboardTip.waitForExistence(timeout: 5) {
            keyboardTip.tap()
        }
        require(pastevia.toolbars.buttons["Done"].firstMatch).tap()
        XCTAssertTrue(pastevia.keyboards.firstMatch.waitForNonExistence(timeout: 10), pastevia.debugDescription)
    }

    private func waitUntil(_ element: XCUIElement, _ condition: String) {
        let met = expectation(for: NSPredicate(format: condition), evaluatedWith: element)
        if XCTWaiter().wait(for: [met], timeout: 60) != .completed {
            XCTFail("\(condition)\n\(pastevia.debugDescription)")
        }
    }

    @discardableResult
    private func require(_ element: XCUIElement) -> XCUIElement {
        XCTAssertTrue(element.waitForExistence(timeout: 60), "missing \(element)\n\(pastevia.debugDescription)")
        return element
    }
}
