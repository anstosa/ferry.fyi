import Capacitor
import FirebaseCore
import FirebaseMessaging
import Foundation
import Security
import UserNotifications

final class NativePushRegistration: NSObject, MessagingDelegate {
    static let shared = NativePushRegistration()

    private var messagingClient: Messaging?
    private var receivedAPNsToken = false
    private var tokenRefreshRevision = 0

    var available: Bool { messagingClient != nil }

    // initialize messaging only with a valid app-specific configuration
    func configureIfAvailable() {
        guard messagingClient == nil,
              let path = Bundle.main.path(forResource: "GoogleService-Info", ofType: "plist"),
              let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let fields = (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any],
              let bundleID = fields["BUNDLE_ID"] as? String, bundleID == Bundle.main.bundleIdentifier,
              let project = fields["PROJECT_ID"] as? String, !project.isEmpty,
              let apiKey = fields["API_KEY"] as? String, !apiKey.isEmpty,
              let sender = fields["GCM_SENDER_ID"] as? String, !sender.isEmpty,
              let appID = fields["GOOGLE_APP_ID"] as? String, appID.hasPrefix("1:\(sender):ios:"),
              appID.range(of: "^1:[0-9]+:ios:[0-9a-f]+$", options: .regularExpression) != nil,
              let options = FirebaseOptions(contentsOfFile: path) else {
            return
        }
        // avoid a second default app when the process is already configured
        if FirebaseApp.app() == nil {
            FirebaseApp.configure(options: options)
        }
        // require the configured default app to match the bundled destination
        guard FirebaseApp.app()?.options.googleAppID == appID else { return }
        let configured = Messaging.messaging()
        messagingClient = configured
        configured.delegate = self
    }

    // associate the apns token before requesting an fcm destination
    func registerAPNsToken(_ token: Data) {
        guard let messaging = messagingClient else { return }
        receivedAPNsToken = false
        messaging.apnsToken = token
        receivedAPNsToken = true
        tokenRefreshRevision += 1
        let revision = tokenRefreshRevision
        messaging.isAutoInitEnabled = true
        messaging.token { [weak self] token, error in
            DispatchQueue.main.async {
                // keep a newer delegate refresh from being overwritten
                guard let self, self.tokenRefreshRevision == revision else { return }
                guard error == nil, let token, !token.isEmpty else {
                    self.registrationFailed()
                    return
                }
                self.reportFCMToken(token)
            }
        }
    }

    // forward token rotations only after apns mapping
    func messaging(_ messaging: Messaging, didReceiveRegistrationToken fcmToken: String?) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.receivedAPNsToken, let fcmToken, !fcmToken.isEmpty else { return }
            self.tokenRefreshRevision += 1
            self.reportFCMToken(fcmToken)
        }
    }

    // post only an fcm string on capacitor's registration event
    private func reportFCMToken(_ token: String) {
        NotificationCenter.default.post(name: .capacitorDidRegisterForRemoteNotifications, object: token)
    }

    // avoid passing sdk details to the webview
    func registrationFailed() {
        tokenRefreshRevision += 1
        NotificationCenter.default.post(
            name: .capacitorDidFailToRegisterForRemoteNotifications,
            object: NSError(domain: "fyi.ferry.push", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "Notification registration unavailable"
            ])
        )
    }
}

