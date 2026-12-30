import SwiftUI

struct Dashboard: View {
    let screen: Screen
    @ObservedObject var model: PhoneModel
    let scan: () -> Void
    @Binding var showingDirectory: Bool

    private func choose(_ kind: PhoneModel.SelectionKind, _ option: Screen.Choice) {
        Task { await model.select(kind, id: option.id) }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 23) {
                if let note = screen.relayNotice { Label(note, systemImage: "info.circle").font(.footnote) }
                if let choices = screen.choices, !choices.devices.isEmpty, let card = screen.card {
                    Menu {
                        ForEach(choices.devices) { item in
                            Button { choose(.device, item) } label: {
                                Label(item.name, systemImage: item.selected ? "checkmark" : (item.symbol ?? "desktopcomputer"))
                            }.accessibilityIdentifier("device-" + item.id)
                        }
                        Divider()
                        Button("Add computer", systemImage: "plus", action: scan)
                            .disabled(model.busy)
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: card.symbol)
                            Text(card.device).lineLimit(1)
                            Image(systemName: "chevron.down").font(.caption.bold())
                            Spacer()
                            Text(card.phase).foregroundStyle(card.tint).font(.subheadline.bold())
                        }
                        .font(.title3.weight(.semibold)).foregroundStyle(.primary).contentShape(Rectangle())
                    }.accessibilityIdentifier("devices").disabled(model.selectionBusy)
                    summary(card)
                    // A refresh can start between touch-down and touch-up.
                    // Keep navigation available while commands are serialized.
                    if choices.services.count > ProviderDirectory.inlineLimit {
                        Button { showingDirectory = true } label: {
                            HStack {
                                Label("Show in Island", systemImage: "square.grid.2x2")
                                Spacer()
                                Text(card.provider).foregroundStyle(.secondary).lineLimit(1)
                                Image(systemName: "chevron.right").font(.caption.bold())
                            }.contentShape(Rectangle()).frame(minHeight: 44)
                        }.accessibilityIdentifier("displayDirectory")
                    } else if !choices.services.isEmpty {
                        ScrollView(.horizontal) {
                            HStack {
                                ForEach(choices.services) { service in
                                    Button { choose(.provider, service) } label: {
                                        HStack(spacing: 6) {
                                            if service.selected { Image(systemName: "checkmark").font(.caption.bold()) }
                                            Text(service.name).font(.subheadline.bold())
                                        }
                                        .padding(.horizontal, 15).frame(minHeight: 43)
                                        .background(service.selected ? Color.teal.opacity(0.18) :
                                            Color.secondary.opacity(0.09), in: Capsule())
                                    }
                                    .buttonStyle(.plain).accessibilityIdentifier("provider-" + service.id)
                                    .accessibilityAddTraits(service.selected ? .isSelected : [])
                                }
                            }
                        }.scrollIndicators(.hidden).disabled(model.selectionBusy)
                    } else {
                        Text("Open CodeRim on a connected computer and check its services.")
                            .foregroundStyle(.secondary).font(.footnote)
                    }
                    tasks(card)
                    liveControls
                    if let last = screen.lastRefresh {
                        HStack {
                            Text("Last checked")
                            Text(Date(timeIntervalSince1970: last), style: .relative)
                        }.font(.footnote).foregroundStyle(.secondary)
                    }
                } else {
                    if model.active { liveControls }
                    ContentUnavailableView("Waiting for a computer", systemImage: "laptopcomputer",
                        description: Text("Connect a computer to see usage here."))
                    Button("Add computer", systemImage: "plus", action: scan).buttonStyle(.borderedProminent)
                        .disabled(model.busy)
                    Button("Refresh", systemImage: "arrow.clockwise") { Task { await model.refresh() } }
                        .disabled(model.busy)
                }
            }.padding(20)
        }
        // Keep directory search out of the dashboard navigation stack.
        // Popping the stack with active search could hide its toolbar and
        // leave the search keyboard attached to the dashboard.
        .sheet(isPresented: $showingDirectory) {
            NavigationStack {
                ProviderDirectory(model: model, mode: .display)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("Cancel") { showingDirectory = false }
                                .accessibilityIdentifier("cancelDirectory")
                        }
                    }
            }
        }
    }

    private func summary(_ card: Card) -> some View {
        VStack(alignment: .leading, spacing: 20) {
            HStack(spacing: 22) {
                Rim(card: card, size: 94).padding(5)
                VStack(alignment: .leading, spacing: 5) {
                    Text(card.provider).font(.title.bold()).minimumScaleFactor(0.8).lineLimit(2)
                        .accessibilityIdentifier("currentProvider")
                    Text("Today on this computer").font(.caption).foregroundStyle(.secondary)
                    HStack(alignment: .firstTextBaseline, spacing: 5) {
                        Text(card.today).font(.title2.weight(.medium)).monospacedDigit()
                        Text("tokens").font(.footnote).foregroundStyle(.secondary)
                    }.accessibilityElement(children: .ignore).accessibilityLabel(card.todaySpoken)
                }
            }
            if card.offline {
                Label("Offline. Waiting for a new reading.", systemImage: "wifi.slash")
                    .font(.callout).foregroundStyle(.secondary).accessibilityIdentifier("offline")
            } else {
                ForEach(Array(card.windows.enumerated()), id: \.offset) { _, window in
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(window.name).font(.subheadline.bold())
                            Spacer()
                            Text(window.value).font(.subheadline.weight(.medium)).monospacedDigit()
                            Text("left").font(.caption).foregroundStyle(.secondary)
                        }
                        if let fraction = window.fraction { ProgressView(value: fraction).tint(card.tint) }
                        if let reset = window.resetsAt {
                            HStack {
                                Text("Resets")
                                Text(Date(timeIntervalSince1970: reset), format: .dateTime.weekday().hour().minute())
                            }.font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(20).background(.teal.opacity(0.075), in: RoundedRectangle(cornerRadius: 25))
    }

    @ViewBuilder private func tasks(_ card: Card) -> some View {
        if !card.sessions.isEmpty {
            VStack(alignment: .leading, spacing: 13) {
                Text("Tasks").font(.headline)
                ForEach(card.sessions) { task in
                    HStack(alignment: .firstTextBaseline, spacing: 9) {
                        Circle().fill(card.tint).frame(width: 8, height: 8)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(task.phase).font(.callout.weight(.medium))
                            if !task.title.isEmpty { Text(task.title).font(.footnote).lineLimit(2) }
                        }
                        Spacer()
                        if let since = task.since {
                            Text(Date(timeIntervalSince1970: since), style: .relative)
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                    }.accessibilityElement(children: .combine)
                }
                if card.extra > 0 { Text("+\(card.extra)").font(.caption) }
            }
        }
    }

    private var liveControls: some View {
        VStack(alignment: .leading, spacing: 10) {
            Divider().padding(.bottom, 4)
            HStack {
                Label("Live Activity", systemImage: "waveform").font(.headline)
                Spacer()
                if model.active {
                    Button("Stop showing") { model.send(["kind": "stop"]) }
                        .buttonStyle(.bordered).controlSize(.large).accessibilityIdentifier("stopActivity")
                } else {
                    Button("Show now") { model.send(["kind": "show"]) }
                        .buttonStyle(.borderedProminent).controlSize(.large)
                        .disabled(screen.choices?.services.isEmpty != false)
                        .foregroundStyle(.white).accessibilityIdentifier("showActivity")
                }
            }
            Group {
                if !screen.permitted {
                    Text("Allow Live Activities for CodeRim in Settings.")
                } else if screen.suppressed {
                    Text("Stopped for this task. Choose Show now to resume.")
                } else if screen.push {
                    switch model.pushPhase {
                    case .registered:
                        Text("Starts automatically when a task begins.")
                    case .connecting:
                        Text("Connecting push updates…")
                    case .failed:
                        Text("Push connection failed. Keep CodeRim open for updates.")
                        Button("Try again") { model.retryPushes() }.buttonStyle(.bordered)
                    }
                } else {
                    Text("Updates while CodeRim is open. Remote starts need push support.")
                }
            }.font(.footnote).foregroundStyle(.secondary)
        }.disabled(model.busy)
    }
}
