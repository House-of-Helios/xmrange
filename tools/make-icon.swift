import AppKit

let args = CommandLine.arguments
guard args.count == 2 || args.count == 3, let src = NSImage(contentsOfFile: args[1])?.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    FileHandle.standardError.write("usage: swift tools/make-icon.swift <square-source.png>\n".data(using: .utf8)!)
    exit(1)
}
guard src.width == src.height, src.width >= 1024 else {
    FileHandle.standardError.write("the source must be square and at least 1024 px\n".data(using: .utf8)!)
    exit(1)
}

func render(_ src: CGImage, to path: String, inset: CGFloat, radius: CGFloat) {
    let ctx = CGContext(data: nil, width: 1024, height: 1024, bitsPerComponent: 8, bytesPerRow: 0,
                        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.interpolationQuality = .high
    let rect = CGRect(x: inset, y: inset, width: 1024 - 2 * inset, height: 1024 - 2 * inset)
    if radius > 0 { ctx.addPath(CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)); ctx.clip() }
    ctx.draw(src, in: rect)
    let png = NSBitmapImageRep(cgImage: ctx.makeImage()!).representation(using: .png, properties: [:])!
    try! png.write(to: URL(fileURLWithPath: path))
}

render(src, to: "crates/xmrange-app/icons/icon.png", inset: 100, radius: 185)
let round = args.count == 3 ? NSImage(contentsOfFile: args[2])?.cgImage(forProposedRect: nil, context: nil, hints: nil) : nil
render(round ?? src, to: "crates/xmrange-app/ui/assets/icon.png", inset: 0, radius: 0)
