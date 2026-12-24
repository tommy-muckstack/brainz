import AppKit
import SwiftUI

struct ProjectScope: Codable, Equatable {
    let directory: String
    let brain: String
    let projectID: String
    let name: String
    var url: URL {
        URL(fileURLWithPath: directory, isDirectory: true).appendingPathComponent(brain + ".json")
    }
    var valid: Bool {
        directory.hasPrefix("/") && brain.count == 64 && brain.allSatisfy(\.isHexDigit) &&
        !projectID.isEmpty && projectID.utf8.count <= 256
    }
}

struct DeskSlot: Codable, Equatable {
    let id: UUID
    let bundle: String
    let display: String
    let fractions: [Double]
    let unique: Bool

    init(bundle: String, display: String, frame: CGRect, area: CGRect, unique: Bool) {
        id = UUID()
        self.bundle = bundle
        self.display = display
        self.unique = unique
        fractions = [(frame.minX - area.minX) / area.width, (frame.minY - area.minY) / area.height,
                     (frame.maxX - area.minX) / area.width, (frame.maxY - area.minY) / area.height]
    }

    var valid: Bool {
        !bundle.isEmpty && bundle.utf8.count <= 256 && !bundle.contains("/") &&
        fractions.count == 4 && fractions.allSatisfy { $0.isFinite && (0...1).contains($0) } &&
        fractions[0] < fractions[2] && fractions[1] < fractions[3]
    }

    func frame(in area: CGRect) -> CGRect? {
        guard valid else { return nil }
        let left = (area.width * fractions[0]).rounded(), top = (area.height * fractions[1]).rounded()
        let width = (area.width * fractions[2]).rounded() - left
        let height = (area.height * fractions[3]).rounded() - top
        guard width > 0, height > 0 else { return nil }
        return CGRect(x: area.minX + left, y: area.minY + top, width: width, height: height)
    }
}

struct DeskLayout: Codable, Equatable {
    let projectID: String
    let profile: [String]
    var resume: Bool
    var automatic: Bool
    let slots: [DeskSlot]

    var valid: Bool {
        !projectID.isEmpty && projectID.utf8.count <= 256 && (1...12).contains(profile.count) &&
        profile == profile.sorted() && Set(profile).count == profile.count &&
        profile.allSatisfy { $0 == "built-in" || UUID(uuidString: $0) != nil } &&
        (1...24).contains(slots.count) && Set(slots.map(\.id)).count == slots.count &&
        slots.allSatisfy { $0.valid && profile.contains($0.display) }
    }

    func match<Key: Equatable>(available: [String: [Key]], live: [UUID: Key]) -> [UUID: Key] {
        var assigned: [UUID: Key] = [:]
        for slot in slots {
            let candidates = available[slot.bundle] ?? []
            let choice: Key?
            if let pinned = live[slot.id] {
                choice = candidates.contains(pinned) ? pinned : nil
            } else if slot.unique && candidates.count == 1 && slots.filter({ $0.bundle == slot.bundle }).count == 1 {
                choice = candidates.first
            } else { choice = nil }
            if let choice, !assigned.values.contains(choice) { assigned[slot.id] = choice }
        }
        return assigned
    }
}

struct LayoutStore: Codable, Equatable {
    var version = 1
    var layouts: [DeskLayout] = []

    var valid: Bool {
        guard version == 1, layouts.count <= 128 else { return false }
        return layouts.enumerated().allSatisfy { index, layout in
            layout.valid && !layouts.prefix(index).contains { $0.projectID == layout.projectID && $0.profile == layout.profile }
        }
    }

