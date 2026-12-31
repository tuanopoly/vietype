// phase2 test driver: posts US/ABC key events at kCGHIDEventTap (no vietype tag)
// and reads text back through the Accessibility API. No AppleScript.
//
//   drv front                         frontmost app + focused element (JSON)
//   drv read                          focused element value/selection (JSON)
//   drv type [opts] "<script>"        type a script, then wait for the text to settle
//       --pace human|fast             40-70 ms/key (default) or ~10 ms/key
//       --expect-bundle ID            abort if another app is frontmost
//       --clear cmda|ctrlu|cmdl|none  clear the field first
//       --after "<script>"            keys sent after the read (e.g. {esc}{esc})
//       --term                        Terminal: report only the text after the prompt
//   drv focusid <pid> <domid>         focus a web element by its DOM id (AX)
//   drv readid <pid> <domid>          text of a web element by DOM id
//   drv manual <pid>                  AXManualAccessibility=true (Chrome)
//   drv menu <pid> <Menu> <Item>      press a menu item via AX
//   drv windows <pid>                 list window titles
//   drv caps on|off|state             set Caps Lock (IOHIDSetModifierLockState)
//   drv key [--expect-bundle ID] "<script>"   post keys only (no clear, no read)
//   drv raise <pid> <title>           bring the window whose title contains <title> to the front
//   drv closewin <pid> <title>        raise it, check it is the focused window, Cmd+W, wait until gone
//   type also takes --norm cap|rstrip (match the expected text after that
//   normalization) and reports click_caret: the caret after the last {click:N}.
//
// Script tokens: plain text; {bs} {esc} {left} {right} {up} {down} {tab}
// {flip} (double-tap Shift) {toggle} (Ctrl+Shift alone) {click:N} (click before
// char N of the focused element) {cmd+x} {ctrl+x} {capslock} (press Caps Lock key)
// {hold:a:MS} (hold a key: 1 key-down, then floor((MS-375)/60) autorepeats) {wait:MS}

import Foundation
import CoreGraphics
import ApplicationServices
import AppKit
import IOKit
import IOKit.hid

setbuf(stdout, nil)

// ---------- keymap (US / ABC) ----------
let base: [Character: CGKeyCode] = [
    "a":0,"s":1,"d":2,"f":3,"h":4,"g":5,"z":6,"x":7,"c":8,"v":9,"b":11,"q":12,"w":13,"e":14,"r":15,
    "y":16,"t":17,"1":18,"2":19,"3":20,"4":21,"6":22,"5":23,"=":24,"9":25,"7":26,"-":27,"8":28,"0":29,
    "]":30,"o":31,"u":32,"[":33,"i":34,"p":35,"l":37,"j":38,"'":39,"k":40,";":41,"\\":42,",":43,"/":44,
    "n":45,"m":46,".":47,"`":50," ":49,
]
let shifted: [Character: Character] = [
    "!":"1","@":"2","#":"3","$":"4","%":"5","^":"6","&":"7","*":"8","(":"9",")":"0","_":"-","+":"=",
    "{":"[","}":"]","|":"\\",":":";","\"":"'","<":",",">":".","?":"/","~":"`",
]
let named: [String: CGKeyCode] = ["bs":51,"esc":53,"left":123,"right":124,"down":125,"up":126,"tab":48]
let KC_SHIFT: CGKeyCode = 56, KC_CMD: CGKeyCode = 55, KC_CTRL: CGKeyCode = 59, KC_CAPS: CGKeyCode = 57

let src = CGEventSource(stateID: .hidSystemState)!
src.userData = 0
var capsOn = false

func now() -> Double { Date().timeIntervalSince1970 * 1000 }
func msleep(_ ms: Double) { if ms > 0 { usleep(useconds_t(ms * 1000)) } }

var paceFast = false
var burst = false
var fixedGap: Double = 0
func gap() -> Double { burst ? fixedGap : (paceFast ? 10 : Double.random(in: 40...70)) }
var fixedHold: Double = 0
func hold() -> Double { burst ? fixedHold : (paceFast ? 3 : Double.random(in: 12...22)) }

