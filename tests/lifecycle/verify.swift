import AppKit
import ApplicationServices

// Only the feature-gated, disposable bundle is eligible. Never target a user's normal window.
let bundle = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
    .appendingPathComponent("src-tauri/target/release/bundle/macos/ZoneCode Lifecycle Probe.app")
let identifier = "dev.zonecode.lifecycleprobe"
let title = "ZoneCode Lifecycle Probe"

/// Wait for an observable transition and fail rather than inferring success from a fixed delay.
func until<T>(_ label: String, _ check: () throws -> T?) throws -> T {
    let deadline = Date().addingTimeInterval(18)
    repeat {
        if let value = try check() { return value }
        RunLoop.current.run(until: Date().addingTimeInterval(0.12))
    } while Date() < deadline
    throw NSError(domain: "Lifecycle", code: 1, userInfo: [NSLocalizedDescriptionKey: "Timeout: \(label)"])
}

/// Read accessibility attributes only within the fresh probe process.
func attr(_ node: AXUIElement, _ key: String) -> CFTypeRef? {
    var result: CFTypeRef?
    AXUIElementCopyAttributeValue(node, key as CFString, &result)
    return result
}

/// Match fixed application controls, not menu coordinates or the user's desktop.
func find(_ node: AXUIElement, _ role: String, _ names: [String] = []) -> AXUIElement? {
    if attr(node, "AXRole") as? String == role && (names.isEmpty || ["AXTitle", "AXDescription", "AXValue"].contains(where: {
        names.contains(attr(node, $0) as? String ?? "")
    })) { return node }
    for child in attr(node, "AXChildren") as? [AXUIElement] ?? [] {
        if let value = find(child, role, names) { return value }
    }
    return nil
}

/// Send a native press to the exact accessible control or report the failed action.
func press(_ node: AXUIElement) throws {
    guard AXUIElementPerformAction(node, kAXPressAction as CFString) == .success else {
        throw CocoaError(.featureUnsupported)
    }
}

/// Return the visible window number for this PID only. A minimized or hidden window is not on screen.
func visible(_ pid: pid_t) -> Int? {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
    return windows?.first(where: {
        ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0 && ($0[kCGWindowName as String] as? String) == title
    })?[kCGWindowNumber as String] as? Int
}

/// Inspect only direct CLI children of the probe, without reading any command lines or environment.
func children(_ pid: pid_t) throws -> [Int32] {
    let query = Process(), pipe = Pipe()
    query.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
    query.arguments = ["-P", String(pid), "claude"]
    query.standardOutput = pipe
    try query.run()
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    query.waitUntilExit()
    guard [0, 1].contains(query.terminationStatus) else { throw CocoaError(.fileReadUnknown) }
    return String(decoding: data, as: UTF8.self).split(separator: "\n").compactMap { Int32($0) }.sorted()
}