    static func load(_ scope: ProjectScope) throws -> Self {
        guard scope.valid else { throw CocoaError(.fileReadInvalidFileName) }
        let data: Data
        do {
            let file = try FileHandle(forReadingFrom: scope.url)
            defer { try? file.close() }
            data = try file.read(upToCount: 2_000_001) ?? Data()
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile || error.code == .fileNoSuchFile { return Self() }
        guard data.count <= 2_000_000 else { throw CocoaError(.fileReadTooLarge) }
        let store = try JSONDecoder().decode(Self.self, from: data)
        guard store.valid else { throw CocoaError(.fileReadCorruptFile) }
        return store
    }

    static func update(_ scope: ProjectScope, profile: [String]?, with new: DeskLayout?) throws {
        var store = try load(scope)
        store.layouts.removeAll { $0.projectID == scope.projectID && (profile == nil || profile == $0.profile) }
        if let new {
            guard new.projectID == scope.projectID && new.profile == profile else { throw CocoaError(.fileWriteUnknown) }
            store.layouts.append(new)
        }
        guard store.valid else { throw CocoaError(.fileWriteUnknown) }
        let data = try JSONEncoder().encode(store)
        guard data.count <= 2_000_000 else { throw CocoaError(.fileWriteOutOfSpace) }
        try FileManager.default.createDirectory(at: scope.url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        try data.write(to: scope.url, options: .atomic)
    }
}

struct DeskScreens {
    var areas: [String: CGRect] = [:]
    var mirrored = false
    var profile: [String] { areas.keys.sorted() }

    init() {
        for screen in NSScreen.screens {
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { continue }
            let id = number.uint32Value
            if CGDisplayIsInMirrorSet(id) != 0 { mirrored = true }
            guard let uuid = CGDisplayCreateUUIDFromDisplayID(id)?.takeRetainedValue() else { continue }
            let key = CGDisplayIsBuiltin(id) != 0 ? "built-in" : CFUUIDCreateString(nil, uuid) as String
            areas[key] = LiveWindow.flip(screen.visibleFrame)
        }
    }
}

@MainActor
final class ProjectSession: ObservableObject {
    @Published var scope: ProjectScope?
    @Published var layout: DeskLayout?
    @Published var message = ""
    @Published var windows: [WindowTarget] = []
    @Published var chosen: [WindowTarget] = []
    @Published var resume = true
    @Published var automatic = false
    @Published var pending: [DeskSlot] = []
    @Published var picking = false
    @Published var suggested = false
    @Published var damaged = false
    private var references: [UUID: WindowTarget] = [:]
    private var profile = DeskScreens().profile
    private var restored: [WindowTarget] = []
    weak var manager: WindowManager?

    func handle(_ action: UInt32, _ project: ProjectScope) {
        guard project.valid, let manager else { return }
        if action == 4 {
            do {
                try LayoutStore.update(project, profile: nil, with: nil)
                if project.brain == scope?.brain && project.projectID == scope?.projectID {
                    clear()
                    scope = nil
                    layout = nil
                    restored = []
                    references = [:]
                }
            } catch { manager.feedback = "The layout file could not be updated." }
            return
        }
        let screens = DeskScreens()
        profile = screens.profile
        scope = project
        chosen = []
        windows = []
        pending = []
        restored = []
        layout = nil
        message = ""
        suggested = false
        damaged = false
        do {
            let store = try LayoutStore.load(project)
            let profiles = store.layouts.filter { $0.projectID == project.projectID }
            layout = profiles.first { $0.profile == profile }
            if layout == nil && !profiles.isEmpty { message = "The saved display setup is disconnected." }
        } catch {
            damaged = true
            message = "Layout file unreadable. The original file was kept."
        }
        resume = layout?.resume ?? true
        automatic = layout?.automatic ?? false
        picking = layout == nil
        if action == 3 {
            manager.projectVisible = false
            guard layout?.resume == true, !manager.presenting else { return }
            restore(prompt: false)
            if pending.isEmpty && message.hasPrefix("Restored") { return }
        }
        show()
    }

    func show() {
        guard let manager else { return }
        manager.presentationVisible = false
        manager.projectVisible = true
        manager.shelf?.tab = .windows
        manager.shelf?.show()
    }

    func clear() {
        windows = []
        chosen = []
        pending = []
        manager?.projectVisible = false
    }

    func add(_ app: NSRunningApplication) {
        guard let manager else { return }
        if let issue = manager.requestAccess([app]) { message = issue; return }
        let found = WindowTarget.windows(app).map { WindowTarget(app: app, window: $0) }
        windows.removeAll { $0.app == app }
        windows += found
        message = found.isEmpty ? "No available windows. Exit full screen or check access." : "Select the windows to include."
    }

    func save() {
        guard let scope, !damaged, !chosen.isEmpty else { return }
        let screens = DeskScreens()
        guard screens.profile == profile, !screens.mirrored else { message = "Display setup changed. Reopen this layout."; return }
        var slots: [DeskSlot] = []
        for target in chosen {
            guard let frame = target.bounds, let bundle = target.app.bundleIdentifier,
                  let key = profile.first(where: { screens.areas[$0]?.insetBy(dx: -2, dy: -2).contains(frame) == true }),
                  let area = screens.areas[key] else { message = "Keep each selected window on one available display."; return }
            let clipped = frame.intersection(area)
            let unique = WindowTarget.windows(target.app).count == 1 && NSRunningApplication.runningApplications(withBundleIdentifier: bundle).count == 1
            slots.append(DeskSlot(bundle: bundle, display: key, frame: clipped, area: area, unique: unique))
        }
        let saved = DeskLayout(projectID: scope.projectID, profile: profile, resume: resume, automatic: automatic, slots: slots)
        do {
            try LayoutStore.update(scope, profile: profile, with: saved)
            for (slot, target) in zip(slots, chosen) { references[slot.id] = target }
            layout = saved
            picking = false
            windows = []
            chosen = []
            message = "Saved \(slots.count) windows for \(scope.name)."
        } catch { message = "Couldn’t save. Previous layouts kept." }
    }

    func forget() {
        guard let scope, !damaged else { return }
        do {
            try LayoutStore.update(scope, profile: profile, with: nil)
            for slot in layout?.slots ?? [] { references.removeValue(forKey: slot.id) }
            layout = nil
            pending = []
            picking = true
            automatic = false
            resume = true
            message = "Forgot this display layout."
        } catch { message = "Couldn’t update the layout file." }
    }

    func candidates(_ slot: DeskSlot) -> [WindowTarget] {
        NSRunningApplication.runningApplications(withBundleIdentifier: slot.bundle).flatMap { app in
            WindowTarget.windows(app).map { WindowTarget(app: app, window: $0) }
        }.filter { !restored.contains($0) }
    }

    func restore(prompt: Bool, only: DeskSlot? = nil, choice: WindowTarget? = nil) {
        guard let layout, let manager, !manager.presenting, !damaged else { return }
        let screens = DeskScreens()
        guard layout.profile == screens.profile, !screens.mirrored, NSEvent.pressedMouseButtons == 0 else {
            message = "Display changed or a drag is in progress. Try again."
            return
        }
        if only == nil { restored = []; pending = layout.slots }
        let slots = only.map { [$0] } ?? layout.slots
        var available: [String: [WindowTarget]] = [:]
        for slot in slots where available[slot.bundle] == nil {
            available[slot.bundle] = candidates(slot)
        }
        if prompt {
            let denied = Set(slots.map(\.bundle)).flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0) }
                .filter { !WindowAccess.allowed([$0]) }
            if !denied.isEmpty, let issue = manager.requestAccess(denied) { message = issue; return }
        }
        if let only, let choice, available[only.bundle]?.contains(choice) == true { references[only.id] = choice }
        let matched = layout.match(available: available, live: references)
        var moves: [WindowManager.Change] = []
        var matchedSlots: [DeskSlot] = []
        for slot in slots {
            guard let target = matched[slot.id], let before = target.bounds,
                  let area = screens.areas[slot.display], let after = slot.frame(in: area) else { continue }
            moves.append(.init(target: target, before: before, after: after))
            matchedSlots.append(slot)
        }
        guard DeskScreens().areas == screens.areas else { message = "Display changed. Try again."; return }
        let previous = manager.undoFrames
        manager.perform(moves)
        if only != nil && !previous.isEmpty && moves.contains(where: { $0.before != $0.after }) {
            manager.undoFrames = previous + manager.undoFrames.filter { extra in !previous.contains { $0.target == extra.target } }
        }
        for (slot, move) in zip(matchedSlots, moves) {
            if let actual = move.target.bounds, Placement.close(actual, move.after) {
                pending.removeAll { $0.id == slot.id }
                restored.append(move.target)
                references[slot.id] = move.target
            }
        }
        message = "Restored \(layout.slots.count - pending.count) of \(layout.slots.count) windows." +
            (pending.isEmpty ? "" : " Choose missing windows below.")
    }

