// The Mods tab: the native mods built into Ferrite (turn each on or off, search them), and the
// player's own files: content mods (.hmod), resource packs (.zip) and shader packs (.hshader),
// added from the Files app into the game folder. On and off go to the game
// (`mod:<id>=on|off`, crates/horizon-client/src/game/ios_boot.rs), which keeps them in
// horizon-mods.txt and reads them when Play starts a world. No JIT and nothing to install: the
// built-in mods are already in the app, signed with it.
import SwiftUI
import UIKit
import UniformTypeIdentifiers

struct ModsView: View {
    @ObservedObject var model: LauncherModel
    @State private var shelf = "built_in"
    @State private var query = ""
    @State private var onlyOn = false
    @State private var importing = false
    @State private var note: String?
    @State private var noteIsProblem = false
    @State private var deleting: String?

    var body: some View {
        tabPage {
            HStack(alignment: .firstTextBaseline) {
                PageTitle(title: "Mods")
                Spacer()
                if let mods = model.state.mods {
                    let on = mods.built_in.filter(\.on).count + mods.content.filter(\.on).count
                    Chip(text: "\(on) on", symbol: "puzzlepiece.extension", color: on > 0 ? Theme.accent : Theme.muted)
                }
            }
            Picker("Shelf", selection: $shelf) {
                Text("Built in").tag("built_in")
                Text("Your files").tag("yours")
            }
            .pickerStyle(.segmented)
            .frame(maxWidth: 320)
            if let note {
                Label(note, systemImage: noteIsProblem ? "exclamationmark.triangle" : "checkmark.circle")
                    .font(.footnote)
                    .foregroundStyle(noteIsProblem ? Theme.bad : Theme.good)
            }
            if let mods = model.state.mods {
                if shelf == "built_in" {
                    builtIn(mods)
                } else {
                    yours(mods)
                }
            } else {
                Text("The mods show once the game has started")
                    .foregroundStyle(Theme.muted)
            }
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.item], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls):
                add(urls)
            case .failure(let error):
                say(error.localizedDescription, problem: true)
            }
        }
        .confirmationDialog(
            "Delete \(deleting.map { ($0 as NSString).lastPathComponent } ?? "")?",
            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
            titleVisibility: .visible
        ) {
            Button("Delete", role: .destructive) {
                if let file = deleting {
                    remove(file)
                }
                deleting = nil
            }
            Button("Cancel", role: .cancel) { deleting = nil }
        }
    }

    // MARK: Built in

    @ViewBuilder
    private func builtIn(_ mods: ModsState) -> some View {
        if mods.built_in.isEmpty {
            Text("This build of Ferrite has no built-in mods. Add your own under Your files.")
                .foregroundStyle(Theme.muted)
        } else {
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass")
                    .foregroundStyle(Theme.muted)
                TextField("Search \(mods.built_in.count) mods", text: $query)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
            }
            .fieldStyle()
            HStack {
                Toggle(isOn: $onlyOn) {
                    Text("Only the ones that are on")
                        .font(.subheadline)
                        .foregroundStyle(Theme.secondary)
                }
                .tint(Theme.accent)
                .fixedSize()
                Spacer()
                if mods.built_in.contains(where: \.on) {
                    Button {
                        feelTap(.light)
                        model.send("mods_all_off")
                    } label: {
                        Text("Turn all off")
                            .font(.subheadline.weight(.medium))
                    }
                    .ferriteButton(prominent: false)
                }
            }
            let shown = mods.built_in.filter { m in
                (!onlyOn || m.on) && matches(m)
            }
            VStack(spacing: 0) {
                ForEach(Array(shown.enumerated()), id: \.element.id) { index, m in
                    if index > 0 {
                        Divider().overlay(Theme.hairline)
                    }
                    builtInRow(m)
                }
                if shown.isEmpty {
                    Text(onlyOn ? "No mod is on yet" : "No mod matches \"\(query)\"")
                        .foregroundStyle(Theme.muted)
                        .padding(.vertical, 12)
                }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 8)
            .card()
            Text("They apply when you press Play. A mod's keys and buttons are in the game: Options, then Mods.")
                .font(.footnote)
                .foregroundStyle(Theme.muted)
                .padding(.horizontal, 4)
        }
    }

    private func matches(_ m: BuiltInMod) -> Bool {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty {
            return true
        }
        let authors = (m.authors ?? []).joined(separator: " ")
        return [m.name, m.summary, m.id, authors].contains { $0.lowercased().contains(q) }
    }

    private func builtInRow(_ m: BuiltInMod) -> some View {
        Toggle(isOn: Binding(
            get: { m.on },
            set: { on in
                feelTap(.light)
                model.send("mod:\(m.id)=\(on ? "on" : "off")")
            }
        )) {
            VStack(alignment: .leading, spacing: 3) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(m.name)
                        .foregroundStyle(Theme.text)
                    Text(m.version)
                        .font(.footnote.monospacedDigit())
                        .foregroundStyle(Theme.muted)
                }
                if !m.summary.isEmpty {
                    Text(m.summary)
                        .font(.footnote)
                        .foregroundStyle(Theme.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 6) {
                    if let authors = m.authors, !authors.isEmpty {
                        Text(authors.joined(separator: ", "))
                    }
                    Text(m.license)
                    if let url = URL(string: m.source) {
                        Link("Source", destination: url)
                            .foregroundStyle(Theme.secondary)
                    }
                }
                .font(.caption)
                .foregroundStyle(Theme.muted)
                .lineLimit(1)
            }
        }
        .tint(Theme.accent)
        .padding(.vertical, 10)
    }

    // MARK: Your files

    @ViewBuilder
    private func yours(_ mods: ModsState) -> some View {
        Button {
            feelTap()
            importing = true
        } label: {
            Label("Add from Files", systemImage: "plus")
                .font(.body.weight(.medium))
                .frame(maxWidth: .infinity)
        }
        .ferriteButton(prominent: true)
        Text("Content mods (.hmod), resource packs (.zip) and shader packs (.hshader). Each goes in its folder in Files, On My iPhone, Ferrite.")
            .font(.footnote)
            .foregroundStyle(Theme.muted)
            .padding(.horizontal, 4)
        shelfCard(title: "Content mods", empty: "No content mods yet", count: mods.content.count) {
            ForEach(Array(mods.content.enumerated()), id: \.element.file) { index, m in
                if index > 0 {
                    Divider().overlay(Theme.hairline)
                }
                contentRow(m)
            }
        }
        shelfCard(title: "Resource packs", empty: "No resource packs yet", count: mods.resource_packs.count) {
            ForEach(Array(mods.resource_packs.enumerated()), id: \.element.id) { index, p in
                if index > 0 {
                    Divider().overlay(Theme.hairline)
                }
                fileRow(p.name, file: p.file)
            }
            if !mods.resource_packs.isEmpty {
                Text("Turn them on in the game: Options, then Resource Packs")
                    .font(.footnote)
                    .foregroundStyle(Theme.muted)
            }
        }
        shelfCard(title: "Shader packs", empty: "No shader packs yet", count: mods.shader_packs.count) {
            ForEach(Array(mods.shader_packs.enumerated()), id: \.element.id) { index, p in
                if index > 0 {
                    Divider().overlay(Theme.hairline)
                }
                fileRow(p.name, file: p.file)
            }
            if !mods.shader_packs.isEmpty {
                Text("Pick one in the game: Options, then Video Settings, then Shaders")
                    .font(.footnote)
                    .foregroundStyle(Theme.muted)
            }
        }
    }

    private func shelfCard<Content: View>(
        title: String,
        empty: String,
        count: Int,
        @ViewBuilder _ content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            CardHeading(title)
            if count == 0 {
                Text(empty)
                    .font(.subheadline)
                    .foregroundStyle(Theme.muted)
            }
            content()
        }
        .padding(20)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card()
    }

    private func contentRow(_ m: ContentMod) -> some View {
        HStack(alignment: .center, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(m.name)
                        .foregroundStyle(Theme.text)
                    if let version = m.version {
                        Text(version)
                            .font(.footnote.monospacedDigit())
                            .foregroundStyle(Theme.muted)
                    }
                }
                if let problem = m.problem {
                    Text(problem)
                        .font(.footnote)
                        .foregroundStyle(Theme.bad)
                }
            }
            Spacer()
            if let id = m.id {
                Toggle("", isOn: Binding(
                    get: { m.on },
                    set: { on in
                        feelTap(.light)
                        model.send("mod:\(id)=\(on ? "on" : "off")")
                    }
                ))
                .labelsHidden()
                .tint(Theme.accent)
            }
            deleteButton(m.file)
        }
        .padding(.vertical, 6)
    }

    private func fileRow(_ name: String, file: String) -> some View {
        HStack(spacing: 12) {
            Text(name)
                .foregroundStyle(Theme.text)
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer()
            deleteButton(file)
        }
        .padding(.vertical, 6)
    }

    private func deleteButton(_ file: String) -> some View {
        Button {
            deleting = file
        } label: {
            Image(systemName: "trash")
                .foregroundStyle(Theme.muted)
                .frame(width: 32, height: 32)
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Delete")
    }

    // MARK: Files

    private static let folders: [String: String] = [
        "hmod": "horizon-mods",
        "zip": "resourcepacks",
        "hshader": "shaderpacks",
    ]

    private var documents: URL? {
        FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
    }

    /// Copies each picked file into its folder by its ending, replacing one of the same name.
    private func add(_ urls: [URL]) {
        guard let documents else {
            return
        }
        var added: [String] = []
        var refused: [String] = []
        for url in urls {
            let scoped = url.startAccessingSecurityScopedResource()
            defer {
                if scoped {
                    url.stopAccessingSecurityScopedResource()
                }
            }
            let name = url.lastPathComponent
            guard let folder = Self.folders[url.pathExtension.lowercased()] else {
                refused.append(name)
                continue
            }
            let dir = documents.appendingPathComponent(folder, isDirectory: true)
            let target = dir.appendingPathComponent(name)
            do {
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                if FileManager.default.fileExists(atPath: target.path) {
                    try FileManager.default.removeItem(at: target)
                }
                try FileManager.default.copyItem(at: url, to: target)
                added.append(name)
            } catch {
                refused.append("\(name) (\(error.localizedDescription))")
            }
        }
        model.send("mods_rescan")
        if !refused.isEmpty {
            say("Not added: \(refused.joined(separator: ", ")). Ferrite takes .hmod, .zip and .hshader files.", problem: true)
        } else if !added.isEmpty {
            feelTap()
            say(added.count == 1 ? "Added \(added[0])" : "Added \(added.count) files", problem: false)
        }
    }

    /// Deletes a file of the player's from one of the three folders, nothing else.
    private func remove(_ file: String) {
        guard let documents,
              file.split(separator: "/").count == 2,
              let folder = file.split(separator: "/").first,
              Self.folders.values.contains(String(folder)),
              !file.contains("..")
        else {
            return
        }
        do {
            try FileManager.default.removeItem(at: documents.appendingPathComponent(file))
            feelTap(.light)
            say("Deleted \((file as NSString).lastPathComponent)", problem: false)
        } catch {
            say(error.localizedDescription, problem: true)
        }
        model.send("mods_rescan")
    }

    private func say(_ text: String, problem: Bool) {
        note = text
        noteIsProblem = problem
    }
}