/// Verify window dismissal, the real status-bar menu, child ownership and final exit without model requests.
func verify() throws {
    guard Bundle(url: bundle)?.bundleIdentifier == identifier, AXIsProcessTrusted(), CGPreflightScreenCaptureAccess(),
          (CGSessionCopyCurrentDictionary() as? [String: Any])?["CGSSessionScreenIsLocked"] as? Bool != true else {
        throw NSError(domain: "Lifecycle", code: 2, userInfo: [NSLocalizedDescriptionKey: "Requires an isolated probe and an unlocked AX/capture-enabled macOS desktop."])
    }
    let config = NSWorkspace.OpenConfiguration()
    config.createsNewApplicationInstance = true
    let checkSetup = CommandLine.arguments.count == 3 && CommandLine.arguments[1] == "--missing-cli"
    let fresh = CommandLine.arguments.count == 3 && CommandLine.arguments[1] == "--fresh"
    if fresh {
        config.environment = ["ZONECODE_PROBE_FRESH": "1"]
    } else if checkSetup {
        config.environment = ["ZONECODE_PROBE_MISSING_CLI": "1", "PATH": "/usr/bin:/bin"]
    } else {
        let keys = ["ZONECODE_TEST_CLI", "ZONECODE_TEST_NODE_ARCHIVE", "ZONECODE_TEST_NPM_ARCHIVE", "ZONECODE_TEST_CHROMIUM"]
        let fixtures = ProcessInfo.processInfo.environment.filter { keys.contains($0.key) }
        guard fixtures.count == keys.count else {
            throw NSError(domain: "Lifecycle", code: 3, userInfo: [NSLocalizedDescriptionKey: "Provide the four private release fixtures, or use --fresh / --missing-cli."])
        }
        config.environment = fixtures
    }
    var launched: Result<NSRunningApplication, Error>?
    NSWorkspace.shared.openApplication(at: bundle, configuration: config) { app, error in
        if let app { launched = .success(app) } else if let error { launched = .failure(error) }
    }
    let app = try until("launch") { launched }.get()
    guard app.bundleIdentifier == identifier else { throw CocoaError(.featureUnsupported) }
    defer { if !app.isTerminated { app.terminate() } }
    let pid = app.processIdentifier
    let host = AXUIElementCreateApplication(pid)
    let windowID = try until("probe visible") { visible(pid) }
    let main = try until("main window") { find(host, "AXWindow", [title]) }
    if fresh, NSScreen.screens.count == 1, let screen = NSScreen.screens.first {
        // CGWindow bounds include the title bar and use logical screen coordinates, top-left origin.
        let work = screen.visibleFrame
        let expected = CGSize(width: min(1600, screen.frame.width * 0.8, work.width),
                              height: min(1000, screen.frame.height * 0.8, work.height))
        let actual = try until("centered launch frame \(expected)") { () -> CGRect? in
            guard let entry = (CGWindowListCopyWindowInfo(.optionIncludingWindow, CGWindowID(windowID)) as? [[String: Any]])?.first,
                  (entry[kCGWindowOwnerPID as String] as? Int32) == pid,
                  let bounds = entry[kCGWindowBounds as String] as? [String: Any],
                  let rect = CGRect(dictionaryRepresentation: bounds as CFDictionary),
                  abs(rect.width - expected.width) <= 1, abs(rect.height - expected.height) <= 1,
                  abs(rect.midX - work.midX) <= 1, abs(rect.midY - (screen.frame.height - work.midY)) <= 1 else { return nil }
            return rect
        }
        print("Launch frame:", actual, "screen:", screen.frame.size, "scale:", screen.backingScaleFactor)
    }
    if fresh || checkSetup {
        let next = try until("language and region before any inspection") { find(main, "AXButton", ["下一步", "Next"]) }
        _ = try until("setup probe active") { app.isActive ? true : nil }
        let language = try until("custom language selector") {
            find(main, "AXComboBox") ?? find(main, "AXPopUpButton")
        }
        try press(language)
        _ = try until("custom language list") { () -> Bool? in
            guard attr(language, "AXExpanded") as? Bool == true,
                  find(main, "AXList") != nil || find(main, "AXListBox") != nil else { return nil }
            return true
        }
        print("WKWebView: custom language list expanded")
        func escapeSetup(_ stage: String) throws {
            _ = try until("active window before Escape: \(stage)") { app.isActive && visible(pid) == windowID ? true : nil }
            for down in [true, false] {
                guard app.isActive, let event = CGEvent(keyboardEventSource: nil, virtualKey: 53, keyDown: down) else {
                    throw NSError(domain: "Lifecycle", code: 4, userInfo: [NSLocalizedDescriptionKey: "Lost probe focus: \(stage)"])
                }
                event.postToPid(pid)
            }
        }
        try escapeSetup("language")
        _ = try until("language list dismissed") { attr(language, "AXExpanded") as? Bool == false ? true : nil }
        try press(next)
        let install = ["下载安装", "Download and install"]
        // The label may change before the pending inspection releases the busy state.
        _ = try until("one enabled installation action") { () -> AXUIElement? in
            guard let button = find(main, "AXButton", install), attr(button, "AXEnabled") as? Bool == true else { return nil }
            return button
        }
        guard try children(pid).isEmpty,
              find(main, "AXButton", ["稍后再说", "Not now", "下一步", "Next", "下载 npx", "Download npx"]) == nil else {
            throw NSError(domain: "Lifecycle", code: 5, userInfo: [NSLocalizedDescriptionKey: "Unexpected CLI or setup action before installation"])
        }
        try escapeSetup("installation")
        try press(try until("check again after Escape") { find(main, "AXButton", ["重新检测", "Check again"]) })
        _ = try until("manual download still required") { () -> AXUIElement? in
            guard let button = find(main, "AXButton", install), attr(button, "AXEnabled") as? Bool == true else {return nil}
            return button
        }
        let capture = Process()
        capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", String(windowID), CommandLine.arguments[2]]
        try capture.run(); capture.waitUntilExit()
        guard capture.terminationStatus == 0, try children(pid).isEmpty else { throw CocoaError(.featureUnsupported) }
        print("WKWebView: \(fresh ? "empty" : "existing projects") -> language and region -> one install action for required tools; no skip, Escape blocked, recheck OK; CLI children=0")
        return
    }
    let project = try until("Alpha in sidebar") { find(main, "AXButton", ["Alpha"]) }
    try press(project)
    let initial = try until("four CLI children") { () throws -> [Int32]? in
        let current = try children(pid)
        return current.count == 4 ? current : nil
    }
    /// WebKit can merge status text into the parent area's accessible label.
    func idleCount(_ node: AXUIElement) -> Int {
        let idle = ["空闲", "Idle", "閒置", "待機中", "대기 중", "Inactif", "Bereit"]
        if attr(node, "AXRole") as? String == "AXButton" && ["AXTitle", "AXDescription", "AXValue"].contains(where: { key in
            let label = attr(node, key) as? String ?? ""
            return idle.contains(where: { label.hasSuffix($0) })
        }) { return 1 }
        return (attr(node, "AXChildren") as? [AXUIElement] ?? []).reduce(0) { $0 + idleCount($1) }
    }
    _ = try until("all four areas idle") { idleCount(main) == 4 ? true : nil }
    print("ready pid=\(pid) window=\(windowID) cli=\(initial)")
    if CommandLine.arguments.count == 3 && CommandLine.arguments[1] == "--image-tools" {
        let image = try until("Image shortcut") { find(main, "AXButton", ["图片生成 · 未配置", "Image generation · Not configured"]) }
        try press(image)
        let save = try until("Image configuration loaded") { () -> AXUIElement? in
            guard let button = find(main, "AXButton", ["保存配置", "Save configuration"]), attr(button, "AXEnabled") as? Bool == true else { return nil }
            return button
        }
        let custom = try until("Independent image connection") { find(main, "AXRadioButton", ["独立配置", "Independent connection"]) }
        try press(custom)
        _ = try until("Custom image URL") { find(main, "AXTextField", ["Base URL"]) }
        let capture = Process()
        capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", String(windowID), CommandLine.arguments[2]]
        try capture.run(); capture.waitUntilExit()
        guard capture.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
        // The fixture starts disabled; this save writes only to its ephemeral profile.
        try press(save)
        _ = try until("Image configuration saved") { find(main, "AXButton", ["保存配置", "Save configuration"]) == nil ? true : nil }
        try press(try until("Reopen Image") { find(main, "AXButton", ["图片生成 · 未配置", "Image generation · Not configured"]) })
        _ = try until("Custom connection retained") { find(main, "AXTextField", ["Base URL"]) }
        try press(try until("Cancel image configuration") { find(main, "AXButton", ["取消", "Cancel"]) })
        _ = try until("Original draft") { find(main, "AXTextArea", ["Window ownership check"]) }
        guard try children(pid) == initial else { throw CocoaError(.featureUnsupported) }
        print("WKWebView: independent image configuration saved and reopened; draft and four CLI processes retained; no generation request")
        return
    }
    if CommandLine.arguments.count == 3 && ["--settings", "--about"].contains(CommandLine.arguments[1]) {
        let draft = try until("draft") { find(main, "AXTextArea", ["Window ownership check"]) }
        guard AXUIElementSetAttributeValue(draft, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success else {
            throw CocoaError(.featureUnsupported)
        }
        _ = try until("composer focus") { attr(draft, "AXFocused") as? Bool == true ? true : nil }
        for down in [true, false] {
            guard app.isActive, !app.isTerminated,
                  let event = CGEvent(keyboardEventSource: nil, virtualKey: 43, keyDown: down) else { throw CocoaError(.featureUnsupported) }
            event.flags = .maskCommand
            event.postToPid(pid)
        }
        if CommandLine.arguments[1] == "--about" {
            // Exercise the local version APIs, without opening external links or requesting an update.
            try press(try until("About") { find(main, "AXButton", ["关于", "About"]) })
            try press(try until("runtime version") { find(main, "AXButton", ["检查运行环境", "Check runtime"]) })
            struct Manifest: Decodable { let version: String }
            let manifest = try JSONDecoder().decode(Manifest.self, from: Data(contentsOf: URL(fileURLWithPath: "package.json")))
            _ = try until("native app and Tauri versions") { find(main, "AXStaticText", ["ZoneCode \(manifest.version) · Tauri 2.13.1"]) }
            _ = try until("update action") { find(main, "AXButton", ["检查更新", "Check for updates"]) }
            _ = try until("release page action") { find(main, "AXButton", ["下载安装", "Download and install"]) }
            let shot = Process()
            shot.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
            shot.arguments = ["-x", "-o", "-l", String(windowID), CommandLine.arguments[2]]
            try shot.run(); shot.waitUntilExit()
            guard shot.terminationStatus == 0, try children(pid) == initial else { throw CocoaError(.featureUnsupported) }
            print("About: native runtime version read, four children retained, no release request")
            return
        }
        let logs = try until("Cmd+, opens settings") { find(main, "AXButton", ["数据与日志", "Data and logs"]) }
        try press(logs)
        let clear = try until("log controls") { find(main, "AXButton", ["清理日志", "Clear logs"]) }
        guard attr(clear, "AXEnabled") as? Bool == true else { throw CocoaError(.featureUnsupported) }
        let shot = Process()
        shot.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        shot.arguments = ["-x", "-o", "-l", String(windowID), CommandLine.arguments[2]]
        try shot.run(); shot.waitUntilExit()
        guard shot.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
        try press(clear)
        try press(try until("confirm clear") { find(main, "AXButton", ["确认清理", "Confirm clear"]) })
        _ = try until("log cleared") { find(main, "AXStaticText", ["日志已清理，聊天记录已保留。", "Logs cleared. Chat history kept."]) }
        try press(try until("close settings") { find(main, "AXButton", ["关闭设置", "Close settings"]) })
        _ = try until("same draft after clear") { find(main, "AXTextArea", ["Window ownership check"]) }
        guard try children(pid) == initial else { throw CocoaError(.featureUnsupported) }
        print("settings via Cmd+,; native log read + confirmed clear; original draft and four children retained")
        return
    }
    /// Test only an already active Chinese input method. Never switch the user's input source,
    /// inject Unicode text, read the clipboard or press a key capable of submitting a task.
    if CommandLine.arguments.contains("--ime-only") {
        let input = try until("seed draft") { find(main, "AXTextArea", ["Window ownership check"]) }
        guard AXUIElementSetAttributeValue(input, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success else {
            throw CocoaError(.featureUnsupported)
        }
        _ = try until("composer focus") { attr(input, "AXFocused") as? Bool == true ? true : nil }
        func key(_ code: CGKeyCode) throws {
            guard !app.isTerminated, app.isActive, attr(input, "AXFocused") as? Bool == true,
                  (CGSessionCopyCurrentDictionary() as? [String: Any])?["CGSSessionScreenIsLocked"] as? Bool != true else {
                throw CocoaError(.featureUnsupported)
            }
            for down in [true, false] {
                guard let event = CGEvent(keyboardEventSource: nil, virtualKey: code, keyDown: down) else {
                    throw CocoaError(.featureUnsupported)
                }
                event.flags = []
                event.postToPid(pid)
            }
            RunLoop.current.run(until: Date().addingTimeInterval(0.12))
        }
        try key(124) // right arrow: collapse any selection
        try key(0)   // physical A, not a pre-composed character
        try key(49)  // accept the candidate with space
        _ = try until("Chinese character inserted and draft retained") { () -> Bool? in
            guard let value = attr(input, "AXValue") as? String,
                  value.unicodeScalars.contains(where: { (0x4e00...0x9fff).contains($0.value) }),
                  value.filter({ $0.isASCII }) == "Window ownership check" else { return nil }
            return true
        }
        guard try children(pid) == initial, idleCount(main) == 4 else { throw CocoaError(.featureUnsupported) }
        print("IME: candidate committed with Space; original draft retained; four areas idle")
        return
    }
    /// Cancel the actual native sheet, never accepting a path or recording the sheet contents.
    func checkPicker() throws {
        let draft = try until("seed draft") { find(main, "AXTextArea", ["Window ownership check"]) }
        let open = try until("open project") { find(main, "AXButton", ["打开项目", "Open project"]) }
        try press(open)
        let sheet = try until("folder sheet") { find(host, "AXSheet") }
        // Do not inspect, capture or choose any path shown by the user's system picker.
        print("folder sheet presented")
        // Send Escape to the probe only; NSOpenPanel does not always expose AXCancelButton.
        for down in [true, false] {
            guard attr(sheet, "AXRole") as? String == "AXSheet" || !down,
                  !app.isTerminated,
                  let escape = CGEvent(keyboardEventSource: nil, virtualKey: 53, keyDown: down) else {
                throw CocoaError(.featureUnsupported)
            }
            escape.postToPid(pid)
        }
        _ = try until("dismiss picker") { find(host, "AXSheet") == nil ? true : nil }
        guard attr(draft, "AXValue") as? String == "Window ownership check", try children(pid) == initial else {
            throw CocoaError(.featureUnsupported)
        }
        print("folder sheet cancelled; original draft and four CLI children retained")
    }
    if CommandLine.arguments.contains("--picker-only") {
        try checkPicker()
        return // The normal cleanup is not a test of the tray's Quit command.
    }
    guard let close = attr(main, "AXCloseButton") else { throw CocoaError(.featureUnsupported) }
    try press(close as! AXUIElement)
    _ = try until("window hidden") { visible(pid) == nil ? true : nil }
    guard !app.isTerminated, try children(pid) == initial else { throw CocoaError(.featureUnsupported) }
    print("hidden cli=\(initial)")
    /// Match a live menu item, not merely another window owned by the same process.
    func click(_ control: AXUIElement) throws {
        let center = try until("visible control belonging to the probe") { () -> CGPoint? in
            var origin = CGPoint.zero, size = CGSize.zero
            guard let point = attr(control, "AXPosition"), let extent = attr(control, "AXSize"),
                  AXValueGetValue(point as! AXValue, .cgPoint, &origin), AXValueGetValue(extent as! AXValue, .cgSize, &size),
                  size.width > 0, size.height > 0 else { return nil }
            let center = CGPoint(x: origin.x + size.width / 2, y: origin.y + size.height / 2)
            var hit: AXUIElement?, owner: pid_t = 0
            guard AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(center.x), Float(center.y), &hit) == .success,
                  let hit, AXUIElementGetPid(hit, &owner) == .success, owner == pid, !app.isTerminated,
                  CFEqual(hit, control) || attr(hit, "AXParent").map({ CFEqual($0, control) }) == true,
                  (CGSessionCopyCurrentDictionary() as? [String: Any])?["CGSSessionScreenIsLocked"] as? Bool != true else { return nil }
            return center
        }
        for type in [CGEventType.leftMouseDown, .leftMouseUp] {
            guard let event = CGEvent(mouseEventSource: nil, mouseType: type, mouseCursorPosition: center, mouseButton: .left) else { throw CocoaError(.featureUnsupported) }
            event.setIntegerValueField(.mouseEventClickState, value: 1)
            event.post(tap: .cghidEventTap)
            // Give the status bar a run-loop turn between down and up, including menu tracking.
            RunLoop.current.run(until: Date().addingTimeInterval(0.08))
        }
    }
    /// Click the native item so AppKit finishes tracking before dispatching its quit action.
    func menu(_ labels: [String]) throws {
        let bar = try until("status menu") { attr(host, "AXExtrasMenuBar") } as! AXUIElement
        let extra = try until("status item") { find(bar, "AXMenuBarItem") }
        try click(extra)
        // A previous menu can remain in the AX tree briefly after dismissal. Ignore its stale frame.
        let item = try until(labels[0]) { () -> AXUIElement? in
            guard let command = find(bar, "AXMenuItem", labels), let extent = attr(command, "AXSize") else { return nil }
            var size = CGSize.zero
            return AXValueGetValue(extent as! AXValue, .cgSize, &size) && size.width > 0 && size.height > 0 ? command : nil
        }
        try click(item)
    }
    try menu(["显示主窗口", "Show main window", "顯示主視窗", "メインウィンドウを表示", "기본 창 표시", "Afficher la fenêtre principale", "Hauptfenster anzeigen"])
    _ = try until("same window shown") { visible(pid) == windowID ? true : nil }
    guard try children(pid) == initial, attr(project, "AXRole") as? String == "AXButton" else { throw CocoaError(.featureUnsupported) }
    print("shown window=\(windowID) cli=\(initial)")
    if CommandLine.arguments.count == 2 {
        let capture = Process()
        capture.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l", String(windowID), CommandLine.arguments[1]]
        try capture.run()
        capture.waitUntilExit()
        guard capture.terminationStatus == 0 else { throw CocoaError(.fileWriteUnknown) }
    }
    try menu(["退出 ZoneCode", "Quit ZoneCode", "結束 ZoneCode", "ZoneCode を終了", "ZoneCode 종료", "Quitter ZoneCode", "ZoneCode beenden"])
    _ = try until("application exit and original children reaped") {
        app.isTerminated && initial.allSatisfy({ kill($0, 0) == -1 && errno == ESRCH }) ? true : nil
    }
    print("quit pid and all four children gone")
}

do { try verify() } catch { print("FAIL", error.localizedDescription); exit(1) }