func flagsWith(_ f: CGEventFlags) -> CGEventFlags {
    var x = f
    if capsOn { x.insert(.maskAlphaShift) }
    x.insert(.maskNonCoalesced)
    return x
}

func post(_ kc: CGKeyCode, down: Bool, flags: CGEventFlags, autorepeat: Bool = false) {
    guard let ev = CGEvent(keyboardEventSource: src, virtualKey: kc, keyDown: down) else { return }
    ev.flags = flagsWith(flags)
    if autorepeat { ev.setIntegerValueField(.keyboardEventAutorepeat, value: 1) }
    ev.post(tap: .cghidEventTap)
}

func modDown(_ kc: CGKeyCode, _ held: inout CGEventFlags, _ f: CGEventFlags) {
    held.insert(f); post(kc, down: true, flags: held); msleep(paceFast ? 2 : 8)
}
func modUp(_ kc: CGKeyCode, _ held: inout CGEventFlags, _ f: CGEventFlags) {
    held.remove(f); post(kc, down: false, flags: held); msleep(paceFast ? 2 : 8)
}

func tapKey(_ kc: CGKeyCode, flags: CGEventFlags) {
    post(kc, down: true, flags: flags); msleep(hold())
    post(kc, down: false, flags: flags); msleep(max(0, gap() - hold()))
}

func typeChar(_ c: Character) {
    let lower = Character(c.lowercased())
    if let kc = base[c] { tapKey(kc, flags: []); return }
    var held: CGEventFlags = []
    var kc: CGKeyCode? = nil
    if c.isUppercase, let k = base[lower] { kc = k }
    else if let b = shifted[c], let k = base[b] { kc = k }
    guard let k = kc else { fputs("no key for \(c)\n", stderr); exit(3) }
    if capsOn && c.isLetter { tapKey(k, flags: []); return } // Caps Lock gives the capital
    modDown(KC_SHIFT, &held, .maskShift)
    post(k, down: true, flags: held); msleep(hold())
    post(k, down: false, flags: held); msleep(paceFast ? 2 : 10)
    modUp(KC_SHIFT, &held, .maskShift)
    msleep(max(0, gap() - hold() - 20))
}

func combo(_ spec: String) {
    // cmd+z, ctrl+u, cmd+shift+z
    let parts = spec.split(separator: "+").map(String.init)
    var held: CGEventFlags = []
    var mods: [(CGKeyCode, CGEventFlags)] = []
    for p in parts.dropLast() {
        switch p {
        case "cmd": mods.append((KC_CMD, .maskCommand))
        case "ctrl": mods.append((KC_CTRL, .maskControl))
        case "shift": mods.append((KC_SHIFT, .maskShift))
        case "opt": mods.append((58, .maskAlternate))
        default: fputs("bad combo \(spec)\n", stderr); exit(3)
        }
    }
    let key = parts.last!
    let kc: CGKeyCode = named[key] ?? base[Character(key)]!
    for (k, f) in mods { modDown(k, &held, f) }
    post(kc, down: true, flags: held); msleep(hold())
    post(kc, down: false, flags: held); msleep(10)
    for (k, f) in mods.reversed() { modUp(k, &held, f) }
    msleep(gap())
}

func flip() {
    var held: CGEventFlags = []
    modDown(KC_SHIFT, &held, .maskShift); msleep(50)
    modUp(KC_SHIFT, &held, .maskShift); msleep(70)
    modDown(KC_SHIFT, &held, .maskShift); msleep(50)
    modUp(KC_SHIFT, &held, .maskShift); msleep(gap())
}

func toggle() {
    var held: CGEventFlags = []
    modDown(KC_CTRL, &held, .maskControl); msleep(40)
    modDown(KC_SHIFT, &held, .maskShift); msleep(60)
    modUp(KC_SHIFT, &held, .maskShift); msleep(30)
    modUp(KC_CTRL, &held, .maskControl); msleep(gap())
}

