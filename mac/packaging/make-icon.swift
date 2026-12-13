// Draws the app icon master, assets/AppIcon.png (1024 x 1024), from the same
// design as the Windows icon (../scripts/make-icon.ps1): a red
// (218, 37, 29) rounded square with a white bold "V". The square follows the
// macOS icon grid (824 px body, 100 px margin, a soft shadow) so it sits
// right next to other Mac apps. build-app.sh turns the master into
// AppIcon.icns with sips and iconutil.
//
//   swift packaging/make-icon.swift assets/AppIcon.png
import AppKit

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "assets/AppIcon.png"
let size = 1024
guard let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
    bytesPerRow: 0, bitsPerPixel: 0)
else { fatalError("no bitmap") }
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)

let body = NSRect(x: 100, y: 100, width: 824, height: 824)
let radius: CGFloat = 185
let square = NSBezierPath(roundedRect: body, xRadius: radius, yRadius: radius)

// Shadow under the square, as on Apple's icon grid.
NSGraphicsContext.saveGraphicsState()
let shadow = NSShadow()
shadow.shadowColor = NSColor(calibratedWhite: 0, alpha: 0.30)
shadow.shadowOffset = NSSize(width: 0, height: -10)
shadow.shadowBlurRadius = 22
shadow.set()
NSColor(srgbRed: 218 / 255, green: 37 / 255, blue: 29 / 255, alpha: 1).setFill()
square.fill()
NSGraphicsContext.restoreGraphicsState()

// A faint top-to-bottom light, so the flat red is not dull at large sizes.
let light = NSGradient(colors: [
    NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.10),
    NSColor(srgbRed: 1, green: 1, blue: 1, alpha: 0.0),
])
light?.draw(in: square, angle: -90)

// The V, centred like the Windows icon (0.62 of the square, a little low).
let font = NSFont.systemFont(ofSize: body.width * 0.62, weight: .heavy)
let attrs: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: NSColor.white]
let v = NSAttributedString(string: "V", attributes: attrs)
let b = v.boundingRect(with: NSSize(width: 2000, height: 2000), options: [.usesLineFragmentOrigin, .usesFontLeading])
let glyphHeight = font.capHeight
let x = body.midX - b.width / 2
let y = body.midY - glyphHeight / 2 - font.descender * -1 - body.height * 0.02
v.draw(at: NSPoint(x: x, y: y))

NSGraphicsContext.restoreGraphicsState()
guard let png = rep.representation(using: .png, properties: [:]) else { fatalError("no png") }
try! png.write(to: URL(fileURLWithPath: out))
print("wrote \(out)")
