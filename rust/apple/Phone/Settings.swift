import SwiftUI

struct PhoneSettings: View {
    @ObservedObject var model: PhoneModel
    let scan: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var removal: Screen.Choice?
    @State private var deleting = false
    var body: some View {
        NavigationStack {
            List {
                if let notice = model.screen?.notice, model.screen?.warning == true {
                    Label(notice, systemImage: "exclamationmark.circle").font(.footnote)
                }
                Section("Computers") {
                    if let devices = model.screen?.choices?.devices {
                        ForEach(devices) { device in
                            HStack(spacing: 12) {
                                Image(systemName: device.symbol ?? "desktopcomputer")
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(device.name)
                                    if device.online == true { Text("Online").font(.caption).foregroundStyle(.teal) }
                                    else { Text("Offline").font(.caption).foregroundStyle(.secondary) }
                                }
                                Spacer()
                                Button(role: .destructive) { removal = device } label: {
                                    Label("Remove", systemImage: "trash")
                                        .labelStyle(.iconOnly)
                                        .frame(minWidth: 44, minHeight: 44)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.borderless)
                                .accessibilityValue(Text(device.name))
                                .accessibilityIdentifier("remove-" + device.id)
                            }
                        }
                    }
                    Button("Add computer", systemImage: "plus", action: scan)
                }
                if let choices = model.screen?.choices, !choices.filters.isEmpty {
                    Section {
                        if choices.filters.count > ProviderDirectory.inlineLimit {
                            NavigationLink {
                                ProviderDirectory(model: model, mode: .filter)
                            } label: {
                                LabeledContent("Providers", value: String(choices.filters.filter(\.selected).count))
                            }.accessibilityIdentifier("filterDirectory")
                        } else {
                            FilterRows(model: model, options: choices.filters)
                        }
                    } header: {
                        Text("Providers")
                    } footer: {
                        Text("Filters apply across computers. Switching the displayed provider does not change filters.")
                    }
                }
                Section {
                    if let origin = model.screen?.origin {
                        LabeledContent("Server", value: origin).font(.footnote)
                    }
                    Button("Sign out") { model.send(["kind": "signOut"]) }.accessibilityIdentifier("signOut")
                    Button("Delete relay account", role: .destructive) { deleting = true }
                        .accessibilityIdentifier("deleteAccount")
                } header: {
                    Text("Connection")
                } footer: {
                    Text("Signing out only ends this iPhone session. Removing a computer revokes that computer and its shared snapshot.")
                }
            }
            .disabled(model.busy)
            .navigationTitle("Settings").navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.accessibilityIdentifier("done") }
            }
            .confirmationDialog("Remove this computer?", isPresented: Binding(
                get: { removal != nil }, set: { if !$0 { removal = nil } }),
                titleVisibility: .visible, presenting: removal) { device in
                    Button("Remove", role: .destructive) {
                        model.send(["kind": "remove", "deviceID": .string(device.id)])
                    }.accessibilityIdentifier("confirmRemove")
                    Button("Cancel", role: .cancel) {}
                } message: { device in Text(device.name) }
            .confirmationDialog("Delete the relay account?", isPresented: $deleting, titleVisibility: .visible) {
                Button("Delete account", role: .destructive) { model.send(["kind": "deleteAccount"]) }
                    .accessibilityIdentifier("confirmDelete")
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("Disconnect every computer, delete the relay copies and end Live Activities. Your local logs are unchanged.")
            }
        }
    }
}