@objc(NotificationDevicePlugin)
final class NotificationDevicePlugin: CAPPlugin, CAPBridgedPlugin {
    let identifier = "NotificationDevicePlugin"
    let jsName = "NotificationDevice"
    // expose concrete methods for the capacitor bridge contract
    let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "status", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "readState", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "writeState", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "deliveredSetupReceipts", returnType: CAPPluginReturnPromise)
    ]
    private let queue = DispatchQueue(label: "fyi.ferry.notification-device")
    private let store = NotificationDeviceStore()

    // report configuration separately from apple permission
    @objc func status(_ call: CAPPluginCall) {
        DispatchQueue.main.async {
            call.resolve(["available": NativePushRegistration.shared.available, "blocked": false])
        }
    }

    // read the one local installation record
    @objc func readState(_ call: CAPPluginCall) {
        queue.async {
            do {
                // return an empty result when the installation has no record
                if let value = try self.store.read() {
                    call.resolve(["value": value])
                } else {
                    call.resolve([:])
                }
            } catch {
                call.reject("Notification installation storage unavailable")
            }
        }
    }

    // replace or remove the one local installation record
    @objc func writeState(_ call: CAPPluginCall) {
        queue.async {
            do {
                // accept only an explicit null for removal
                if call.options["value"] is NSNull {
                    try self.store.write(nil)
                } else {
                    guard let value = call.getString("value") else { throw NotificationDeviceStore.Failure.invalidState }
                    try self.store.write(value)
                }
                call.resolve()
            } catch {
                call.reject("Notification installation storage unavailable")
            }
        }
    }

    // recover only fresh remote setup proof on launch or resume
    @objc func deliveredSetupReceipts(_ call: CAPPluginCall) {
        UNUserNotificationCenter.current().getDeliveredNotifications { notifications in
            let threshold = Date().addingTimeInterval(-120)
            let receipts = notifications.filter { $0.date >= threshold }
                .sorted { $0.date > $1.date }.lazy.compactMap { notification -> [String: String]? in
                    let info = notification.request.content.userInfo
                    // leave unrelated remote and local notifications with the system router
                    guard notification.request.trigger is UNPushNotificationTrigger,
                          info["type"] as? String == "notification-registration-proof",
                          let attemptId = info["attemptId"] as? String, attemptId.utf8.count == 36,
                          let nonce = info["nonce"] as? String, nonce.utf8.count == 43 else {
                        return nil
                    }
                    return ["type": "notification-registration-proof", "attemptId": attemptId, "nonce": nonce]
                }.prefix(8)
            call.resolve(["receipts": Array(receipts)])
        }
    }
}

private struct NotificationDeviceStore {
    enum Failure: Error {
        case invalidState
        case keychain(OSStatus)
    }

    private let maxStateBytes = 8192
    private let query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "fyi.ferry.notifications",
        kSecAttrAccount as String: "installation-v1",
        kSecAttrSynchronizable as String: false
    ]

    // read state only after verifying the current sandbox installation
    func read() throws -> String? {
        try ensureInstallation()
        var match = query
        match[kSecReturnData as String] = true
        match[kSecMatchLimit as String] = kSecMatchLimitOne
        var result: CFTypeRef?
        let status = SecItemCopyMatching(match as CFDictionary, &result)
        // an empty keychain is a fresh installation
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess else { throw Failure.keychain(status) }
        guard let data = result as? Data, data.count <= maxStateBytes,
              let value = String(data: data, encoding: .utf8) else { throw Failure.invalidState }
        return value
    }

    // atomically replace one device-only keychain item
    func write(_ value: String?) throws {
        try ensureInstallation()
        // delete rather than retain cleared credentials
        guard let value else {
            try remove()
            return
        }
        let data = Data(value.utf8)
        guard data.count <= maxStateBytes,
              try JSONSerialization.jsonObject(with: data) is [String: Any] else { throw Failure.invalidState }
        let attributes: [String: Any] = [kSecValueData as String: data]
        var status = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        // create only when the item has never been written
        if status == errSecItemNotFound {
            var item = query
            item[kSecValueData as String] = data
            item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            status = SecItemAdd(item as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw Failure.keychain(status) }
    }

    // reset surviving keychain data before marking a new local installation
    private func ensureInstallation() throws {
        let manager = FileManager.default
        var directory = try manager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
            .appendingPathComponent("NotificationDevice", isDirectory: true)
        try manager.createDirectory(at: directory, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try directory.setResourceValues(values)
        let sentinel = directory.appendingPathComponent("installation-v1")
        do {
            let marker = try Data(contentsOf: sentinel)
            guard marker == Data([1]) else { throw Failure.invalidState }
        } catch CocoaError.fileReadNoSuchFile {
            try remove()
            try Data([1]).write(to: sentinel, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        }
    }

    // remove only this feature's keychain entry
    private func remove() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw Failure.keychain(status) }
    }
}
