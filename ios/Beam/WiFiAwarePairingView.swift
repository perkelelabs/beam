import SwiftUI

#if canImport(WiFiAware) && canImport(DeviceDiscoveryUI)
import DeviceDiscoveryUI
import Network
import WiFiAware

struct WiFiAwareSettingsSection: View {
    @Environment(BeamModel.self) private var model

    var body: some View {
        if #available(iOS 26.0, *) {
            WiFiAwareSettingsSection26()
        } else {
            Section("Wi-Fi Aware (Offline P2P)") {
                Text("Requires iOS 26 or later and iPhone 12+.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

@available(iOS 26.0, *)
private struct WiFiAwareSettingsSection26: View {
    @Environment(BeamModel.self) private var model
    @State private var pairedDevices: [WAPairedDevice] = []
    @State private var statusMessage: String?

    var body: some View {
        Section {
            if let active = model.activeTarget {
                Toggle(
                    "Prefer Wi-Fi Aware when nearby",
                    isOn: Binding(
                        get: { active.preferWiFiAware },
                        set: { model.setPreferWiFiAware($0, for: active.id) }
                    )
                )

                if let linkedName = active.wifiAwareDeviceName, active.wifiAwareDeviceID != nil {
                    HStack {
                        Label("Linked: \(linkedName)", systemImage: "dot.radiowaves.up.forward")
                            .font(.subheadline)
                        Spacer()
                        Button("Unlink", role: .destructive) {
                            model.linkWiFiAwareDevice(targetID: active.id, deviceID: nil, deviceName: nil)
                        }
                        .font(.footnote)
                    }
                }
            }

            if let service = WASubscribableService.beamService,
               WACapabilities.supportedFeatures.contains(.wifiAware) {
                let provider = WASubscriberBrowser.wifiAware(
                    .connecting(to: .userSpecifiedDevices, from: service),
                    active: nil
                )
                DevicePicker(
                    provider,
                    onSelect: { endpoint in
                        let id = "\(endpoint.device.id)"
                        let name = endpoint.device.name ?? endpoint.device.pairingInfo?.pairingName ?? "Beam Host"
                        if let active = model.activeTarget {
                            model.linkWiFiAwareDevice(targetID: active.id, deviceID: id, deviceName: name)
                        }
                        statusMessage = "Paired \(name) for Wi-Fi Aware."
                    },
                    label: {
                        Label("Pair Nearby Linux Host", systemImage: "wifi.circle")
                    },
                    fallback: {
                        Text("Wi-Fi Aware pairing is not available on this device.")
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    },
                    parameters: {
                        let params = NWParameters.applicationService
                        params.wifiAware = .defaults
                        return params
                    }
                )
            } else {
                Text("Wi-Fi Aware hardware is unavailable (requires physical iPhone 12+ with iOS 26+).")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            if !pairedDevices.isEmpty, let active = model.activeTarget {
                ForEach(pairedDevices, id: \.id) { device in
                    let idString = "\(device.id)"
                    let name = device.name ?? device.pairingInfo?.pairingName ?? "Paired Device"
                    Button {
                        model.linkWiFiAwareDevice(targetID: active.id, deviceID: idString, deviceName: name)
                    } label: {
                        HStack {
                            Text(name)
                                .foregroundStyle(.primary)
                            Spacer()
                            if active.wifiAwareDeviceID == idString {
                                Image(systemName: "checkmark.circle.fill")
                                    .foregroundStyle(.tint)
                            }
                        }
                    }
                }
            }

            if let statusMessage {
                Text(statusMessage)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        } header: {
            Text("Wi-Fi Aware (Offline P2P)")
        } footer: {
            Text("When paired, Beam tries direct Wi-Fi Aware first when your Linux host is nearby and falls back to your paired network address automatically.")
        }
        .task {
            guard WACapabilities.supportedFeatures.contains(.wifiAware) else { return }
            do {
                for try await updated in WAPairedDevice.allDevices {
                    pairedDevices = Array(updated.values)
                }
            } catch {
                statusMessage = error.localizedDescription
            }
        }
    }
}
#else
struct WiFiAwareSettingsSection: View {
    var body: some View {
        Section("Wi-Fi Aware (Offline P2P)") {
            Text("Build with Xcode 26 / iOS 26 SDK to enable Wi-Fi Aware.")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
    }
}
#endif
