import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2, let pid = Int(CommandLine.arguments[1]),
      let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] else { exit(2) }
for row in info {
    guard let layer = row[kCGWindowLayer as String] as? Int else { exit(2) }
    if layer != 0 { continue }
    guard let owner = row[kCGWindowOwnerPID as String] as? Int else { exit(2) }
    if owner != pid { continue }
    guard let window = row[kCGWindowNumber as String] as? Int else { exit(2) }
    print(window)
    exit(0)
}
print("hidden")
