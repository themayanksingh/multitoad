// Draws the PNG and .icns files from src-tauri/icons/drawn/*.svg.
// Run from the repository folder: swift scripts/draw-icons.swift
import AppKit

func png(_ svg: String, _ size: Int, to path: String) throws {
    let image = NSImage(contentsOfFile: "src-tauri/icons/drawn/\(svg).svg")!
    let bitmap = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
    image.draw(in: NSRect(x: 0, y: 0, width: size, height: size))
    try bitmap.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
}

for name in try FileManager.default.contentsOfDirectory(atPath: "src-tauri/icons/drawn") where name.hasPrefix("tray_") {
    let name = String(name.dropLast(4))
    try png(name, 64, to: "src-tauri/resources/\(name).png")
}
try png("app", 512, to: "src-tauri/icons/icon.png")
let set = NSTemporaryDirectory() + "multitoad.iconset"
try FileManager.default.createDirectory(atPath: set, withIntermediateDirectories: true)
for size in [16, 32, 128, 256, 512] {
    try png("app", size, to: "\(set)/icon_\(size)x\(size).png")
    try png("app", size * 2, to: "\(set)/icon_\(size)x\(size)@2x.png")
}
let tool = try Process.run(
    URL(fileURLWithPath: "/usr/bin/iconutil"),
    arguments: ["-c", "icns", set, "-o", "src-tauri/icons/icon.icns"])
tool.waitUntilExit()
exit(tool.terminationStatus)