    func changedScreens() {
        let next = DeskScreens()
        guard next.profile != profile, !next.mirrored, let scope else { return }
        profile = next.profile
        layout = (try? LayoutStore.load(scope))?.layouts.first { $0.projectID == scope.projectID && $0.profile == profile }
        chosen = []
        windows = []
        pending = []
        guard let layout, manager?.presenting == false, NSEvent.pressedMouseButtons == 0 else { return }
        resume = layout.resume
        automatic = layout.automatic
        picking = false
        if automatic { restore(prompt: false); return }
        suggested = true
        message = "Restore \(scope.name) layout?"
        show()
    }
}

struct ProjectLayoutView: View {
    @ObservedObject var session: ProjectSession
    @ObservedObject var manager: WindowManager
    @Stored private var confirm = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text(session.scope?.name ?? "Workspace").font(Brand.font(13, .semibold)).lineLimit(1)
                Spacer()
                Button("Back") { session.clear() }
            }
            Text(session.message.isEmpty ? "Choose windows to save their current positions." : session.message)
                .font(Brand.font(12)).foregroundStyle(.secondary).lineLimit(2)
            if session.message.hasPrefix("Allow access") {
                Button("Open Settings…") { WindowAccess.settings() }
            }
            if !session.damaged {
                if session.picking {
                    Menu("Add windows from…") {
                        ForEach(manager.apps, id: \.processIdentifier) { app in
                            Button(app.localizedName ?? "App") { session.add(app) }
                        }
                    }
                    ScrollView {
                        VStack(alignment: .leading) {
                            ForEach(Array(session.windows.enumerated()), id: \.offset) { index, target in
                                Toggle(isOn: Binding(get: { session.chosen.contains(target) }, set: { selected in
                                    if selected { session.chosen.append(target) } else { session.chosen.removeAll { $0 == target } }
                                })) {
                                    HStack {
                                        if let icon = target.app.icon { Image(nsImage: icon).resizable().frame(width: 20, height: 20) }
                                        Text("\(index + 1)  \(target.app.localizedName ?? "App") · \(target.window.title)").lineLimit(1)
                                        Spacer()
                                    }
                                }
                            }
                        }
                    }
                    Toggle("Restore with Resume workspace", isOn: $session.resume)
                    Toggle("Always restore when this setup reconnects", isOn: $session.automatic)
                    HStack {
                        Button(session.layout == nil ? "Save layout" : "Update layout") { session.save() }
                            .buttonStyle(.borderedProminent).disabled(session.chosen.isEmpty)
                        if session.layout != nil { Button("Cancel") { session.picking = false } }
                    }
                } else {
                    HStack {
                        Button("Restore layout") { session.restore(prompt: true) }.buttonStyle(.borderedProminent)
                        Button("Update layout") { session.picking = true; session.message = "" }
                        Button("Forget layout") { confirm = true }
                            .confirmationDialog("Forget this layout?", isPresented: $confirm) {
                                Button("Forget layout", role: .destructive) { session.forget() }
                            }
                        Button("Undo") { manager.undoLayout(); session.message = manager.feedback }.disabled(!manager.canUndo)
                    }
                    ScrollView {
                        ForEach(Array((session.layout?.slots ?? []).enumerated()), id: \.element.id) { index, slot in
                            HStack {
                                Text("\(index + 1)").monospacedDigit().foregroundStyle(.secondary)
                                if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: slot.bundle) {
                                    Image(nsImage: NSWorkspace.shared.icon(forFile: url.path)).resizable().frame(width: 20, height: 20)
                                    Text(url.deletingPathExtension().lastPathComponent)
                                } else { Text(slot.bundle) }
                                Spacer()
                                if session.pending.contains(slot) {
                                    Menu("Choose window") {
                                        ForEach(Array(session.candidates(slot).enumerated()), id: \.offset) { _, choice in
                                            Button(choice.window.title.isEmpty ? "Untitled" : choice.window.title) {
                                                session.restore(prompt: true, only: slot, choice: choice)
                                            }
                                        }
                                    }.frame(width: 145)
                                }
                            }.padding(5)
                        }
                    }
                }
            }
        }
    }
}
