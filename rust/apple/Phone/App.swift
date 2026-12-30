import SwiftUI

@main
struct CodeRimPhoneApp: App {
    @StateObject private var model = PhoneModel()
    var body: some Scene {
        WindowGroup {
            Home(model: model)
        }
    }
}

struct Home: View {
    @ObservedObject var model: PhoneModel
    @Environment(\.scenePhase) private var phase
    @State private var scanning = false
    @State private var settings = false
    @State private var showingDirectory = false

    var body: some View {
        NavigationStack {
            Group {
                if !model.restored {
                    if model.localError != nil {
                        Button("Try again") { Task { await model.restore() } }
                            .buttonStyle(.bordered)
                            .disabled(model.busy)
                    } else {
                        ProgressView("Opening CodeRim")
                    }
                } else if model.screen?.needsRemoval == true {
                    Button("Try again") { model.send(["kind": "signOut"]) }
                        .buttonStyle(.borderedProminent)
                        .accessibilityIdentifier("retryRemoval")
                        .disabled(model.busy)
                } else if let screen = model.screen, screen.connectionID != nil {
                    Dashboard(screen: screen, model: model, scan: { scanning = true },
                              showingDirectory: $showingDirectory)
                        .refreshable { await model.refresh() }
                        .toolbar {
                            ToolbarItem(placement: .topBarTrailing) {
                                Button("Settings", systemImage: "gearshape") { settings = true }
                                    .accessibilityIdentifier("settings")
                            }
                        }
                } else {
                    Welcome(scan: { scanning = true }).disabled(model.busy)
                }
            }
            .navigationTitle("CodeRim").navigationBarTitleDisplayMode(.inline)
            .safeAreaInset(edge: .top) {
                if let message = model.localError ?? model.screen?.notice {
                    Label(message, systemImage: model.localError != nil || model.screen?.warning == true ?
                        "exclamationmark.circle" : "checkmark.circle")
                        .font(.footnote).foregroundStyle(.primary).frame(maxWidth: .infinity)
                        .padding(.horizontal).padding(.vertical, 8).background(.regularMaterial)
                }
            }
            .overlay(alignment: .top) {
                if model.busy {
                    ProgressView().controlSize(.small).padding(7).background(.regularMaterial, in: Capsule())
                        .allowsHitTesting(false)
                }
            }
        }
        .tint(Color(red: 0.02, green: 0.46, blue: 0.44))
        .sheet(isPresented: $scanning) {
            PairingScanner { payload in model.send(["kind": "connect", "payload": .string(payload)]) }
        }
        .sheet(isPresented: $settings) {
            PhoneSettings(model: model) { settings = false; scanning = true }
        }
        .onChange(of: model.screen?.connectionID) { _, next in
            if next == nil {
                settings = false
                showingDirectory = false
            }
        }
        .onOpenURL { url in
            guard url.absoluteString == "coderim-preview://dashboard" else { return }
            settings = false
            scanning = false
            showingDirectory = false
            Task { await model.refresh() }
        }
        .task { await model.restore() }
        .task(id: phase) {
            model.setForeground(phase == .active)
            guard phase == .active else { return }
            while !Task.isCancelled {
                // A refresh temporarily disables controls and can interrupt
                // a filter tap or resign the directory's search field.
                if !scanning && !settings && !showingDirectory { await model.refresh() }
                let seconds = model.screen?.refreshSeconds ?? 5
                do { try await Task.sleep(for: .seconds(seconds)) } catch { return }
            }
        }
    }
}

private struct Welcome: View {
    let scan: () -> Void
    var body: some View {
        ScrollView {
            VStack(spacing: 22) {
                ZStack {
                    Circle().fill(.teal.opacity(0.075)).frame(width: 168)
                    Circle().trim(from: 0, to: 0.77)
                        .stroke(.teal.gradient, style: .init(lineWidth: 10, lineCap: .round))
                        .rotationEffect(.degrees(-92)).frame(width: 148)
                    Image(systemName: "laptopcomputer.and.iphone").font(.system(size: 57, weight: .medium))
                }
                .accessibilityHidden(true).padding(.vertical, 8)
                Text("Usage at a glance").font(.largeTitle.bold()).multilineTextAlignment(.center)
                Text("Check limits, tokens and running tasks from each computer on your iPhone.")
                    .foregroundStyle(.secondary).multilineTextAlignment(.center)
                VStack(alignment: .leading, spacing: 17) {
                    Label("On your computer, open Settings → iPhone.", systemImage: "1.circle.fill")
                    Label("Choose Connect iPhone.", systemImage: "2.circle.fill")
                    Label("Scan the code or paste it here.", systemImage: "3.circle.fill")
                }
                .labelStyle(.titleAndIcon).frame(maxWidth: .infinity, alignment: .leading)
                .padding(20).background(.quaternary.opacity(0.55), in: RoundedRectangle(cornerRadius: 20))
                Text("No separate sign-in. Task titles stay on the computer unless you allow sharing.")
                    .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }.padding(.horizontal, 24).padding(.vertical, 12)
        }
        .safeAreaInset(edge: .bottom) {
            Button(action: scan) {
                Label("Scan QR code", systemImage: "qrcode.viewfinder")
                    .font(.headline).frame(maxWidth: .infinity)
            }
            .buttonStyle(.borderedProminent).controlSize(.large).accessibilityIdentifier("scan")
            .padding(.horizontal, 24).padding(.vertical, 12).background(.bar)
        }
    }
}
