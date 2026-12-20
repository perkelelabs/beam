import Foundation

/// Persists paired Beam targets and Share Sheet preferences in the shared App Group.
@MainActor
final class BeamStore {
    static let targetsKey = "beam.targets.v1"
    static let defaultTargetIDKey = "beam.defaultTargetID.v1"
    static let autoSendKey = "beam.autoSendInShareSheet.v1"

    private let defaults: UserDefaults

    private(set) var targets: [BeamTarget]
    private(set) var defaultTargetID: UUID?
    private(set) var autoSendInShareSheet: Bool

    init(userDefaults: UserDefaults? = nil) {
        if let userDefaults {
            self.defaults = userDefaults
        } else if let groupID = BeamTarget.appGroupIdentifier,
                  let shared = UserDefaults(suiteName: groupID) {
            self.defaults = shared
        } else {
            self.defaults = .standard
        }

        if let data = defaults.data(forKey: Self.targetsKey),
           let decoded = try? JSONDecoder().decode([BeamTarget].self, from: data) {
            self.targets = decoded
        } else {
            self.targets = []
        }

        if let rawID = defaults.string(forKey: Self.defaultTargetIDKey),
           let id = UUID(uuidString: rawID),
           targets.contains(where: { $0.id == id }) {
            self.defaultTargetID = id
        } else {
            self.defaultTargetID = targets.first?.id
        }

        if defaults.object(forKey: Self.autoSendKey) == nil {
            self.autoSendInShareSheet = true
        } else {
            self.autoSendInShareSheet = defaults.bool(forKey: Self.autoSendKey)
        }
    }

    var defaultTarget: BeamTarget? {
        if let defaultTargetID, let found = targets.first(where: { $0.id == defaultTargetID }) {
            return found
        }
        return targets.first
    }

    /// Inserts or updates a target keyed by normalized `baseURL`.
    @discardableResult
    func upsert(_ target: BeamTarget, makeDefault: Bool = true) -> BeamTarget {
        let normalizedURL = BeamTarget.normalizeBaseURL(target.baseURL)
        let saved: BeamTarget
        if let index = targets.firstIndex(where: { BeamTarget.normalizeBaseURL($0.baseURL) == normalizedURL }) {
            var existing = targets[index]
            existing.name = target.name
            existing.baseURL = normalizedURL
            existing.token = target.token
            if target.wifiAwareDeviceID != nil {
                existing.wifiAwareDeviceID = target.wifiAwareDeviceID
                existing.wifiAwareDeviceName = target.wifiAwareDeviceName
            }
            existing.preferWiFiAware = target.preferWiFiAware
            targets[index] = existing
            saved = existing
        } else {
            let created = BeamTarget(
                id: target.id,
                name: target.name,
                baseURL: normalizedURL,
                token: target.token,
                wifiAwareDeviceID: target.wifiAwareDeviceID,
                wifiAwareDeviceName: target.wifiAwareDeviceName,
                preferWiFiAware: target.preferWiFiAware
            )
            targets.append(created)
            saved = created
        }

        if makeDefault || defaultTargetID == nil {
            defaultTargetID = saved.id
        }
        persist()
        return saved
    }

    func linkWiFiAwareDevice(targetID: UUID, deviceID: String?, deviceName: String?) {
        guard let idx = targets.firstIndex(where: { $0.id == targetID }) else { return }
        targets[idx].wifiAwareDeviceID = deviceID
        targets[idx].wifiAwareDeviceName = deviceName
        persist()
    }

    func setPreferWiFiAware(targetID: UUID, preferred: Bool) {
        guard let idx = targets.firstIndex(where: { $0.id == targetID }) else { return }
        targets[idx].preferWiFiAware = preferred
        persist()
    }

    func setDefaultTarget(_ id: UUID) {
        guard targets.contains(where: { $0.id == id }) else { return }
        defaultTargetID = id
        persist()
    }

    func removeTarget(_ id: UUID) {
        targets.removeAll { $0.id == id }
        if defaultTargetID == id {
            defaultTargetID = targets.first?.id
        }
        persist()
    }

    func setAutoSendInShareSheet(_ enabled: Bool) {
        autoSendInShareSheet = enabled
        persist()
    }

    func reload() {
        if let data = defaults.data(forKey: Self.targetsKey),
           let decoded = try? JSONDecoder().decode([BeamTarget].self, from: data) {
            targets = decoded
        } else {
            targets = []
        }

        if let rawID = defaults.string(forKey: Self.defaultTargetIDKey),
           let id = UUID(uuidString: rawID),
           targets.contains(where: { $0.id == id }) {
            defaultTargetID = id
        } else {
            defaultTargetID = targets.first?.id
        }

        if defaults.object(forKey: Self.autoSendKey) != nil {
            autoSendInShareSheet = defaults.bool(forKey: Self.autoSendKey)
        }
    }

    private func persist() {
        if let encoded = try? JSONEncoder().encode(targets) {
            defaults.set(encoded, forKey: Self.targetsKey)
        }
        if let defaultTargetID {
            defaults.set(defaultTargetID.uuidString, forKey: Self.defaultTargetIDKey)
        } else {
            defaults.removeObject(forKey: Self.defaultTargetIDKey)
        }
        defaults.set(autoSendInShareSheet, forKey: Self.autoSendKey)
    }
}
