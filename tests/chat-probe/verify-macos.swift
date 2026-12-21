import AppKit
import ApplicationServices

// Run manually on macOS using an already-authorized test terminal. Only inspect the probe we launch.
let arguments = CommandLine.arguments
if arguments.count != 3 || !AXIsProcessTrusted() {
    print("Expected an AX-enabled test environment and two arguments: probe.app and screenshot directory.")
    exit(2)
}
let bundle = URL(fileURLWithPath: arguments[1]).standardizedFileURL.resolvingSymlinksInPath()
let output = URL(fileURLWithPath: arguments[2], isDirectory: true)
let probeID = "dev.zonecode.chatprobe"
guard Bundle(url: bundle)?.bundleIdentifier == probeID else {
    print("Not the isolated ZoneCode Chat Probe bundle")
    exit(2)
}

/// Read one accessibility attribute without changing the focused application.
func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(element, name as CFString, &value)
    return value
}

/// Look for one control inside the launched window, never the system-wide accessibility tree.
func find(_ root: AXUIElement, _ role: String, _ label: String) -> AXUIElement? {
    let kind = attribute(root, "AXRole") as? String
    if kind == "AXMenuBar" { return nil }
    if kind == role && (label.isEmpty || ["AXValue", "AXTitle", "AXDescription"].contains(where: {
        (attribute(root, $0) as? String) == label
    })) { return root }
    for child in attribute(root, "AXChildren") as? [AXUIElement] ?? [] {
        if let result = find(child, role, label) { return result }
    }
    return nil
}

/// Wait for an observable state change instead of using a fixed page-load delay.
func waitFor<T>(_ description: String, _ read: () -> T?) throws -> T {
    let deadline = Date().addingTimeInterval(8)
    repeat {
        if let result = read() { return result }
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
    } while Date() < deadline
    throw NSError(domain: "ChatProbe", code: 1, userInfo: [NSLocalizedDescriptionKey: "Timed out: \(description)"])
}

/// Save the probe window only; never fall back to a screenshot of the entire screen.
func capture(_ pid: pid_t, _ name: String) throws {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
    let window = windows?.first { ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 }
    guard let id = window?[kCGWindowNumber as String] as? Int else { throw CocoaError(.fileNoSuchFile) }
    let shot = Process()
    shot.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    shot.arguments = ["-x", "-o", "-l", String(id), output.appendingPathComponent(name + ".png").path]
    try shot.run()
    shot.waitUntilExit()
    if shot.terminationStatus != 0 { throw CocoaError(.fileWriteUnknown) }
}

/// Check actual WebKit controls, including restoration between two updates of the same reply.
func verify(_ app: NSRunningApplication) throws {
    defer { app.terminate() }
    let host = AXUIElementCreateApplication(app.processIdentifier)
    /// Locate an accessible control in the current generation of the chat frame.
    func control(_ role: String, _ label: String) throws -> AXUIElement {
        try waitFor(role + " " + label) { find(host, role, label) }
    }
    /// Activate the button through its native action, without sending keystrokes to other apps.
    func press(_ name: String) throws {
        let button = try control("AXButton", name)
        guard AXUIElementPerformAction(button, kAXPressAction as CFString) == .success else {
            throw CocoaError(.featureUnsupported)
        }
    }
    /// Assert the visible result rather than trusting a successful button action.
    func text(_ name: String) throws {
        _ = try control("AXStaticText", name)
        print("PASS", name)
    }
    try text("View 1 · 0 sent · Ready")
    for n in 2...5 {
        try press("Remount")
        try text("View \(n) · 0 sent · Ready")
    }
    let input = try control("AXTextArea", "")
    let value = "Check the mobile navigation."
    // Setting AXValue alone bypasses WebKit's input handler. Type only into the test PID.
    guard AXUIElementSetAttributeValue(input, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success else {
        throw CocoaError(.featureUnsupported)
    }
    _ = try waitFor("composer focus") { attribute(input, "AXFocused") as? Bool == true ? true : nil }
    for character in value {
        let units = Array(String(character).utf16)
        for down in [true, false] {
            guard let event = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down) else {
                throw CocoaError(.featureUnsupported)
            }
            event.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            event.postToPid(app.processIdentifier)
        }
    }
    _ = try waitFor("typed prompt") { attribute(input, "AXValue") as? String == value ? true : nil }
    _ = try waitFor("Send enabled") { () -> Bool? in
        guard let button = find(host, "AXButton", "Send message"), attribute(button, "AXEnabled") as? Bool == true else { return nil }
        return true
    }
    try press("Send message")
    try text("View 5 · 1 sent · Running run-1")
    try text(value)
    try press("Next patch")
    try text("First fragment.")
    try capture(app.processIdentifier, "first")
    try press("Remount")
    try text("View 6 · 1 sent · Running run-1")
    try text("First fragment.")
    try press("Next patch")
    try text("First fragment. Second fragment.")
    try capture(app.processIdentifier, "second")
    try press("Stop current response")
    try text("View 6 · 1 sent · Stopped run-1")
    try capture(app.processIdentifier, "stopped")
}

do {
    try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
    let config = NSWorkspace.OpenConfiguration()
    config.createsNewApplicationInstance = true
    var started: Result<NSRunningApplication, Error>?
    NSWorkspace.shared.openApplication(at: bundle, configuration: config) { app, error in
        if let error { started = .failure(error) }
        else if let app { started = .success(app) }
    }
    let app = try waitFor("probe launch") { started }.get()
    try verify(app)
} catch {
    print("FAIL", error.localizedDescription)
    exit(1)
}
