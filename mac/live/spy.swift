// Listen-only tap: logs keyDown/flagsChanged with target pid, tag and text (diagnostics only).
import Foundation
import CoreGraphics
setbuf(stdout, nil)
let mask = (1 << CGEventType.keyDown.rawValue) | (1 << CGEventType.flagsChanged.rawValue)
let t0 = Date()
let cb: CGEventTapCallBack = { _, type, ev, _ in
    if type == .keyDown || type == .flagsChanged {
        var len = 0; var buf = [UniChar](repeating: 0, count: 8)
        ev.keyboardGetUnicodeString(maxStringLength: 8, actualStringLength: &len, unicodeString: &buf)
        let s = String(utf16CodeUnits: buf, count: len).unicodeScalars.map { String(format: "%04X", $0.value) }.joined(separator: " ")
        print(String(format: "%7.3f", Date().timeIntervalSince(t0)), type == .keyDown ? "down" : "flag",
              "kc=\(ev.getIntegerValueField(.keyboardEventKeycode))",
              "pid=\(ev.getIntegerValueField(.eventTargetUnixProcessID))",
              "tag=\(String(ev.getIntegerValueField(.eventSourceUserData), radix: 16))",
              "rep=\(ev.getIntegerValueField(.keyboardEventAutorepeat))", "u=[\(s)]")
    }
    return Unmanaged.passUnretained(ev)
}
guard let port = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
                                   eventsOfInterest: CGEventMask(mask), callback: cb, userInfo: nil) else { print("tap failed"); exit(1) }
let src = CFMachPortCreateRunLoopSource(nil, port, 0)
CFRunLoopAddSource(CFRunLoopGetCurrent(), src, .commonModes)
CGEvent.tapEnable(tap: port, enable: true)
DispatchQueue.main.asyncAfter(deadline: .now() + Double(CommandLine.arguments.dropFirst().first ?? "20")!) { exit(0) }
CFRunLoopRun()