func pressCapsKey() {
    // A synthetic Caps Lock key does not latch the HID state, so set the lock
    // state too, then post the flagsChanged the tap would see.
    capsOn.toggle()
    setCaps(capsOn)
    msleep(80)
    post(KC_CAPS, down: true, flags: [])
    msleep(20)
    post(KC_CAPS, down: false, flags: [])
    msleep(gap())
}

func holdKey(_ c: Character, _ ms: Double) {
    guard let kc = base[c] else { exit(3) }
    // A fixed count, so apps that insert repeats (Terminal) give the same
    // text on every run.
    let reps = max(0, Int((ms - 375) / 60))
    post(kc, down: true, flags: [])
    msleep(375) // InitialKeyRepeat default
    for _ in 0..<reps {
        post(kc, down: true, flags: [], autorepeat: true)
        msleep(60) // KeyRepeat approx
    }
    post(kc, down: false, flags: [])
    fputs("hold \(c): 1 + \(reps) autorepeat key-downs\n", stderr)
    msleep(gap())
}

// ---------- AX ----------
func ax(_ e: AXUIElement, _ a: String) -> CFTypeRef? {
    var v: CFTypeRef?
    return AXUIElementCopyAttributeValue(e, a as CFString, &v) == .success ? v : nil
}
func axStr(_ e: AXUIElement, _ a: String) -> String? { ax(e, a) as? String }
func focusedApp() -> (pid_t, String)? {
    // The system-wide AX element cannot answer while T3 Code is frontmost
    // (-25204), so ask the workspace, pumping the run loop for fresh state.
    RunLoop.current.run(until: Date())
    guard let app = NSWorkspace.shared.frontmostApplication else { return nil }
    return (app.processIdentifier, app.bundleIdentifier ?? "?")
}
func focusedEl() -> AXUIElement? {
    guard let (pid, _) = focusedApp() else { return nil }
    let a = AXUIElementCreateApplication(pid)
    AXUIElementSetMessagingTimeout(a, 2.0)
    guard let f = ax(a, kAXFocusedUIElementAttribute) else { return nil }
    return (f as! AXUIElement)
}
func selRange(_ e: AXUIElement) -> CFRange? {
    guard let v = ax(e, kAXSelectedTextRangeAttribute) else { return nil }
    var r = CFRange()
    return AXValueGetValue(v as! AXValue, .cfRange, &r) ? r : nil
}
func valueOf(_ e: AXUIElement) -> String? { axStr(e, kAXValueAttribute) }

func jsonStr(_ s: String?) -> String {
    guard let s = s else { return "null" }
    let d = try! JSONSerialization.data(withJSONObject: [s], options: [])
    let a = String(data: d, encoding: .utf8)!
    return String(a.dropFirst().dropLast())
}

func describeFocused() -> String {
    let fa = focusedApp()
    guard let e = focusedEl() else { return "{\"bundle\":\(jsonStr(fa?.1)),\"focused\":null}" }
    let r = selRange(e)
    return "{\"bundle\":\(jsonStr(fa?.1)),\"pid\":\(fa?.0 ?? 0),\"role\":\(jsonStr(axStr(e, kAXRoleAttribute))),\"subrole\":\(jsonStr(axStr(e, kAXSubroleAttribute))),\"domid\":\(jsonStr(axStr(e, "AXDOMIdentifier"))),\"value\":\(jsonStr(valueOf(e))),\"sel\":[\(r?.location ?? -1),\(r?.length ?? -1)]}"
}

