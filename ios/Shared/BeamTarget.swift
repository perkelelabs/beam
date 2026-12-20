import Foundation

/// A paired Beam receiver running on a Linux machine over Tailscale.
struct BeamTarget: Codable, Identifiable, Equatable, Hashable, Sendable {
    var id: UUID
    var name: String
    var baseURL: URL
    var token: String
    var wifiAwareDeviceID: String?
    var wifiAwareDeviceName: String?
    var preferWiFiAware: Bool

    enum CodingKeys: String, CodingKey {
        case id
        case name
        case baseURL
        case token
        case wifiAwareDeviceID
        case wifiAwareDeviceName
        case preferWiFiAware
    }

    init(
        id: UUID = UUID(),
        name: String,
        baseURL: URL,
        token: String,
        wifiAwareDeviceID: String? = nil,
        wifiAwareDeviceName: String? = nil,
        preferWiFiAware: Bool = true
    ) {
        self.id = id
        self.name = name
        self.baseURL = Self.normalizeBaseURL(baseURL)
        self.token = token.trimmingCharacters(in: .whitespacesAndNewlines)
        self.wifiAwareDeviceID = wifiAwareDeviceID
        self.wifiAwareDeviceName = wifiAwareDeviceName
        self.preferWiFiAware = preferWiFiAware
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.id = try container.decode(UUID.self, forKey: .id)
        self.name = try container.decode(String.self, forKey: .name)
        let rawURL = try container.decode(URL.self, forKey: .baseURL)
        self.baseURL = Self.normalizeBaseURL(rawURL)
        self.token = try container.decode(String.self, forKey: .token)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.wifiAwareDeviceID = try container.decodeIfPresent(String.self, forKey: .wifiAwareDeviceID)
        self.wifiAwareDeviceName = try container.decodeIfPresent(String.self, forKey: .wifiAwareDeviceName)
        self.preferWiFiAware = try container.decodeIfPresent(Bool.self, forKey: .preferWiFiAware) ?? true
    }

    var hostDisplay: String {
        if !name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return name
        }
        return baseURL.host?.split(separator: ".").first.map(String.init) ?? baseURL.absoluteString
    }

    /// Canonical scheme://host[:port] URL without trailing slash or path.
    static func normalizeBaseURL(_ url: URL) -> URL {
        guard var components = URLComponents(url: url, resolvingAgainstBaseURL: false) else {
            return url
        }
        components.path = ""
        components.query = nil
        components.fragment = nil
        return components.url ?? url
    }

    /// Returns the App Group identifier configured in Info.plist, if set.
    static var appGroupIdentifier: String? {
        guard let raw = Bundle.main.object(forInfoDictionaryKey: "BeamAppGroupIdentifier") as? String else {
            return nil
        }
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !trimmed.contains("$(") else {
            return nil
        }
        return trimmed
    }
}

/// Parsed pairing data from a QR code, deep link, or manually entered URL.
struct BeamPairingInput: Equatable, Sendable {
    let baseURL: URL
    let token: String?
    let name: String?
}

enum BeamPairingError: LocalizedError, Equatable, Sendable {
    case empty
    case invalidURL

    var errorDescription: String? {
        switch self {
        case .empty:
            "Enter a Beam address or scan a pairing QR code."
        case .invalidURL:
            "That is not a valid Beam URL. Expected https://host.ts.net:8771/ or a beam://pair link."
        }
    }
}

extension BeamTarget {
    /// Parses supported pairing strings:
    /// 1. `beam://pair?url=<base>&token=<tok>&name=<name>`
    /// 2. `https://host:port/beam/<token>` or `/drop/<token>`
    /// 3. `https://host:port/` (token auto-discovered via `/api/status` over Tailscale)
    /// 4. Bare host/port like `box.example.ts.net:8771` (defaults to `https://`)
    static func parsePairingInput(_ raw: String) throws(BeamPairingError) -> BeamPairingInput {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw .empty
        }

        // Case 1: beam://pair?...
        if trimmed.lowercased().hasPrefix("beam://") {
            guard let components = URLComponents(string: trimmed),
                  components.host?.lowercased() == "pair" else {
                throw .invalidURL
            }
            let items = components.queryItems ?? []
            guard let urlValue = items.first(where: { $0.name == "url" })?.value,
                  let innerURL = normalizedHTTPURL(from: urlValue) else {
                throw .invalidURL
            }
            let tokenValue = items.first(where: { $0.name == "token" })?.value?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            let nameValue = items.first(where: { $0.name == "name" })?.value?
                .trimmingCharacters(in: .whitespacesAndNewlines)
            return BeamPairingInput(
                baseURL: innerURL,
                token: (tokenValue?.isEmpty == false) ? tokenValue : nil,
                name: (nameValue?.isEmpty == false) ? nameValue : nil
            )
        }

        // Cases 2, 3, 4: HTTP(S) URL or bare host[:port]
        let candidate = trimmed.contains("://") ? trimmed : "https://\(trimmed)"
        guard let components = URLComponents(string: candidate),
              let scheme = components.scheme?.lowercased(),
              scheme == "https" || scheme == "http",
              let host = components.host,
              !host.isEmpty else {
            throw .invalidURL
        }

        var token: String?
        let pathParts = components.path
            .split(separator: "/")
            .map(String.init)
        if pathParts.count == 2, (pathParts[0] == "beam" || pathParts[0] == "drop"), !pathParts[1].isEmpty {
            token = pathParts[1]
        } else if let queryToken = components.queryItems?.first(where: { $0.name == "token" })?.value,
                  !queryToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            token = queryToken.trimmingCharacters(in: .whitespacesAndNewlines)
        }

        var baseComponents = URLComponents()
        baseComponents.scheme = scheme
        baseComponents.host = host
        baseComponents.port = components.port
        guard let baseURL = baseComponents.url else {
            throw .invalidURL
        }

        return BeamPairingInput(baseURL: baseURL, token: token, name: nil)
    }

    private static func normalizedHTTPURL(from raw: String) -> URL? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let candidate = trimmed.contains("://") ? trimmed : "https://\(trimmed)"
        guard let components = URLComponents(string: candidate),
              let scheme = components.scheme?.lowercased(),
              scheme == "https" || scheme == "http",
              let host = components.host,
              !host.isEmpty else {
            return nil
        }
        var base = URLComponents()
        base.scheme = scheme
        base.host = host
        base.port = components.port
        return base.url
    }
}
