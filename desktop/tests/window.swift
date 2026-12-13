import CoreGraphics
import Foundation

let pid = Int(CommandLine.arguments[1])
let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]
guard let row = info?.first(where: { row in
    row[kCGWindowOwnerPID as String] as? Int == pid &&
    row[kCGWindowLayer as String] as? Int == 0
}), let window = row[kCGWindowNumber as String] as? Int else { exit(1) }
print(window)