func findBy(_ root: AXUIElement, depth: Int = 0, _ pred: (AXUIElement) -> Bool) -> AXUIElement? {
    if depth > 40 { return nil }
    if pred(root) { return root }
    guard let kids = ax(root, kAXChildrenAttribute) as? [AXUIElement] else { return nil }
    for k in kids { if let f = findBy(k, depth: depth + 1, pred) { return f } }
    return nil
}
func allText(_ e: AXUIElement, depth: Int = 0) -> String {
    if depth > 20 { return "" }
    var s = ""
    if let v = valueOf(e) { s += v }
    if let kids = ax(e, kAXChildrenAttribute) as? [AXUIElement] { for k in kids { s += allText(k, depth: depth + 1) } }
    return s
}
func appEl(_ pid: pid_t) -> AXUIElement {
    let a = AXUIElementCreateApplication(pid); AXUIElementSetMessagingTimeout(a, 3.0); return a
}
func webEl(_ pid: pid_t, _ id: String) -> AXUIElement? {
    let a = appEl(pid)
    let wins = (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? []
    for w in wins { if let f = findBy(w, { axStr($0, "AXDOMIdentifier") == id }) { return f } }
    return nil
}

func clickAt(_ p: CGPoint) {
    for t in [CGEventType.leftMouseDown, .leftMouseUp] {
        let ev = CGEvent(mouseEventSource: src, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!
        ev.setIntegerValueField(.mouseEventClickState, value: 1)
        ev.post(tap: .cghidEventTap)
        msleep(40)
    }
    msleep(gap())
}
func clickOffset(_ n: Int) {
    guard let e = focusedEl() else { fputs("click: no focus\n", stderr); exit(4) }
    guard let frameValue = ax(e, "AXFrame") else { fputs("click: no frame\n", stderr); exit(4) }
    var frame = CGRect.zero
    AXValueGetValue(frameValue as! AXValue, .cgRect, &frame)
    let fixture = ["vs-ta", "vs-txt"].contains(axStr(e, "AXDOMIdentifier") ?? "")
    let atEnd = fixture && valueOf(e)?.utf16.count == n
    var r = CFRange(location: n, length: atEnd ? 0 : 1)
    let rv = AXValueCreate(.cfRange, &r)!
    var out: CFTypeRef?
    var rect = CGRect.zero
    if AXUIElementCopyParameterizedAttributeValue(e, kAXBoundsForRangeParameterizedAttribute as CFString, rv, &out) == .success, let out = out {
        AXValueGetValue(out as! AXValue, .cgRect, &rect)
    }
    // Left edge of char n puts the caret before it.
    var point = CGPoint(x: rect.minX + 1, y: rect.midY)
    if atEnd {
        point = CGPoint(x: frame.midX, y: frame.minY + 12)
    } else if (rect.isEmpty || !frame.contains(point)) && fixture, let font = NSFont(name: "Menlo", size: 16) {
        // Chrome can return an empty rectangle at the page origin. Only the
        // two single-line test strings in run.py have this known font and inset.
        let width = ("a" as NSString).size(withAttributes: [.font: font]).width
        point = CGPoint(x: frame.minX + 3 + CGFloat(n) * width, y: frame.minY + 12)
    } else if rect.isEmpty {
        fputs("click: no bounds for range\n", stderr); exit(4)
    }
    guardFront()
    guard frame.contains(point), focusedEl() == e else {
        fputs("ABORT: mouse target outside focused field\n", stderr); exit(9)
    }
    clickAt(point)
    clickCaret = focusedEl().flatMap(selRange).map { $0.location } ?? -1
}
var clickCaret = -2

var normMode = ""
func normEq(_ v: String?, _ x: String) -> Bool {
    guard var a = v else { return false }
    if a == x { return true }
    var b = x
    if normMode == "rstrip" {
        while a.last == " " { a.removeLast() }
        while b.last == " " { b.removeLast() }
        return a == b
    }
    if normMode == "cap" { return a == b.prefix(1).uppercased() + b.dropFirst() }
    return false
}

func windowsOf(_ pid: pid_t) -> [AXUIElement] { (ax(appEl(pid), kAXWindowsAttribute) as? [AXUIElement]) ?? [] }
func windowTitled(_ pid: pid_t, _ t: String) -> AXUIElement? {
    windowsOf(pid).first { (axStr($0, kAXTitleAttribute) ?? "").contains(t) }
}
func raiseWindow(_ pid: pid_t, _ t: String) -> Bool {
    guard let w = windowTitled(pid, t) else { return false }
    let a = appEl(pid)
    AXUIElementSetAttributeValue(a, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
    AXUIElementPerformAction(w, kAXRaiseAction as CFString)
    AXUIElementSetAttributeValue(w, kAXMainAttribute as CFString, kCFBooleanTrue)
    msleep(250)
    return true
}
func focusedWindowTitle(_ pid: pid_t) -> String? {
    guard let w = ax(appEl(pid), kAXFocusedWindowAttribute) else { return nil }
    return axStr(w as! AXUIElement, kAXTitleAttribute)
}

// ---------- Caps Lock state ----------
func setCaps(_ on: Bool) {
    let svc = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass))
    var conn: io_connect_t = 0
    IOServiceOpen(svc, mach_task_self_, UInt32(kIOHIDParamConnectType), &conn)
    IOHIDSetModifierLockState(conn, Int32(kIOHIDCapsLockState), on)
    IOServiceClose(conn); IOObjectRelease(svc)
}
func getCaps() -> Bool {
    let svc = IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass))
    var conn: io_connect_t = 0
    IOServiceOpen(svc, mach_task_self_, UInt32(kIOHIDParamConnectType), &conn)
    var st = false
    IOHIDGetModifierLockState(conn, Int32(kIOHIDCapsLockState), &st)
    IOServiceClose(conn); IOObjectRelease(svc)
    return st
}

