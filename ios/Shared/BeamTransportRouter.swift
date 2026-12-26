import Foundation

enum BeamTransportUsed: String, Sendable, Equatable {
    case wifiAware = "Wi-Fi Aware"
    case tailscale = "Tailscale"
    case direct = "Direct"
}

/// Automatically selects Wi-Fi Aware (offline P2P) or HTTP/HTTPS with transparent fallback.
enum BeamTransportRouter {
    static func networkTransport(for target: BeamTarget) -> BeamTransportUsed {
        if target.baseURL.host?.lowercased().hasSuffix(".ts.net") == true {
            return .tailscale
        }
        return .direct
    }

    static func uploadFiles(
        _ files: [MultipartFilePart],
        to target: BeamTarget,
        client: BeamClient,
        onProgress: (@Sendable (BeamUploadProgress) -> Void)? = nil
    ) async throws -> (BeamUploadResponse, BeamTransportUsed) {
        let canTryWiFiAware = target.wifiAwareDeviceID != nil && WiFiAwareTransport.isSupportedOnDevice
        let fallbackTransport = networkTransport(for: target)

        if canTryWiFiAware && target.preferWiFiAware {
            #if canImport(WiFiAware)
            if #available(iOS 26.0, *) {
                do {
                    let res = try await WiFiAwareTransport.uploadFiles(
                        files,
                        to: target,
                        onProgress: onProgress
                    )
                    return (res, .wifiAware)
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    // Fall back seamlessly to HTTP/HTTPS.
                }
            }
            #endif
            let res = try await client.uploadFiles(files, to: target, onProgress: onProgress)
            return (res, fallbackTransport)
        }

        do {
            let res = try await client.uploadFiles(files, to: target, onProgress: onProgress)
            return (res, fallbackTransport)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            if canTryWiFiAware {
                #if canImport(WiFiAware)
                if #available(iOS 26.0, *) {
                    let res = try await WiFiAwareTransport.uploadFiles(
                        files,
                        to: target,
                        onProgress: onProgress
                    )
                    return (res, .wifiAware)
                }
                #endif
            }
            throw error
        }
    }

    static func sendText(
        _ text: String,
        to target: BeamTarget,
        client: BeamClient
    ) async throws -> (BeamUploadResponse, BeamTransportUsed) {
        let canTryWiFiAware = target.wifiAwareDeviceID != nil && WiFiAwareTransport.isSupportedOnDevice
        let fallbackTransport = networkTransport(for: target)

        if canTryWiFiAware && target.preferWiFiAware {
            #if canImport(WiFiAware)
            if #available(iOS 26.0, *) {
                do {
                    let res = try await WiFiAwareTransport.sendText(text, to: target)
                    return (res, .wifiAware)
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    // Fall back seamlessly to HTTP/HTTPS.
                }
            }
            #endif
            let res = try await client.sendText(text, to: target)
            return (res, fallbackTransport)
        }

        do {
            let res = try await client.sendText(text, to: target)
            return (res, fallbackTransport)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            if canTryWiFiAware {
                #if canImport(WiFiAware)
                if #available(iOS 26.0, *) {
                    let res = try await WiFiAwareTransport.sendText(text, to: target)
                    return (res, .wifiAware)
                }
                #endif
            }
            throw error
        }
    }
}
