// SPDX-License-Identifier: AGPL-3.0-only
// Uses the installed Wenlan app the way a person does: real clicks and keys, and
// what is on screen read through macOS accessibility. For macos-app.sh.
//
//   app-ui icon                  click Wenlan's menu bar icon
//   app-ui wait SECONDS TEXT     wait until TEXT is on screen
//   app-ui click SECONDS TEXT    wait for TEXT, then click it
//   app-ui type TEXT             type TEXT at the cursor
//   app-ui windows               list the app's windows
//   app-ui dump                  print everything the app shows
//
// Needs the Accessibility permission, which GitHub's macOS machines give their shell.
import AppKit
import ApplicationServices

func fail(_ message: String) -> Never {
    print(message)
    exit(1)
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard let command = arguments.first else { fail("usage: see the top of app-ui.swift") }
guard AXIsProcessTrusted() else { fail("no Accessibility permission for this process") }
guard let running = NSRunningApplication.runningApplications(withBundleIdentifier: "com.wenlan.desktop").first
else { fail("Wenlan is not running") }
let app = AXUIElementCreateApplication(running.processIdentifier)
// WebKit builds its accessibility tree once something asks for it.
AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)

func value(_ element: AXUIElement, _ name: String) -> AnyObject? {
    var result: AnyObject?
    return AXUIElementCopyAttributeValue(element, name as CFString, &result) == .success ? result : nil
}

func frame(_ element: AXUIElement) -> CGRect? {
    guard let position = value(element, kAXPositionAttribute), let size = value(element, kAXSizeAttribute)
    else { return nil }
    var origin = CGPoint.zero
    var extent = CGSize.zero
    AXValueGetValue(position as! AXValue, .cgPoint, &origin)
    AXValueGetValue(size as! AXValue, .cgSize, &extent)
    return CGRect(origin: origin, size: extent)
}

func label(_ element: AXUIElement) -> String {
    [kAXTitleAttribute, kAXDescriptionAttribute, kAXValueAttribute]
        .compactMap { value(element, $0) as? String }.filter { !$0.isEmpty }.joined(separator: " | ")
}

/// Every element under `element`, outermost first.
func walk(_ element: AXUIElement, _ depth: Int = 0, _ visit: (AXUIElement, Int) -> Void) {
    guard depth < 60 else { return }
    visit(element, depth)
    for child in value(element, kAXChildrenAttribute) as? [AXUIElement] ?? [] { walk(child, depth + 1, visit) }
}

/// The innermost visible element that shows `text`.
func find(_ text: String) -> AXUIElement? {
    var found: AXUIElement?
    for window in value(app, kAXWindowsAttribute) as? [AXUIElement] ?? [] {
        walk(window) { element, _ in
            if label(element).contains(text), let box = frame(element), box.width > 1, box.height > 1 {
                found = element
            }
        }
    }
    return found
}

func waitFor(_ text: String, _ seconds: Double) -> AXUIElement {
    let end = Date().addingTimeInterval(seconds)
    repeat {
        if let element = find(text) { return element }
        usleep(500_000)
    } while Date() < end
    fail("not on screen after \(Int(seconds))s: \(text)")
}

func click(_ box: CGRect) {
    let point = CGPoint(x: box.midX, y: box.midY)
    for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
        CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left)?
            .post(tap: .cghidEventTap)
        usleep(120_000)
    }
    print("clicked at \(Int(point.x)),\(Int(point.y))")
}

switch (command, arguments.count) {
case ("icon", 1):
    guard let bar = value(app, "AXExtrasMenuBar"),
        let icon = (value(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement])?.first,
        let box = frame(icon)
    else { fail("Wenlan has no menu bar icon") }
    click(box)
case ("wait", 3), ("click", 3):
    guard let seconds = Double(arguments[1]) else { fail("not a number of seconds: \(arguments[1])") }
    let element = waitFor(arguments[2], seconds)
    print("on screen: \(label(element))")
    if command == "click" { click(frame(element)!) }
case ("type", 2):
    for character in arguments[1] {
        var units = Array(String(character).utf16)
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
            event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
            event?.post(tap: .cghidEventTap)
        }
        usleep(30_000)
    }
case ("windows", 1):
    for window in value(app, kAXWindowsAttribute) as? [AXUIElement] ?? [] {
        print(label(window), frame(window) ?? .zero)
    }
case ("dump", 1):
    walk(app) { element, depth in
        let role = value(element, kAXRoleAttribute) as? String ?? "?"
        print(String(repeating: " ", count: depth) + role, String(label(element).prefix(120)))
    }
default:
    fail("usage: see the top of app-ui.swift")
}
