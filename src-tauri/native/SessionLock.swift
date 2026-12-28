import AppKit

private var sessionObservers: [NSObjectProtocol] = []

typealias SessionCallback = @convention(c) (UInt8, Bool) -> Void

@_cdecl("passmanager_observe_session")
func observeSession(_ callback: SessionCallback) {
    let workspace = NSWorkspace.shared.notificationCenter
    let distributed = DistributedNotificationCenter.default()
    let events: [(NotificationCenter, Notification.Name, UInt8, Bool)] = [
        (distributed, Notification.Name("com.apple.screenIsLocked"), 1, true),
        (distributed, Notification.Name("com.apple.screenIsUnlocked"), 1, false),
        (workspace, NSWorkspace.sessionDidResignActiveNotification, 2, true),
        (workspace, NSWorkspace.sessionDidBecomeActiveNotification, 2, false),
        (workspace, NSWorkspace.willSleepNotification, 4, true),
        (workspace, NSWorkspace.didWakeNotification, 4, false)
    ]
    sessionObservers = events.map { center, name, source, inactive in
        center.addObserver(forName: name, object: nil, queue: nil) { _ in
            callback(source, inactive)
        }
    }
}
