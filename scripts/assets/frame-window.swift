// Adds what macOS draws around the app: window buttons, corners and an edge.
import AppKit
for name in CommandLine.arguments.dropFirst() {
  let i = NSBitmapImageRep(data: try! Data(contentsOf: URL(fileURLWithPath: name)))!.cgImage!
  let w = CGFloat(i.width), h = CGFloat(i.height), s: CGFloat = 2
  let x = CGContext(data: nil, width: i.width, height: i.height, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
  x.addPath(CGPath(roundedRect: CGRect(x: 0, y: 0, width: w, height: h), cornerWidth: 14*s, cornerHeight: 14*s, transform: nil)); x.clip()
  x.draw(i, in: CGRect(x: 0, y: 0, width: w, height: h))
  for (k, c) in [0xFF5F57, 0xFEBC2E, 0x28C840].enumerated() {
    x.setFillColor(CGColor(srgbRed: CGFloat(c >> 16)/255, green: CGFloat(c >> 8 & 255)/255, blue: CGFloat(c & 255)/255, alpha: 1))
    x.fillEllipse(in: CGRect(x: (13 + CGFloat(k)*20)*s, y: h - 26*s, width: 12*s, height: 12*s))
  }
  x.addPath(CGPath(roundedRect: CGRect(x: 1, y: 1, width: w-2, height: h-2), cornerWidth: 14*s-1, cornerHeight: 14*s-1, transform: nil))
  x.setStrokeColor(CGColor(gray: 1, alpha: 0.16)); x.setLineWidth(2); x.strokePath()
  try! NSBitmapImageRep(cgImage: x.makeImage()!).representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: name.replacingOccurrences(of: ".png", with: "-framed.png")))
}
