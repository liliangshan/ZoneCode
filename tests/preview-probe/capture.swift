import AppKit

/// Return the single on-screen test window owned by the runner's child, never the desktop.
func visibleWindow(for pid: pid_t) throws -> Int {
    guard let app = NSRunningApplication(processIdentifier: pid),
          app.bundleIdentifier == "dev.zonecode.previewprobe",
          let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
        throw CocoaError(.fileReadNoPermission)
    }
    let matches = windows.filter {
        ($0[kCGWindowOwnerPID as String] as? Int32) == pid && ($0[kCGWindowLayer as String] as? Int) == 0
    }
    guard matches.count == 1, let number = matches.first?[kCGWindowNumber as String] as? Int else {
        throw CocoaError(.fileNoSuchFile)
    }
    return number
}

/// Capture only the specified visible probe window. A failed capture must fail the checkpoint.
func capture(_ pid: pid_t, _ destination: String) throws {
    let number = try visibleWindow(for: pid)
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    process.arguments = ["-x", "-o", "-l", String(number), destination]
    try process.run()
    process.waitUntilExit()
    guard process.terminationStatus == 0, try visibleWindow(for: pid) == number else {
        throw CocoaError(.fileWriteUnknown)
    }
    print(number)
}

let args = CommandLine.arguments
guard args.count == 3, let pid = Int32(args[1]), pid > 0 else { exit(2) }
do {
    try capture(pid, args[2])
} catch {
    print("Visible window capture failed: \(error.localizedDescription)")
    exit(1)
}
