import AppKit

var previous: pid_t = -1
var windows = Set<Int>()
while true {
  autoreleasepool {
    guard let front = NSWorkspace.shared.frontmostApplication?.processIdentifier else { exit(2) }
    if previous != front {
      print("front", front)
      previous = front
    }
    guard let info =
      CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
      as? [[String: Any]] else { exit(2) }
    for row in info {
      guard let layer = row[kCGWindowLayer as String] as? Int else { exit(2) }
      if layer != 0 { continue }
      guard let pid = row[kCGWindowOwnerPID as String] as? Int else { exit(2) }
      if windows.insert(pid).inserted {
        print("visible", pid)
      }
    }
    fflush(stdout)
  }
  RunLoop.main.run(until: Date().addingTimeInterval(0.01))
}
