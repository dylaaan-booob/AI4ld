import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2, let pid = Int(CommandLine.arguments[1]),
      let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        as? [[String: Any]] else { exit(2) }
guard let row = info.first(where: { row in
    row[kCGWindowOwnerPID as String] as? Int == pid &&
    row[kCGWindowLayer as String] as? Int == 0
}) else {
    print("hidden")
    exit(0)
}
guard let window = row[kCGWindowNumber as String] as? Int else { exit(2) }
print(window)