// ---------- script ----------
var expectBundle: String? = nil
var expectAxid: String? = nil
var keyCount = 0
func guardFront() {
    if let want = expectAxid, focusedEl().flatMap({ axStr($0, "AXIdentifier") }) != want {
        fputs("ABORT: focus left the test note\n", stderr); exit(9)
    }
    guard let b = expectBundle else { return }
    let fa = focusedApp()?.1
    if fa != b { fputs("ABORT: frontmost is \(fa ?? "nil"), expected \(b)\n", stderr); exit(9) }
}

func runScript(_ s: String) {
    var it = Array(s)
    var i = 0
    while i < it.count {
        if keyCount % 6 == 0 { guardFront() }
        keyCount += 1
        let c = it[i]
        if c == "{" {
            var j = i + 1; var name = ""
            while j < it.count && it[j] != "}" { name.append(it[j]); j += 1 }
            i = j + 1
            if let kc = named[name] { tapKey(kc, flags: []) }
            else if name == "flip" { flip() }
            else if name == "toggle" { toggle() }
            else if name == "burst" { burst = true; fixedGap = 0 }
            else if name.hasPrefix("burst:") {
                let p = name.split(separator: ":"); burst = true; fixedGap = Double(p[1])!
                fixedHold = p.count > 2 ? Double(p[2])! : 0
            }
            else if name == "/burst" { burst = false }
            else if name == "capslock" { pressCapsKey() }
            else if name.hasPrefix("click:") { clickOffset(Int(name.dropFirst(6))!) }
            else if name.hasPrefix("u:") || name.hasPrefix("uk:") {
                // {u:00EA} keycode 0 + Unicode string; {uk:14:00EA} with a chosen keycode
                let p = name.split(separator: ":")
                let kc = p.count == 3 ? CGKeyCode(p[1])! : 0
                let scalar = Unicode.Scalar(UInt32(p.last!, radix: 16)!)!
                var units = Array(String(Character(scalar)).utf16)
                for d in [true, false] {
                    let ev = CGEvent(keyboardEventSource: src, virtualKey: kc, keyDown: d)!
                    ev.flags = flagsWith([])
                    ev.keyboardSetUnicodeString(stringLength: units.count, unicodeString: &units)
                    ev.post(tap: .cghidEventTap); msleep(burst ? fixedHold : 5)
                }
                msleep(gap())
            }
            else if name.hasPrefix("wait:") { msleep(Double(name.dropFirst(5))!) }
            else if name.hasPrefix("hold:") {
                let p = name.split(separator: ":"); holdKey(Character(String(p[1])), Double(p[2])!)
            }
            else if name.contains("+") { combo(name) }
            else { fputs("bad token {\(name)}\n", stderr); exit(3) }
            continue
        }
        if c == "\n" || c == "\r" { fputs("Return is not allowed\n", stderr); exit(3) }
        typeChar(c)
        i += 1
    }
    it.removeAll()
}

