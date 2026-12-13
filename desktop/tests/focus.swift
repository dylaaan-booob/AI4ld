import AppKit

var previous: pid_t = -1
var windows = Set<Int>()
while true {
  autoreleasepool {
    let front = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? 0
    if previous != front {
      print("front", front)
      previous = front
    }
    guard let info =
      CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
      as? [[String: Any]] else { exit(2) }
    for row in info where row[kCGWindowLayer as String] as? Int == 0 {
      if let pid = row[kCGWindowOwnerPID as String] as? Int, windows.insert(pid).inserted {
        print("visible", pid)
      }
    }
    fflush(stdout)
  }
  RunLoop.main.run(until: Date().addingTimeInterval(0.01))
}
