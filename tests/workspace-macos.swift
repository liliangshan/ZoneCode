import AppKit
import ApplicationServices

// Manual, opt-in verification of a separately launched local ZoneCode.app on an unlocked desktop.
let args = CommandLine.arguments
let fm = FileManager.default
let bundle = URL(fileURLWithPath: fm.currentDirectoryPath).appendingPathComponent("src-tauri/target/release/bundle/macos/ZoneCode.app")
guard args.count == 2, Bundle(url: bundle)?.bundleIdentifier == "dev.zonecode.desktop",
      AXIsProcessTrusted(), CGPreflightScreenCaptureAccess(),
      (CGSessionCopyCurrentDictionary() as? [String: Any])?["CGSSessionScreenIsLocked"] as? Bool != true else {
    print("Requires the local app, an output directory, and an unlocked AX/capture-enabled macOS desktop.")
    exit(2)
}
let output = URL(fileURLWithPath: args[1], isDirectory: true)

/// Read one accessibility attribute from the test app only.
func attribute(_ node: AXUIElement, _ key: String) -> CFTypeRef? {
    var value: CFTypeRef?
    AXUIElementCopyAttributeValue(node, key as CFString, &value)
    return value
}

/// Find an accessible descendant while ignoring unrelated app menus.
func find(_ root: AXUIElement, _ role: String, _ text: String = "") -> AXUIElement? {
    let kind = attribute(root, "AXRole") as? String
    if kind == "AXMenuBar" { return nil }
    if kind == role && (text.isEmpty || ["AXTitle", "AXDescription", "AXValue"].contains(where: {
        (attribute(root, $0) as? String)?.contains(text) == true
    })) { return root }
    for child in attribute(root, "AXChildren") as? [AXUIElement] ?? [] {
        if let result = find(child, role, text) { return result }
    }
    return nil
}

/// Wait until a UI checkpoint is observable instead of assuming a particular dialog animation time.
func until<T>(_ label: String, _ read: () -> T?) throws -> T {
    let end = Date().addingTimeInterval(8)
    repeat {
        if let result = read() { return result }
        RunLoop.current.run(until: Date().addingTimeInterval(0.08))
    } while Date() < end
    throw NSError(domain: "Workspace", code: 1, userInfo: [NSLocalizedDescriptionKey: "Timeout: \(label)"])
}

/// Capture just the test app's main window, never the picker or the rest of the desktop.
func capture(_ pid: pid_t, _ name: String) throws {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
    guard let main = windows?.first(where: { ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 && ($0[kCGWindowName as String] as? String) == "ZoneCode" }),
          let id = main[kCGWindowNumber as String] as? Int else { throw CocoaError(.fileNoSuchFile) }
    let shot = Process()
    shot.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    shot.arguments = ["-x", "-o", "-l", String(id), output.appendingPathComponent(name + ".png").path]
    try shot.run()
    shot.waitUntilExit()
    if shot.terminationStatus != 0 { throw CocoaError(.fileWriteUnknown) }
}

/// Interact only with the fresh app instance and two empty directories under a private temporary root.
func verify() throws {
    let root = fm.temporaryDirectory.appendingPathComponent("zonecode-window-" + UUID().uuidString)
    try fm.createDirectory(at: root, withIntermediateDirectories: false)
    defer { try? fm.removeItem(at: root) }
    try fm.createDirectory(at: output, withIntermediateDirectories: true)
    let config = NSWorkspace.OpenConfiguration()
    config.createsNewApplicationInstance = true
    config.environment = ["HOME": root.path, "TMPDIR": root.path]
    var result: Result<NSRunningApplication, Error>?
    NSWorkspace.shared.openApplication(at: bundle, configuration: config) { app, error in
        if let error { result = .failure(error) }
        else if let app { result = .success(app) }
    }
    let app = try until("launch") { result }.get()
    defer { app.terminate() }
    let pid = app.processIdentifier
    let host = AXUIElementCreateApplication(pid)
    /// Perform one native button action by name.
    func click(_ text: String) throws {
        let button = try until(text) { find(host, "AXButton", text) }
        guard AXUIElementPerformAction(button, kAXPressAction as CFString) == .success else { throw CocoaError(.featureUnsupported) }
    }
    /// Send a shortcut solely to the launched PID, not to the system event stream.
    func key(_ code: CGKeyCode, _ flags: CGEventFlags = []) throws {
        for down in [true, false] {
            guard let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down) else { throw CocoaError(.featureUnsupported) }
            event.flags = flags
            event.postToPid(pid)
        }
    }
    _ = try until("welcome") { find(host, "AXButton", "打开项目") }
    try capture(pid, "welcome")
    print("PASS welcome")
    for parent in ["first", "second"] {
        let path = root.appendingPathComponent(parent + "/website")
        try fm.createDirectory(at: path, withIntermediateDirectories: true)
        try click("打开项目")
        let picker = try until("folder picker") { find(host, "AXSheet") }
        _ = try until("picker controls") { find(picker, "AXButton") }
        try key(5, [.maskCommand, .maskShift])
        let field = try until("go to folder") { () -> AXUIElement? in
            guard let input = find(picker, "AXComboBox") ?? find(picker, "AXTextField"),
                  attribute(input, "AXFocused") as? Bool == true,
                  attribute(input, "AXSubrole") as? String != "AXSearchField" else { return nil }
            return input
        }
        let value = path.path + "/"
        guard AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, value as CFString) == .success,
              attribute(field, "AXValue") as? String == value else { throw CocoaError(.featureUnsupported) }
        try key(36)
        _ = try until("chosen fixture folder") { find(host, "AXPopUpButton", "website") ?? find(host, "AXStaticText", "website") }
        try key(36)
        _ = try until("picker dismissed") { find(host, "AXSheet") == nil ? true : nil }
        _ = try until("selected path") { find(host, "AXStaticText", parent + "/website") }
        _ = try until("shared chat") { find(host, "AXTextArea") }
        print("PASS", parent + "/website", "chat loaded")
    }
    try click("并行任务区")
    _ = try until("parallel") { find(host, "AXStaticText", "在并行任务区中输入任务") }
    try click("折叠 first/website")
    _ = try until("folded") { find(host, "AXButton", "展开 first/website") }
    _ = try until("same area") { find(host, "AXStaticText", "在并行任务区中输入任务") }
    try click("关闭项目工具")
    _ = try until("inspector hidden") { find(host, "AXButton", "切换会话") }
    try capture(pid, "parallel")
    print("PASS parallel, disclosure and inspector")
}

do { try verify() }
catch { print("FAIL", error.localizedDescription); exit(1) }
