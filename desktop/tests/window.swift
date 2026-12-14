import CoreGraphics
import Foundation

let diagnose = CommandLine.arguments.last == "--diagnose"
guard CommandLine.arguments.count == (diagnose ? 3 : 2), let pid = Int(CommandLine.arguments[1]),
      let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] else { exit(2) }
for row in info {
    guard let layer = row[kCGWindowLayer as String] as? Int else { exit(2) }
    if layer != 0 { continue }
    guard let owner = row[kCGWindowOwnerPID as String] as? Int else { exit(2) }
    if owner != pid { continue }
    guard let window = row[kCGWindowNumber as String] as? Int else { exit(2) }
    if diagnose {
        let bounds = row[kCGWindowBounds as String] as? [String: Any]
        let width = bounds?["Width"] as? Int ?? -1
        let height = bounds?["Height"] as? Int ?? -1
        let alpha = row[kCGWindowAlpha as String] as? Double ?? -1
        let line = "background pid=\(pid) window=\(window) size=\(width)x\(height) alpha=\(alpha)\n"
        FileHandle.standardError.write(Data(line.utf8))
    }
    print(window)
    exit(0)
}
print("hidden")
