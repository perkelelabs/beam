import Foundation

enum BeamTransportUsed: String, Sendable, Equatable {
    case wifiAware = "Wi-Fi Aware"
    case tailscale = "Tailscale"
}

/// Automatically selects Wi-Fi Aware (offline P2P) or Tailscale HTTPS with transparent fallback.
enum BeamTransportRouter {
    static func uploadFiles(
        _ files: [MultipartFilePart],
        to target: BeamTarget,
        client: BeamClient,
        onProgress: (@Sendable (BeamUploadProgress) -> Void)? = nil
    ) async throws -> (BeamUploadResponse, BeamTransportUsed) {
        let canTryWiFiAware = target.wifiAwareDeviceID != nil && WiFiAwareTransport.isSupportedOnDevice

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
                    // Fall back seamlessly to Tailscale HTTPS.
                }
            }
            #endif
            let res = try await client.uploadFiles(files, to: target, onProgress: onProgress)
            return (res, .tailscale)
        }

        do {
            let res = try await client.uploadFiles(files, to: target, onProgress: onProgress)
            return (res, .tailscale)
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

        if canTryWiFiAware && target.preferWiFiAware {
            #if canImport(WiFiAware)
            if #available(iOS 26.0, *) {
                do {
                    let res = try await WiFiAwareTransport.sendText(text, to: target)
                    return (res, .wifiAware)
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    // Fall back seamlessly to Tailscale HTTPS.
                }
            }
            #endif
            let res = try await client.sendText(text, to: target)
            return (res, .tailscale)
        }

        do {
            let res = try await client.sendText(text, to: target)
            return (res, .tailscale)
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
