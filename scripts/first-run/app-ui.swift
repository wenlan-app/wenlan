// SPDX-License-Identifier: AGPL-3.0-only
// Uses the installed Wenlan app the way a person does: real clicks and keys, and
// what is on screen read through macOS accessibility. For macos-app.sh.
//
//   app-ui icon                                  click Wenlan's menu bar icon
//   app-ui wait WINDOW SECONDS TEXT [INSIDE]     wait until TEXT is on screen
//   app-ui gone WINDOW SECONDS TEXT [INSIDE]     wait until TEXT is not on screen
//   app-ui click WINDOW SECONDS TEXT [INSIDE]    wait for TEXT, then click it
//   app-ui type TEXT                             type TEXT at the cursor
//   app-ui dump                                  print everything the app shows
//
// WINDOW is `panel` (the small one under the menu bar icon) or `main`, so a page
// title listed in the other window never counts. INSIDE limits the search to the
// element with that label, such as "Page editor".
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

/// The panel is 320 points wide (app/src/tray_panel.rs); the main window opens at 1280.
func windows(_ which: String) -> [AXUIElement] {
    guard which == "panel" || which == "main" else { fail("not a window: \(which)") }
    return (value(app, kAXWindowsAttribute) as? [AXUIElement] ?? []).filter { window in
        guard let box = frame(window) else { return false }
        return (box.width <= 400) == (which == "panel")
    }
}

/// The innermost visible element under `roots` that shows `text`, in any letter case,
/// because the app draws some labels in capitals.
func find(_ text: String, under roots: [AXUIElement]) -> (element: AXUIElement, box: CGRect)? {
    var found: (element: AXUIElement, box: CGRect)?
    for root in roots {
        walk(root) { element, _ in
            if label(element).range(of: text, options: .caseInsensitive) != nil,
                let box = frame(element), box.width > 1, box.height > 1
            {
                found = (element, box)
            }
        }
    }
    return found
}

func search(_ which: String, _ text: String, _ inside: String?) -> (element: AXUIElement, box: CGRect)? {
    guard let inside = inside else { return find(text, under: windows(which)) }
    guard let container = find(inside, under: windows(which)) else { return nil }
    return find(text, under: [container.element])
}

/// Looks every half second until `done`; false when the time is up.
func eventually(_ seconds: Double, _ done: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(seconds)
    repeat {
        if done() { return true }
        usleep(500_000)
    } while Date() < end
    return false
}

func post(_ event: CGEvent?) {
    guard let event = event else { fail("macOS did not create the input event") }
    event.post(tap: .cghidEventTap)
}

func click(_ box: CGRect) {
    let point = CGPoint(x: box.midX, y: box.midY)
    for type in [CGEventType.mouseMoved, .leftMouseDown, .leftMouseUp] {
        post(CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: point, mouseButton: .left))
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
case ("wait", 4), ("wait", 5), ("click", 4), ("click", 5), ("gone", 4), ("gone", 5):
    guard let seconds = Double(arguments[2]) else { fail("not a number of seconds: \(arguments[2])") }
    let (window, text) = (arguments[1], arguments[3])
    let inside = arguments.count == 5 ? arguments[4] : nil
    if command == "gone" {
        // An app that shows no window at all has not moved on.
        guard eventually(seconds, { !windows(window).isEmpty && search(window, text, inside) == nil })
        else { fail("still on screen, or no window, after \(Int(seconds))s: \(text)") }
        break
    }
    var hit: (element: AXUIElement, box: CGRect)?
    guard eventually(seconds, { hit = search(window, text, inside); return hit != nil }), let shown = hit
    else { fail("not in the \(window) window after \(Int(seconds))s: \(text)") }
    print("on screen: \(label(shown.element))")
    if command == "click" { click(shown.box) }
case ("type", 2):
    for character in arguments[1] {
        var units = Array(String(character).utf16)
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
            event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
            post(event)
        }
        usleep(30_000)
    }
case ("dump", 1):
    walk(app) { element, depth in
        let role = value(element, kAXRoleAttribute) as? String ?? "?"
        print(String(repeating: " ", count: depth) + role, String(label(element).prefix(120)), frame(element) ?? .zero)
    }
default:
    fail("usage: see the top of app-ui.swift")
}
