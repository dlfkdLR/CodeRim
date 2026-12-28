import SwiftUI

/// The dashboard narrows one computer's displayed provider. Filters affect
/// all computers and remain selected until the relay confirms a preference.
struct ProviderDirectory: View {
    enum Mode { case display, filter }
    static let inlineLimit = 6

    @ObservedObject var model: PhoneModel
    let mode: Mode
    @State private var query = ""
    @State private var searching = false
    @Environment(\.dismiss) private var dismiss

    private var options: [Screen.Choice] {
        guard let choices = model.screen?.choices else { return [] }
        return mode == .display ? choices.services : choices.filters
    }
    private var matches: [Screen.Choice] {
        let search = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !search.isEmpty else { return options }
        return options.filter {
            $0.name.localizedStandardContains(search) || $0.id.localizedStandardContains(search)
        }
    }

    var body: some View {
        List {
            if let notice = model.localError ?? model.screen?.notice,
               model.localError != nil || model.screen?.warning == true {
                Label(notice, systemImage: "exclamationmark.circle").font(.footnote)
            }
            if matches.isEmpty {
                if options.isEmpty {
                    ContentUnavailableView("No services to show", systemImage: "square.grid.2x2",
                        description: Text("Open CodeRim on a connected computer and check its services."))
                } else {
                    ContentUnavailableView.search(text: query)
                }
            } else if mode == .filter {
                FilterRows(model: model, options: matches, includeAll: query.isEmpty)
            } else {
                ForEach(matches) { item in
                    Button {
                        Task {
                            guard !model.busy else { return }
                            await model.run(["kind": "select",
                                             "selection": ["kind": "provider", "id": .string(item.id)]])
                            if model.screen?.card?.providerID == item.id,
                               model.screen?.warning == false, model.localError == nil {
                                searching = false
                                dismiss()
                            }
                        }
                    } label: {
                        HStack {
                            Text(item.name).foregroundStyle(.primary)
                            Spacer()
                            if item.selected { Image(systemName: "checkmark") }
                        }.contentShape(Rectangle())
                    }
                    .accessibilityAddTraits(item.selected ? .isSelected : [])
                    .accessibilityIdentifier("provider-" + item.id)
                }
            }
        }
        .disabled(model.busy)
        .navigationTitle(mode == .display ? Text("Show in Island") : Text("Providers"))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(text: $query, isPresented: $searching, placement: .navigationBarDrawer(displayMode: .always), prompt: "Search providers")
        .autocorrectionDisabled().textInputAutocapitalization(.never)
    }
}

struct FilterRows: View {
    @ObservedObject var model: PhoneModel
    let options: [Screen.Choice]
    var includeAll = true

    var body: some View {
        if includeAll {
            let all = model.screen?.choices?.all == true
            Button {
                model.send(["kind": "showAll"])
            } label: {
                Label("All current and future providers", systemImage: all ? "checkmark.circle.fill" : "circle")
            }
            .accessibilityAddTraits(all ? .isSelected : [])
            .accessibilityIdentifier("allProviders")
        }
        ForEach(options) { option in
            Button {
                model.send(["kind": "toggle", "id": .string(option.id), "enabled": .bool(!option.selected)])
            } label: {
                Label(option.name, systemImage: option.selected ? "checkmark.circle.fill" : "circle")
            }
            .accessibilityAddTraits(option.selected ? .isSelected : [])
            .accessibilityIdentifier("filter-" + option.id)
        }
    }
}