func readText(term: Bool, before: String?) -> String? {
    guard let e = focusedEl(), let v = valueOf(e) else { return nil }
    if !term { return v }
    // Terminal: text after the prompt on the last line.
    let b = (before ?? "")
    var bt = b; while bt.last == " " || bt.last == "\n" { bt.removeLast() }
    var vt = v; while vt.last == "\n" { vt.removeLast() }
    if vt.hasPrefix(bt) { var r = String(vt.dropFirst(bt.count)); if r.first == " " { r.removeFirst() }; return r }
    return String(vt.split(separator: "\n", omittingEmptySubsequences: false).last ?? "")
}

// ---------- main ----------
var args = Array(CommandLine.arguments.dropFirst())
guard let cmd = args.first else { fputs("usage: see source\n", stderr); exit(2) }
args.removeFirst()

switch cmd {
case "front", "read":
    print(describeFocused())
case "caps":
    if args.first == "on" { setCaps(true) } else if args.first == "off" { setCaps(false) }
    print(getCaps())
case "manual":
    let a = appEl(pid_t(args[0])!)
    print(AXUIElementSetAttributeValue(a, "AXManualAccessibility" as CFString, kCFBooleanTrue).rawValue)
case "windows":
    let a = appEl(pid_t(args[0])!)
    for w in (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? [] { print(axStr(w, kAXTitleAttribute) ?? "?") }
case "dump":
    let a = appEl(pid_t(args[0])!)
    let maxd = args.count > 1 ? Int(args[1])! : 6
    func dump(_ e: AXUIElement, _ d: Int) {
        if d > maxd { return }
        let role = axStr(e, kAXRoleAttribute) ?? "?"
        let t = axStr(e, kAXTitleAttribute) ?? ""
        let de = axStr(e, kAXDescriptionAttribute) ?? ""
        let v = (valueOf(e) ?? "").prefix(60)
        let id = axStr(e, "AXIdentifier") ?? ""
        print(String(repeating: "  ", count: d) + "\(role) t=\(jsonStr(t)) d=\(jsonStr(de)) v=\(jsonStr(String(v))) id=\(id)")
        for k in (ax(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] { dump(k, d + 1) }
    }
    for w in (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? [] { dump(w, 0) }
case "menus":
    // list all menu items whose title contains args[1]
    let a = appEl(pid_t(args[0])!)
    guard let bar = ax(a, kAXMenuBarAttribute) else { print("nobar"); exit(5) }
    func walk(_ e: AXUIElement, _ path: String, _ d: Int) {
        if d > 6 { return }
        let t = axStr(e, kAXTitleAttribute) ?? ""
        let en = (ax(e, kAXEnabledAttribute) as? Bool) ?? false
        if axStr(e, kAXRoleAttribute) == "AXMenuItem" && t.lowercased().contains(args[1].lowercased()) { print("\(path) > \(t) enabled=\(en)") }
        for k in (ax(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] { walk(k, t.isEmpty ? path : (path.isEmpty ? t : path + " > " + t), d + 1) }
    }
    walk(bar as! AXUIElement, "", 0)
case "notesdel":
    // notesdel <pid> <title-substring> [go]: delete the selected note if its row text matches
    let a = appEl(pid_t(args[0])!)
    let wins = (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? []
    guard let w = wins.first, let table = findBy(w, { axStr($0, kAXRoleAttribute) == "AXTable" }) else { print("notable"); exit(5) }
    let rows = (ax(table, kAXSelectedRowsAttribute) as? [AXUIElement]) ?? []
    let txt = rows.map { allText($0) }
    print("selected rows: \(rows.count) \(txt)")
    guard rows.count == 1, txt[0].contains(args[1]) else { print("mismatch, not deleting"); exit(6) }
    print("focus table:", AXUIElementSetAttributeValue(table, kAXFocusedAttribute as CFString, kCFBooleanTrue).rawValue)
    msleep(300)
    if args.count > 2 && args[2] == "go" {
        guard let bar = ax(a, kAXMenuBarAttribute) else { exit(5) }
        let tops = (ax(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement]) ?? []
        guard let edit = tops.first(where: { axStr($0, kAXTitleAttribute) == "Edit" }),
              let item = findBy(edit, { axStr($0, kAXRoleAttribute) == "AXMenuItem" && axStr($0, kAXTitleAttribute) == "Delete" }) else { exit(5) }
        print("enabled:", (ax(item, kAXEnabledAttribute) as? Bool) ?? false)
        print("press:", AXUIElementPerformAction(item, kAXPressAction as CFString).rawValue)
    }
case "press":
    // press <pid> <role> <title-or-description>
    let a = appEl(pid_t(args[0])!)
    let wins = (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? []
    var done = false
    for w in wins {
        if let b = findBy(w, { axStr($0, kAXRoleAttribute) == args[1] && (axStr($0, kAXTitleAttribute) == args[2] || axStr($0, kAXDescriptionAttribute) == args[2]) }) {
            print(AXUIElementPerformAction(b, kAXPressAction as CFString).rawValue); done = true; break
        }
    }
    if !done { print("notfound"); exit(5) }
case "focusid":
    guard let e = webEl(pid_t(args[0])!, args[1]) else { print("notfound"); exit(5) }
    let r = AXUIElementSetAttributeValue(e, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    msleep(150)
    if focusedEl().flatMap({ axStr($0, "AXDOMIdentifier") }) != args[1] {
        // Fall back to a click in the middle of the element.
        if let fv = ax(e, "AXFrame") { var rect = CGRect.zero; AXValueGetValue(fv as! AXValue, .cgRect, &rect); clickAt(CGPoint(x: rect.midX, y: rect.midY)) }
        msleep(150)
    }
    print("set=\(r.rawValue) focused=\(focusedEl().flatMap({ axStr($0, "AXDOMIdentifier") }) ?? "nil")")
case "key":
    var script = ""
    var k = 0
    while k < args.count {
        if args[k] == "--expect-bundle" { k += 1; expectBundle = args[k] } else { script = args[k] }
        k += 1
    }
    capsOn = getCaps()
    guardFront()
    runScript(script)
    print("ok")
case "raise":
    let pid = pid_t(args[0])!
    guard raiseWindow(pid, args[1]) else { print("notfound"); exit(5) }
    print("front=\(jsonStr(focusedApp()?.1)) window=\(jsonStr(focusedWindowTitle(pid)))")
case "closewin":
    // Only ever Cmd+W a window we can see is ours: its title must match.
    let pid = pid_t(args[0])!
    guard windowTitled(pid, args[1]) != nil else { print("gone"); exit(0) }
    _ = raiseWindow(pid, args[1])
    let bundle = NSRunningApplication(processIdentifier: pid)?.bundleIdentifier
    guard focusedApp()?.1 == bundle, (focusedWindowTitle(pid) ?? "").contains(args[1]) else {
        print("notfront front=\(jsonStr(focusedApp()?.1)) window=\(jsonStr(focusedWindowTitle(pid)))"); exit(6)
    }
    expectBundle = bundle
    combo("cmd+w")
    var t0 = now()
    var tries = 1
    while now() - t0 < 3000 || tries < 2 {
        // A first Cmd+W can be eaten (an open completion list); try once more,
        // again only if our window is the focused one.
        if now() - t0 >= 3000 {
            tries += 1; t0 = now()
            _ = raiseWindow(pid, args[1])
            if focusedApp()?.1 == bundle, (focusedWindowTitle(pid) ?? "").contains(args[1]) { combo("cmd+w") }
        }
        msleep(100)
        if windowTitled(pid, args[1]) == nil { print("closed"); exit(0) }
        // Safari asks to save a typed password; "Not Now" is the harmless answer.
        if let w = windowTitled(pid, args[1]),
           let b = findBy(w, { axStr($0, kAXRoleAttribute) == "AXButton" && axStr($0, kAXTitleAttribute) == "Not Now" }) {
            AXUIElementPerformAction(b, kAXPressAction as CFString)
        }
    }
    print("stillopen"); exit(7)
case "readid":
    guard let e = webEl(pid_t(args[0])!, args[1]) else { print("notfound"); exit(5) }
    print(jsonStr(allText(e)))
case "menu":
    let a = appEl(pid_t(args[0])!)
    guard let bar = ax(a, kAXMenuBarAttribute) else { print("nobar"); exit(5) }
    let bars = (ax(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement]) ?? []
    guard let top = bars.first(where: { axStr($0, kAXTitleAttribute) == args[1] }) else { print("nomenu"); exit(5) }
    guard let item = findBy(top, { axStr($0, kAXRoleAttribute) == "AXMenuItem" && axStr($0, kAXTitleAttribute) == args[2] }) else { print("noitem"); exit(5) }
    print(AXUIElementPerformAction(item, kAXPressAction as CFString).rawValue)
case "type":
    var clear = "none", after = "", term = false, expect: String? = nil, script = ""
    var k = 0
    while k < args.count {
        switch args[k] {
        case "--pace": k += 1; paceFast = args[k] == "fast"
        case "--expect-bundle": k += 1; expectBundle = args[k]
        case "--clear": k += 1; clear = args[k]
        case "--after": k += 1; after = args[k]
        case "--expect": k += 1; expect = args[k]
        case "--term": term = true
        case "--norm": k += 1; normMode = args[k]
        case "--expect-axid": k += 1; expectAxid = args[k]
        default: script = args[k]
        }
        k += 1
    }
    capsOn = getCaps()
    guardFront()
    if let want = expectAxid {
        let have = focusedEl().flatMap { axStr($0, "AXIdentifier") }
        if have != want { fputs("ABORT: focused AXIdentifier is \(have ?? "nil"), expected \(want)\n", stderr); exit(9) }
    }
    let savedFast = paceFast
    paceFast = false
    switch clear {
    case "cmda": combo("cmd+a"); msleep(60); combo("cmd+a"); tapKey(51, flags: [])  // first Cmd+A can be eaten by auto-capitalization
    case "ctrlu": combo("ctrl+u")
    case "cmdl": combo("cmd+l")
    default: break
    }
    paceFast = savedFast
    msleep(250)
    let before = focusedEl().flatMap(valueOf)
    let t0 = now()
    runScript(script)
    let tLast = now()
    // Wait for the text to settle: equal to expect, or unchanged for 400 ms.
    var last = readText(term: term, before: before)
    var lastChange = tLast
    var hit: Double? = nil
    while now() - tLast < 2500 {
        msleep(10)
        let v = readText(term: term, before: before)
        if v != last { last = v; lastChange = now() }
        if let x = expect, normEq(v, x) { hit = now(); break }
        if expect == nil && now() - lastChange > 400 { break }
    }
    if hit == nil { msleep(300); last = readText(term: term, before: before) }
    let lag = (hit ?? lastChange) - tLast
    let e = focusedEl()
    let r = e.flatMap(selRange)
    print("{\"got\":\(jsonStr(last)),\"lag_ms\":\(Int(lag)),\"click_caret\":\(clickCaret),\"type_ms\":\(Int(tLast - t0)),\"matched\":\(hit != nil),\"sel\":[\(r?.location ?? -1),\(r?.length ?? -1)],\"role\":\(jsonStr(e.flatMap { axStr($0, kAXRoleAttribute) })),\"bundle\":\(jsonStr(focusedApp()?.1))}")
    if !after.isEmpty { paceFast = false; runScript(after) }
default:
    fputs("unknown command\n", stderr); exit(2)
}
