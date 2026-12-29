import AppKit

private var sessionObservers: [NSObjectProtocol] = []
private var screenObserver: ScreenObserver?

typealias SessionCallback = @convention(c) (UInt8, Bool) -> Void

private final class ScreenObserver: NSObject {
    let callback: SessionCallback

    init(_ callback: SessionCallback) {
        self.callback = callback
    }

    @objc func lock(_ notification: Notification) {
        callback(1, true)
    }

    @objc func unlock(_ notification: Notification) {
        callback(1, false)
    }
}

@_cdecl("passmanager_observe_session")
func observeSession(_ callback: SessionCallback) {
    let workspace = NSWorkspace.shared.notificationCenter
    let distributed = DistributedNotificationCenter.default()
    let observer = ScreenObserver(callback)
    screenObserver = observer
    distributed.addObserver(observer, selector: #selector(ScreenObserver.lock(_:)),
        name: Notification.Name("com.apple.screenIsLocked"), object: nil,
        suspensionBehavior: .deliverImmediately)
    distributed.addObserver(observer, selector: #selector(ScreenObserver.unlock(_:)),
        name: Notification.Name("com.apple.screenIsUnlocked"), object: nil,
        suspensionBehavior: .deliverImmediately)

    let events: [(Notification.Name, UInt8, Bool)] = [
        (NSWorkspace.sessionDidResignActiveNotification, 2, true),
        (NSWorkspace.sessionDidBecomeActiveNotification, 2, false),
        (NSWorkspace.willSleepNotification, 4, true),
        (NSWorkspace.didWakeNotification, 4, false)
    ]
    sessionObservers = events.map { name, source, inactive in
        workspace.addObserver(forName: name, object: nil, queue: nil) { _ in
            callback(source, inactive)
        }
    }
}
