import AppKit
let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]
for w in list {
    let owner = w[kCGWindowOwnerName as String] as? String ?? "?"
    if ["Dock", "Window Server", "WindowManager", "Control Center", "Notification Center", "Wallpaper", "Spotlight", "SystemUIServer"].contains(owner) { continue }
    print(w[kCGWindowOwnerPID as String]!, w[kCGWindowLayer as String]!, owner.replacingOccurrences(of: " ", with: "_"), w[kCGWindowName as String] ?? "")
}
