import SwiftUI

struct SettingsView: View {
    @Environment(BeamModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    @State private var showingManualPair = false
    @State private var manualURL = ""
    @State private var manualToken = ""

    var body: some View {
        @Bindable var bindableModel = model
        NavigationStack {
            Form {
                Section("Paired Hosts") {
                    if model.targets.isEmpty {
                        Text("No hosts paired yet.")
                            .foregroundStyle(.secondary)
                    } else {
                        ForEach(model.targets) { target in
                            Button {
                                Task {
                                    await model.selectTarget(target.id)
                                }
                            } label: {
                                HStack {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(target.hostDisplay)
                                            .font(.body.weight(.medium))
                                            .foregroundStyle(.primary)
                                        Text(target.baseURL.absoluteString)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                    }
                                    Spacer()
                                    if target.id == model.activeTarget?.id {
                                        Image(systemName: "checkmark.circle.fill")
                                            .foregroundStyle(.tint)
                                    }
                                }
                            }
                        }
                        .onDelete { offsets in
                            let ids = offsets.map { model.targets[$0].id }
                            Task {
                                for id in ids {
                                    await model.removeTarget(id)
                                }
                            }
                        }
                    }

                    Button {
                        model.pairingError = nil
                        dismiss()
                        model.showingScanner = true
                    } label: {
                        Label("Scan QR Code", systemImage: "qrcode.viewfinder")
                    }

                    Button {
                        model.pairingError = nil
                        showingManualPair = true
                    } label: {
                        Label("Enter Address Manually", systemImage: "keyboard")
                    }
                }

                WiFiAwareSettingsSection()

                Section {
                    Toggle("Auto-send in Share Sheet", isOn: $bindableModel.autoSendInShareSheet)
                } header: {
                    Text("Share Extension")
                } footer: {
                    Text("When enabled, tapping Beam in the iOS Share Sheet immediately uploads to your default host in one tap.")
                }

                Section {
                    Button("Refresh Connection") {
                        Task {
                            await model.refresh()
                        }
                    }
                    .disabled(model.activeTarget == nil)
                }
            }
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
            .sheet(isPresented: $showingManualPair) {
                ManualPairSheet(
                    url: $manualURL,
                    token: $manualToken,
                    errorMessage: model.pairingError,
                    isPairing: model.isPairing
                ) {
                    Task {
                        let ok = await model.pair(rawInput: manualURL, tokenOverride: manualToken)
                        if ok {
                            showingManualPair = false
                            manualURL = ""
                            manualToken = ""
                        }
                    }
                }
            }
        }
    }
}
