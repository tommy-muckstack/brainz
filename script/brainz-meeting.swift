import AppKit
import AVFoundation
import CoreAudio
import CoreText
import ImageIO
import ScreenCaptureKit
import Speech
import SwiftUI

struct MeetingSignals {
    private var previous = Set<String>()
    private var lastTask = Date.distantPast
    private var lastHint = Date.distantPast

    private static func request(_ line: String, speaker: String) -> String? {
        let text = line.lowercased().replacingOccurrences(of: "’", with: "'")
        let prefixes = speaker == "Me" ? ["i'll ", "i will ", "let me "] :
            ["can you please ", "could you please ", "would you please ", "can you ", "could you ", "would you ", "please "]
        guard let prefix = prefixes.first(where: text.hasPrefix) else { return nil }
        return String(text.dropFirst(prefix.count))
    }

    private static let deliverables = ["prepare ", "draft ", "summarize ", "write ", "put together ", "compare ",
                                       "review ", "share ", "send ", "follow up on ", "create ", "file ", "make a "]
    private static let research = ["look into ", "look up ", "check ", "find ", "pull ", "verify ", "get the "]

    private static func inCallSetup(_ line: String) -> Bool {
        let text = line.lowercased()
        return ["share my screen", "share your screen", "share the screen", "sharing my screen",
                "stop sharing", "unmute", "mute myself", "mute yourself", "turn on my camera",
                "turn on your camera", "pull up my screen"].contains(where: text.contains)
    }

    static func isTask(_ line: String, speaker: String) -> Bool {
        guard !inCallSetup(line), (18...240).contains(line.count), line.split(separator: " ").count >= 5,
              let request = request(line, speaker: speaker) else { return false }
        return (deliverables + research).contains(where: request.hasPrefix)
    }

    static func highlights(_ lines: [String]) -> [String] {
        var seen = Set<String>()
        return lines.flatMap { line in
            line.split(whereSeparator: { ".!?\n".contains($0) }).map { $0.trimmingCharacters(in: .whitespaces) }
        }.filter { line in
            let text = line.lowercased()
            return !inCallSetup(line) && (14...300).contains(text.count) && seen.insert(text).inserted &&
                (isTask(line, speaker: "Me") || isTask(line, speaker: "Call") ||
                 ["we agreed", "we decided", "the decision", "next step", "deadline", "due by", "let’s go with", "let's go with"].contains(where: text.contains))
        }
    }

    mutating func next(_ text: String, speaker: String, now: Date, final: Bool = false) -> String? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let sentences = text.split(whereSeparator: { ".?!\n".contains($0) })
        // A finalized speech segment can contain a question followed by a
        // statement, or lack punctuation entirely. Partials can be cumulative.
        for sentence in sentences.reversed().prefix(final ? 4 : 1) {
            let end = sentence.endIndex == text.endIndex ? nil : text[sentence.endIndex]
            guard final || end != nil else { return nil }
            let line = sentence.trimmingCharacters(in: .whitespaces)
            if let signal = classify(line, speaker: speaker, now: now, end: end,
                                     final: final, latest: sentence.endIndex == sentences.last?.endIndex) {
                return signal
            }
        }
        return nil
    }

    private mutating func classify(_ line: String, speaker: String, now: Date, end: Character?,
                                   final: Bool, latest: Bool) -> String? {
        var line = line
        let complete = latest && end != nil
        var lower = line.lowercased().replacingOccurrences(of: "’", with: "'")
        // Only strip conversational lead-ins for factual questions. Keep the
        // stricter speaker, punctuation and prefix checks for starting work.
        let task = complete && Self.isTask(line, speaker: speaker)
        let suggest = complete && !Self.inCallSetup(line) && ["we need to ", "we should ", "let's ", "can we "].contains { prefix in
            lower.hasPrefix(prefix) && Self.deliverables.contains(where: lower.dropFirst(prefix.count).hasPrefix)
        }
        if let prefix = ["so, ", "okay, ", "hey brainz, ", "brainz, ", "so "].first(where: lower.hasPrefix) {
            line = String(line.dropFirst(prefix.count))
            lower = String(lower.dropFirst(prefix.count))
        }
        guard (18...240).contains(line.count), !previous.contains(lower) else { return nil }
        let question = end == "?" || (final && (end == nil || end == "."))
        let kind: String
        if task, let request = Self.request(line, speaker: speaker) {
            kind = Self.research.contains(where: request.hasPrefix) ? "Lookup" : "Task"
        } else if suggest {
            kind = "Suggest"
        } else if question, ["today", "tomorrow"].contains(where: lower.contains),
                  ["are you free", "are you available", "do you have time", "when am i free", "when are you free", "am i free", "am i available"].contains(where: lower.hasPrefix) {
            kind = "Calendar"
        } else if question, ["how many ", "how much ", "what was ", "what were ", "what is the ", "what's the ",
                                "what is our ", "what's our ", "what are the ", "what are our ", "who's responsible for ",
                                "do we know when ", "do we know how ", "can you remind me ", "what did we ", "when did ", "when is ", "who owns ", "who is responsible for ",
                                "where is the ", "how did ", "why did "].contains(where: lower.hasPrefix) {
            kind = "Lookup"
        } else {
            return nil
        }
        if kind == "Task" || kind == "Suggest" {
            guard now.timeIntervalSince(lastTask) > 90 else { return nil }
            lastTask = now
        } else {
            guard now.timeIntervalSince(lastHint) > 18 else { return nil }
        }
        lastHint = now
        previous.insert(lower)
        return kind + ": " + line
    }
}

enum MeetingPage: String, CaseIterable {
    case transcript = "Live", notes = "Notes", highlights = "Highlights", shots = "Shots", suggestions = "Tips"
}

struct MeetingLine: Equatable, Codable {
    let speaker: String
    let time: String
    let text: String
    var voiceClip: Int? = nil
}

// Only remote speech can be named. A turn ends when the mic takes over.
// Keep timestamps so the second transcription pass can have different breaks.
struct SpeakerLabels: Codable, Equatable {
    struct Turn: Codable, Equatable {
        var start: Int
        var end: Int?
        let name: String
    }
    var all: String?
    var turns = [Turn]()

    var displayed: SpeakerLabels {
        var labels = self
        let guests = BrainDestination.guests
        if all == nil && guests.count == 1 { labels.all = guests.first.flatMap(Self.clean) }
        return labels
    }

    func name(at time: String) -> String? {
        guard let seconds = TranscriptText.seconds(time) else { return nil }
        return turns.last(where: { $0.start <= seconds && seconds < ($0.end ?? Int.max) })?.name ?? all
    }

    func apply(_ line: MeetingLine) -> MeetingLine {
        guard line.speaker == "Call", let name = name(at: line.time) else { return line }
        return MeetingLine(speaker: name, time: line.time, text: line.text)
    }

    mutating func closeTurns(_ lines: [MeetingLine]) {
        for index in turns.indices where turns[index].end == nil {
            let start = turns[index].start
            if let next = lines.first(where: { $0.speaker == "Me" && (TranscriptText.seconds($0.time) ?? -1) > start }) {
                turns[index].end = TranscriptText.seconds(next.time)
            }
        }
    }

    static func clean(_ value: String) -> String? {
        let name = VoiceNaming.clean(value).split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard !name.isEmpty, !name.contains("·"), !name.contains("*"), !name.hasPrefix("Speaker "),
              !["me", "you", "call"].contains(name.lowercased()) else { return nil }
        return name
    }

    mutating func assign(_ name: String?, at start: Int, entireCall: Bool, lines: [MeetingLine]) {
        if entireCall {
            all = name
            turns.removeAll()
        } else {
            turns.removeAll { $0.start == start }
            if let name { turns.append(Turn(start: start, name: name)) }
            closeTurns(lines)
        }
    }
}

struct MeetingSnapshot: Equatable {
    var lines: [MeetingLine] = []
    var partials: [MeetingLine] = []
    var warning: String?
}

// The recorder's serial audio queue owns the log and both speech channels.
final class MeetingLog {
    let started = Date()
    var corrections = [String: String]()
    var lines = [MeetingLine]()
    var warning: String?
    var signals = MeetingSignals()

    func time(_ date: Date) -> String {
        let seconds = max(0, Int(date.timeIntervalSince(started)))
        return String(format: "%02d:%02d", seconds / 60, seconds % 60)
    }
}

enum MeetingBriefAction: String, Decodable {
    case open, create

    var title: String { self == .open ? "Open brief" : "Create brief" }
}

struct MeetingNotice: Decodable, Equatable {
    var id: UUID?
    var working: Bool?
    let label: String
    let excerpt: String

    struct Frame: Decodable {
        let session: UUID
        let notice: MeetingNotice?
        let brief: MeetingBriefAction?
        let briefFailed: Bool?
        let assignSpeaker: String?
    }
}

struct MeetingDeadline: Equatable {
    let seconds: Int

    init?(end: Date?, now: Date) {
        guard let end else { return nil }
        let remaining = end.timeIntervalSince(now)
        guard remaining <= 120, let value = Int(exactly: remaining.rounded(.up)) else { return nil }
        seconds = value
    }

    var label: String {
        if (-4...0).contains(seconds) { return "Time’s up" }
        let duration = String(format: "%d:%02d", seconds.magnitude / 60, seconds.magnitude % 60)
        return seconds > 0 ? "\(duration) left" : "\(duration) over"
    }

    var pulse: Bool { seconds > 116 || (-4...0).contains(seconds) }
}

@MainActor
final class MeetingWidget: NSObject, ObservableObject {
    @Published var notice: MeetingNotice?
    struct Suggestion: Identifiable {
        let id: UUID
        let time: String
        let notice: MeetingNotice
    }
    @Published private(set) var suggestions = [Suggestion]()
    @Published private(set) var historyError = false

    func saveSuggestions() {
        guard !suggestions.isEmpty else { return }
        let text = suggestions.map { "\($0.time) · \($0.notice.label)\n\($0.notice.excerpt)" }
            .joined(separator: "\n\n")
        do {
            try Data(text.utf8).write(to: folder.appendingPathComponent("Suggestions.txt"), options: .atomic)
            historyError = false
        } catch { historyError = true }
    }

    private func remember(_ item: MeetingNotice) {
        guard item.working != true, !item.excerpt.isEmpty,
              !suggestions.contains(where: { $0.notice == item }) else { return }
        if let id = item.id, let index = suggestions.firstIndex(where: { $0.id == id }) {
            suggestions[index] = Suggestion(id: id, time: suggestions[index].time, notice: item)
        } else {
            suggestions.append(Suggestion(id: item.id ?? UUID(), time: elapsed, notice: item))
        }
        saveSuggestions()
    }
    @Published private(set) var brief: MeetingBriefAction?
    @Published private(set) var briefFailed = false
    private var briefSession: UUID?

    func requestBrief() {
        guard !saving, let briefSession, let brief else { return }
        do {
            try emit(["session": briefSession.uuidString, "brief": brief.rawValue])
            briefFailed = false
        } catch {
            briefFailed = true
        }
    }

    // Only the managed recording reads this private stream. Notices are
    // saved separately on this Mac and never enter the transcript or shared notes.
    func receiveNotices(from input: FileHandle, session: UUID) async {
        defer {
            notice = nil
            brief = nil
            briefSession = nil
        }
        do {
            for try await line in input.bytes.lines {
                guard !Task.isCancelled, !saving else { break }
                guard let frame = try? JSONDecoder().decode(MeetingNotice.Frame.self, from: Data(line.utf8)),
                      frame.session == session else { continue }
                if let time = frame.assignSpeaker {
                    chooseSpeaker(at: time)
                    continue
                }
                notice = frame.notice
                if let notice { remember(notice) }
                briefSession = session
                brief = frame.brief
                briefFailed = frame.briefFailed ?? false
            }
        } catch {
            // The parent may close its end during shutdown. Keep recording.
        }
    }

    @Published var page = MeetingPage.transcript
    @Published var title = ""
    @Published var note = ""
    let brainName: String?
    @Published var shareMeeting: Bool
    @Published var shareShots = false
    var publishMeeting: Bool { brainName != nil && shareMeeting }
    var sharedShots: [URL] { publishMeeting && shareShots ? shots : [] }
    @Published var elapsed = "00:00"
    @Published private(set) var deadline: MeetingDeadline?

    func updateDeadline(end: Date?, now: Date) {
        let value = MeetingDeadline(end: end, now: now)
        if value != deadline { deadline = value }
    }
    @Published var snapshot = MeetingSnapshot()
    @Published var shots = [URL]()
    @Published var capturing = false
    @Published var saveError = false
    @Published var shotError = false
    @Published var compact = true
    /// Typing in the title or notes keeps the panel open without hovering.
    weak var noteEditor: MeetingNoteText?
    var editingTitle = false { didSet { hover(hovering) } }
    var editingNote = false { didSet { hover(hovering) } }
    private var editing: Bool { editingTitle || editingNote || speakerPanel != nil }
    private var hovering = false
    private var collapseTask: Task<Void, Never>?
    @Published var saving = false
    /// Live sound from each side, 0 to 1, so it's plain both are being heard.
    @Published var micLevel: Float = 0
    @Published var callLevel: Float = 0
    @Published var micOnly = false
    @Published var paused = false
    /// A sound problem worth fixing now, like a muted mic.
    @Published var check: String?
    /// Seconds left before the recording stops on its own, and why.
    @Published var autoStop: (seconds: Int, reason: String)?
    var togglePause: () -> Void = {}
    var dropRecent: () -> Void = {}
    var keepRecording: () -> Void = {}
    @Published var dropped = false

    /// Marks this moment in the notes; the recap makes sure it's covered.
    func flag() {
        guard !saving else { return }
        let line = "⭐ \(elapsed) "
        let joined = note.isEmpty ? line : note + (note.hasSuffix("\n") ? "" : "\n") + line
        edit(joined)
        if compact { page = .notes }
    }

    static let recordingNotice = "Heads up: I'm recording this call to take notes. Tell me if you'd rather I didn't."

    func copyRecordingNotice() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(Self.recordingNotice, forType: .string)
    }
    /// Notes, highlights and screenshots written above the transcript in Text.md.
    private(set) var preamble = ""
    let folder: URL
    let started: Date
    let status: String
    let requestStop: () -> Void
    private var panel: NSWindow?
    private var pending: Task<Void, Never>?
    var captureTask: Task<Void, Never>?

    init(folder: URL, started: Date, status: String, brainName: String? = nil, stop: @escaping () -> Void) {
        self.brainName = brainName
        self.shareMeeting = brainName != nil
        self.folder = folder
        self.started = started
        self.status = status
        self.requestStop = stop
    }

    @Published var speakers = SpeakerLabels()
    private var speakerPanel: NSPanel?

    func displayName(_ line: MeetingLine) -> String {
        TranscriptRow.label(speakers.apply(line).speaker)
    }

    func chooseSpeaker(at time: String) {
        guard !saving, let seconds = TranscriptText.seconds(time) else { return }
        let rows = TranscriptRow.rows(snapshot)
        guard let row = rows.last(where: { $0.speaker == "Call" && (TranscriptText.seconds($0.time) ?? Int.max) <= seconds }),
              let start = TranscriptText.seconds(row.time) else { return }
        let guests = BrainDestination.guests.compactMap(SpeakerLabels.clean)
        let name = speakers.name(at: row.time) ?? (guests.count == 1 ? guests.first : nil) ?? ""
        let popup = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 324, height: 185),
                           styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        popup.titleVisibility = .hidden
        popup.titlebarAppearsTransparent = true
        popup.level = NSWindow.Level(rawValue: NSWindow.Level.floating.rawValue + 1)
        popup.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        popup.isReleasedWhenClosed = false
        popup.hidesOnDeactivate = false
        popup.isMovableByWindowBackground = true
        popup.contentView = NSHostingView(rootView: SpeakerPicker(
            name: name, entireCall: speakers.turns.isEmpty && (guests.count == 1 || speakers.all != nil),
            time: row.time, guests: guests,
            finish: { [weak self] action in
                guard let self else { return }
                if !saving, let (name, entireCall) = action {
                    speakers.assign(name, at: start, entireCall: entireCall, lines: snapshot.lines)
                }
                speakerPanel?.orderOut(nil)
                speakerPanel = nil
                hover(hovering)
            }))
        speakerPanel?.orderOut(nil)
        speakerPanel = popup
        collapseTask?.cancel()
        let pointer = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(pointer) } ?? NSScreen.main
        var frame = popup.frame
        frame.origin = CGPoint(x: pointer.x - 32, y: pointer.y - frame.height - 8)
        if let area = screen?.visibleFrame {
            frame.origin.x = min(max(area.minX, frame.minX), area.maxX - frame.width)
            frame.origin.y = min(max(area.minY, frame.minY), area.maxY - frame.height)
        }
        popup.setFrame(frame, display: true)
        NSApp.activate(ignoringOtherApps: true)
        popup.makeKeyAndOrderFront(nil)
    }

    func show() {
        let panel = NSWindow(contentRect: NSRect(origin: .zero, size: compactSize),
                             styleMask: [.titled, .fullSizeContentView, .resizable], backing: .buffered, defer: false)
        panel.titleVisibility = .hidden
        panel.title = "Brainz Meeting"
        panel.titlebarAppearsTransparent = true
        // The window buttons sit on top of the timer; Stop and minimize live in the panel.
        for kind in [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton] {
            panel.standardWindowButton(kind)?.isHidden = true
        }
        panel.isMovableByWindowBackground = true
        panel.isReleasedWhenClosed = false
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        let host = NSHostingView(rootView: MeetingPanel(model: self))
        // AppKit would otherwise keep the expanded transcript's minimum size on collapse.
        host.sizingOptions = []
        panel.contentView = host
        panel.minSize = compactSize
        if let area = NSScreen.main?.visibleFrame {
            panel.setFrameTopLeftPoint(NSPoint(x: area.maxX - 24 - compactSize.width, y: area.maxY - 26))
        }
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "Z")
        for (name, selector, key) in [("Cut", #selector(NSText.cut(_:)), "x"),
                                      ("Copy", #selector(NSText.copy(_:)), "c"),
                                      ("Paste", #selector(NSText.paste(_:)), "v"),
                                      ("Select All", #selector(NSText.selectAll(_:)), "a")] {
            edit.addItem(withTitle: name, action: selector, keyEquivalent: key)
        }
        let menu = NSMenu()
        menu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        NSApp.mainMenu = menu
        self.panel = panel
        panel.orderFrontRegardless()
    }

    private var expandedSize = NSSize(width: 386, height: 338)
    var compactSize: NSSize {
        let extra: CGFloat = deadline == nil ? 0 : 27
        if autoStop != nil { return NSSize(width: 316, height: 66 + extra) }
        if check != nil || notice != nil { return NSSize(width: 300, height: 76 + extra) }
        return NSSize(width: micOnly ? 250 : 196, height: 40 + extra)
    }

    func fitCompactPanel() {
        guard compact, let panel, panel.frame.size != compactSize else { return }
        resize(panel, to: compactSize, animated: false)
    }

    func hover(_ inside: Bool) {
        hovering = inside
        collapseTask?.cancel()
        if inside || editing {
            setExpanded(true)
        } else {
            // Like MyMan: a short grace period so brushing past doesn't snap it shut.
            collapseTask = Task { @MainActor [weak self] in
                try? await Task.sleep(for: .milliseconds(400))
                guard let self, !Task.isCancelled, !self.hovering, !self.editing else { return }
                self.setExpanded(false)
            }
        }
    }

    /// Grows from and shrinks back into its top-right corner, the way MyMan's pill does.
    func setExpanded(_ expanded: Bool) {
        guard let panel, compact == expanded else { return }
        if !compact { expandedSize = panel.frame.size }
        compact = !expanded
        resize(panel, to: compact ? compactSize : expandedSize, animated: true)
    }

    private func resize(_ panel: NSWindow, to size: NSSize, animated: Bool) {
        let old = panel.frame
        panel.minSize = compact ? size : NSSize(width: 362, height: 260)
        var frame = NSRect(x: old.maxX - size.width, y: old.maxY - size.height, width: size.width, height: size.height)
        frame = panel.constrainFrameRect(frame, to: panel.screen)
        guard animated, !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else {
            panel.setFrame(frame, display: true)
            return
        }
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.22
            context.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
            panel.animator().setFrame(frame, display: true)
        }
    }

    func edit(_ text: String) {
        note = text
        pending?.cancel()
        pending = Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(300))
            if !Task.isCancelled { self?.flush() }
        }
    }

    func flush() {
        let url = folder.appendingPathComponent("Notes.md")
        guard !note.isEmpty || regular(url) else { return }
        do {
            try Data(note.utf8).write(to: url, options: .atomic)
            saveError = false
        } catch { saveError = true }
    }

    func capture() {
        guard !capturing && !saving else { return }
        capturing = true
        shotError = false
        panel?.orderOut(nil)
        let url = folder.appendingPathComponent("Shot-\(shots.count + 1).png")
        captureTask = Task { @MainActor in
            let result = try? await screenshot(url, extractText: false)
            if result == true { shots.append(url) }
            shotError = result == nil
            capturing = false
            if !saving { panel?.orderFrontRegardless() }
        }
    }

    func beginSaving() {
        saving = true
        if historyError { saveSuggestions() }
        close()
        pending?.cancel()
        flush()
    }

    func finish() async throws {
        await captureTask?.value
        let url = folder.appendingPathComponent("Text.md")
        var document = regular(url) ? try String(contentsOf: url, encoding: .utf8) : ""
        let labels = speakers.displayed
        if labels != SpeakerLabels() && !snapshot.lines.isEmpty {
            document = CallTranscript.document(snapshot.lines.map(labels.apply))
            try Data(document.utf8).write(to: url, options: .atomic)
        }
        var sections = [String]()
        if !note.isEmpty { sections.append("## My notes\n\n" + note) }
        let highlights = MeetingSignals.highlights(snapshot.lines.map(\.text))
        if !highlights.isEmpty { sections.append("## Highlights\n\n" + highlights.map { "- " + $0 }.joined(separator: "\n")) }
        if !shots.isEmpty { sections.append("## Screenshots\n\n" + shots.map { "![Meeting screenshot](\($0.lastPathComponent))" }.joined(separator: "\n")) }
        let heading = title.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(120)
        if !heading.isEmpty {
            do { try Data(heading.utf8).write(to: folder.appendingPathComponent("Title.txt"), options: .atomic) }
            catch { NSLog("Could not save the recording label.") }
        }
        if !sections.isEmpty || !heading.isEmpty {
            preamble = "# " + (heading.isEmpty ? "Meeting" : String(heading)) + "\n\n"
            if !sections.isEmpty { preamble += sections.joined(separator: "\n\n") + "\n\n" }
            document = preamble + document
            try Data(document.utf8).write(to: url, options: .atomic)
        }
    }

    func close() {
        speakerPanel?.orderOut(nil)
        speakerPanel = nil
        panel?.orderOut(nil)
        panel?.contentView = nil
        panel = nil
    }
}

private struct SpeakerPicker: View {
    @CaptureState var name: String
    @CaptureState var entireCall: Bool
    let time: String
    let guests: [String]
    let finish: ((String?, Bool)?) -> Void
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 13) {
            HStack {
                Text("Assign speaker").font(.headline)
                Spacer()
                Text(time).monospacedDigit().foregroundStyle(.secondary)
            }
            HStack {
                TextField("Speaker name", text: $name).focused($focused)
                if !guests.isEmpty {
                    Menu("Invitees") {
                        ForEach(guests, id: \.self) { guest in Button(guest) { name = guest } }
                    }.fixedSize()
                }
            }
            Picker("Apply to", selection: $entireCall) {
                Text("This turn").tag(false)
                Text("All remote speech").tag(true)
            }.labelsHidden().pickerStyle(.segmented)
            HStack {
                Button("Reset") { finish((nil, entireCall)) }
                Spacer()
                Button("Cancel") { finish(nil) }.keyboardShortcut(.cancelAction)
                Button("Save") {
                    if let clean = SpeakerLabels.clean(name) { finish((clean, entireCall)) }
                }.keyboardShortcut(.defaultAction).disabled(SpeakerLabels.clean(name) == nil)
            }
        }.padding(16).onAppear { focused = true }
    }
}

/// The meeting window matches Brainz: the user's UI font when it is installed,
/// else the bundled Google Sans, else the system font.
enum BrainzFont {
    static let family: String? = {
        let fonts = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
            .deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("Resources/fonts")
        for file in (try? FileManager.default.contentsOfDirectory(at: fonts, includingPropertiesForKeys: nil)) ?? []
        where file.pathExtension.lowercased() == "ttf" {
            CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil)
        }
        let wanted = [ProcessInfo.processInfo.environment["BRAINZ_UI_FONT"], "Google Sans"]
        return wanted.compactMap { $0 }.first { NSFontManager.shared.availableMembers(ofFontFamily: $0) != nil }
    }()

    static func font(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        guard let family else { return .system(size: size, weight: weight) }
        return .custom(family, size: size).weight(weight)
    }
}

private struct NoteMarker {
    let indent: String
    let marker: String
    let spacing: String
    let number: Int?
    var checkbox: Bool? {
        if marker.hasSuffix("[ ]") || marker.hasSuffix("[]") { return false }
        return marker.lowercased().hasSuffix("[x]") ? true : nil
    }

    init?(_ line: String) {
        let leading = line.prefix { $0 == " " || $0 == "\t" }
        let rest = line.dropFirst(leading.count)
        for leader in ["", "- ", "* ", "+ "] {
            for box in ["[]", "[ ]", "[x]", "[X]"] where rest.hasPrefix(leader + box + " ") {
                indent = String(leading)
                marker = leader + box
                spacing = " "
                number = nil
                return
            }
        }
        let token = rest.prefix { !$0.isWhitespace }
        let gap = rest.dropFirst(token.count).prefix { $0 == " " || $0 == "\t" }
        guard !gap.isEmpty else { return nil }
        if ["*", "-", "+", "•"].contains(String(token)) {
            number = nil
        } else {
            guard token.last == "." || token.last == ")", token.count <= 10,
                  token.dropLast().allSatisfy({ $0.isNumber }), let value = Int(token.dropLast()) else { return nil }
            number = value
        }
        indent = String(leading)
        marker = String(token)
        spacing = String(gap)
    }

    var prefix: String { indent + marker + spacing }
    var next: String {
        if checkbox != nil { return indent + "- [ ] " }
        guard let number else { return prefix }
        return indent + String(number + 1) + marker.suffix(1) + spacing
    }
}

@MainActor
final class MeetingNoteText: NSTextView {
    weak var model: MeetingWidget?

    private let bodyFont = BrainzFont.family.flatMap {
        NSFontManager.shared.font(withFamily: $0, traits: [], weight: 5, size: 14)
    } ?? NSFont.systemFont(ofSize: 14)

    private let paragraph: NSParagraphStyle = {
        let style = NSMutableParagraphStyle()
        style.lineSpacing = 3
        style.paragraphSpacing = 8
        return style
    }()

    // Add trailing room for a painted chip without inserting an attachment.
    private static let hex = try? NSRegularExpression(
        pattern: #"(?<![\p{L}\p{N}_/#-])#(?:[a-f\d]{8}|[a-f\d]{6}|[a-f\d]{3,4})(?![\p{L}\p{N}_])"#,
        options: .caseInsensitive
    )
    private var chips: [(NSRange, NSColor)] = []

    override func drawBackground(in rect: NSRect) {
        super.drawBackground(in: rect)
        guard !chips.isEmpty, !hasMarkedText(), let manager = layoutManager,
              let container = textContainer else { return }
        for (range, color) in chips where NSMaxRange(range) <= (string as NSString).length {
            let glyphs = manager.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
            let box = manager.boundingRect(forGlyphRange: glyphs, in: container)
                .offsetBy(dx: textContainerOrigin.x, dy: textContainerOrigin.y)
            guard box.intersects(rect), box.height < bodyFont.pointSize * 2 else { continue }
            NSColor.labelColor.withAlphaComponent(0.09).setFill()
            NSBezierPath(roundedRect: box, xRadius: 4, yRadius: 4).fill()
            let dot = NSBezierPath(roundedRect: NSRect(x: box.maxX - 15, y: box.midY - 6,
                                                      width: 12, height: 12), xRadius: 3, yRadius: 3)
            color.setFill()
            dot.fill()
            NSColor.labelColor.withAlphaComponent(0.22).setStroke()
            dot.stroke()
        }
    }

    // Substitute only the marker glyph. The backing text, undo stack, clipboard
    // and saved Markdown all retain the user's original list syntax.
    func formatNotes() {
        guard let storage = textStorage, !hasMarkedText() else { return }
        let source = storage.string as NSString
        let range = NSRange(location: 0, length: source.length)
        let base: [NSAttributedString.Key: Any] = [
            .font: bodyFont, .foregroundColor: NSColor.labelColor, .paragraphStyle: paragraph
        ]
        storage.beginEditing()
        storage.setAttributes(base, range: range)
        var character: UniChar = 0x2022
        var bullet: CGGlyph = 0
        let hasBullet = CTFontGetGlyphsForCharacters(bodyFont, &character, &bullet, 1)
        var start = 0
        while start < source.length {
            let line = source.paragraphRange(for: NSRange(location: start, length: 0))
            start = NSMaxRange(line)
            guard let item = NoteMarker(source.substring(with: line)) else { continue }
            let marker = NSRange(location: line.location + item.indent.utf16.count, length: item.marker.utf16.count)
            guard let style = paragraph.mutableCopy() as? NSMutableParagraphStyle else { continue }
            let symbol = item.checkbox.map { $0 ? "☑" : "☐" } ?? (item.number == nil && hasBullet ? "•" : item.marker)
            let prefix = item.indent + symbol + item.spacing
            let gap: CGFloat = item.number == nil ? 6 : 3
            style.headIndent = (prefix as NSString).size(withAttributes: [.font: bodyFont]).width + gap
            storage.addAttribute(.paragraphStyle, value: style, range: line)
            storage.addAttribute(.foregroundColor, value: NSColor.secondaryLabelColor, range: marker)
            storage.addAttribute(.kern, value: gap, range: NSRange(location: NSMaxRange(marker) - 1, length: 1))
            if let checked = item.checkbox {
                let font = NSFont(name: "Apple Symbols", size: 18) ?? bodyFont
                var scalar: UniChar = checked ? 0x2611 : 0x2610
                var glyph: CGGlyph = 0
                if CTFontGetGlyphsForCharacters(font, &scalar, &glyph, 1),
                   let info = NSGlyphInfo(cgGlyph: glyph, for: font, baseString: item.marker) {
                    storage.addAttributes([.font: font, .glyphInfo: info, .foregroundColor: NSColor.controlAccentColor], range: marker)
                }
                if checked {
                    let textStart = NSMaxRange(marker) + 1
                    storage.addAttribute(.strikethroughStyle, value: NSUnderlineStyle.single.rawValue,
                                         range: NSRange(location: textStart, length: NSMaxRange(line) - textStart))
                }
            } else if item.number == nil, hasBullet,
               let info = NSGlyphInfo(cgGlyph: bullet, for: bodyFont, baseString: item.marker) {
                storage.addAttribute(.glyphInfo, value: info, range: marker)
            }
        }
        chips = Self.hex?.matches(in: storage.string, range: range).compactMap { match in
            var digits = String(source.substring(with: match.range).dropFirst())
            if digits.count <= 4 { digits = digits.map { "\($0)\($0)" }.joined() }
            if digits.count == 6 { digits += "ff" }
            guard let value = UInt32(digits, radix: 16) else { return nil }
            let channel: (Int) -> CGFloat = { CGFloat((value >> $0) & 255) / 255 }
            let color = NSColor(srgbRed: channel(24), green: channel(16), blue: channel(8), alpha: channel(0))
            return (match.range, color)
        } ?? []
        for (token, _) in chips {
            storage.addAttribute(.kern, value: 18, range: NSRange(location: NSMaxRange(token) - 1, length: 1))
        }
        storage.endEditing()
        typingAttributes = base
    }

    override func didChangeText() {
        super.didChangeText()
        formatNotes()
        model?.edit(string)
    }

    override func becomeFirstResponder() -> Bool {
        let active = super.becomeFirstResponder()
        if active { model?.editingNote = true }
        return active
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned { model?.editingNote = false }
        return resigned
    }

    override func insertText(_ input: Any, replacementRange: NSRange) {
        let range = replacementRange.location == NSNotFound ? selectedRange() : replacementRange
        let text = (input as? NSAttributedString)?.string ?? (input as? String)
        let source = string as NSString
        if text == "]", !hasMarkedText(), range.length == 0, range.location <= source.length {
            let line = source.paragraphRange(for: range)
            let before = source.substring(with: NSRange(location: line.location, length: range.location - line.location))
            let token = before.drop { $0 == " " || $0 == "\t" }
            if ["[", "[ ", "[x", "[X", "- [", "- [ ", "- [x", "- [X"].contains(String(token)),
               range.location == source.length || source.character(at: range.location) == 10 {
                super.insertText(token.lowercased().hasSuffix("x") ? "- [x] " : "- [ ] ",
                                 replacementRange: NSRange(location: range.location - token.utf16.count, length: token.utf16.count))
                return
            }
        }
        if text == ">", !hasMarkedText(), range.length == 0, range.location > 0,
           range.location <= source.length, source.character(at: range.location - 1) == 45,
           (range.location == 1 || source.character(at: range.location - 2) != 45) {
            super.insertText("→", replacementRange: NSRange(location: range.location - 1, length: 1))
            return
        }
        super.insertText(input, replacementRange: replacementRange)
    }

    override func mouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        if isEditable, !hasMarkedText(), let layoutManager, let textContainer {
            let location = characterIndexForInsertion(at: point)
            let source = string as NSString
            if location <= source.length {
                let line = source.paragraphRange(for: NSRange(location: location, length: 0))
                if let item = NoteMarker(source.substring(with: line)), let checked = item.checkbox {
                    let range = NSRange(location: line.location + item.indent.utf16.count, length: item.marker.utf16.count)
                    let glyphs = layoutManager.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
                    let bounds = layoutManager.boundingRect(forGlyphRange: glyphs, in: textContainer)
                        .offsetBy(dx: textContainerOrigin.x, dy: textContainerOrigin.y)
                    if bounds.insetBy(dx: -2, dy: -2).contains(point) {
                        insertText(checked ? "- [ ]" : "- [x]", replacementRange: range)
                        return
                    }
                }
            }
        }
        super.mouseDown(with: event)
    }

    private func currentItem() -> (NoteMarker, NSRange, Bool)? {
        let cursor = selectedRange()
        guard cursor.length == 0, !hasMarkedText() else { return nil }
        let source = string as NSString
        let range = source.paragraphRange(for: cursor)
        let line = source.substring(with: range)
        guard let item = NoteMarker(line) else { return nil }
        let prefix = NSRange(location: range.location, length: item.prefix.utf16.count)
        guard cursor.location >= NSMaxRange(prefix) else { return nil }
        return (item, prefix, line.dropFirst(item.prefix.count).allSatisfy { $0.isWhitespace })
    }

    override func insertNewline(_ sender: Any?) {
        guard let (item, prefix, empty) = currentItem() else { return super.insertNewline(sender) }
        if empty {
            insertText("", replacementRange: prefix)
        } else {
            insertText("\n" + item.next, replacementRange: selectedRange())
        }
    }

    override func deleteBackward(_ sender: Any?) {
        guard let (_, prefix, _) = currentItem(), selectedRange().location == NSMaxRange(prefix)
        else { return super.deleteBackward(sender) }
        insertText("", replacementRange: prefix)
    }

    func toggleList(numbered: Bool) {
        guard isEditable, !hasMarkedText() else { return }
        window?.makeFirstResponder(self)
        let source = string as NSString
        let selection = selectedRange()
        var range = source.paragraphRange(for: selection)
        while range.length > 0 && [10, 13].contains(source.character(at: NSMaxRange(range) - 1)) {
            range.length -= 1
        }
        let lines = source.substring(with: range).components(separatedBy: "\n")
        let remove = lines.allSatisfy { line in
            guard let item = NoteMarker(line) else { return false }
            return (item.number != nil) == numbered
        }
        let updated = lines.enumerated().map { index, line in
            let item = NoteMarker(line)
            let indent = item?.indent ?? String(line.prefix { $0 == " " || $0 == "\t" })
            let marker = remove ? "" : (numbered ? "\(index + 1). " : "- ")
            return indent + marker + line.dropFirst(item?.prefix.count ?? indent.count)
        }.joined(separator: "\n")
        insertText(updated, replacementRange: range)
        if selection.length > 0 {
            setSelectedRange(NSRange(location: range.location, length: updated.utf16.count))
        } else {
            let offset = selection.location + updated.utf16.count - range.length
            let minimum = range.location + (NoteMarker(updated)?.prefix.utf16.count ?? 0)
            setSelectedRange(NSRange(location: max(offset, minimum), length: 0))
        }
    }
}

struct MeetingNotesEditor: NSViewRepresentable {
    let model: MeetingWidget

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        let text = MeetingNoteText(frame: .zero)
        text.isRichText = false
        text.allowsUndo = true
        text.drawsBackground = false
        text.isVerticallyResizable = true
        text.isHorizontallyResizable = false
        text.autoresizingMask = [.width]
        text.textContainerInset = NSSize(width: 13, height: 12)
        text.textContainer?.lineFragmentPadding = 0
        text.textContainer?.widthTracksTextView = true
        text.setAccessibilityLabel("Personal meeting notes")
        text.model = model
        model.noteEditor = text
        text.string = model.note
        text.formatNotes()
        scroll.documentView = text
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let text = scroll.documentView as? MeetingNoteText else { return }
        if text.isEditable == model.saving { text.isEditable = !model.saving }
        if text.string != model.note && !text.hasMarkedText() {
            text.string = model.note
            text.formatNotes()
        }
    }

    static func dismantleNSView(_ scroll: NSScrollView, coordinator: ()) {
        if let text = scroll.documentView as? MeetingNoteText {
            text.model?.editingNote = false
            text.model = nil
        }
    }
}

struct MeetingPanel: View {
    @ObservedObject var model: MeetingWidget
    @FocusState private var focused: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private func statusLabel(_ notice: MeetingNotice) -> some View {
        HStack(spacing: 2) {
            Text(notice.label).lineLimit(1)
            if notice.working == true {
                TimelineView(.periodic(from: .now, by: 0.35)) { tick in
                    let count = reduceMotion ? 3 : Int(tick.date.timeIntervalSinceReferenceDate / 0.35) % 3 + 1
                    Text(String(repeating: ".", count: count)).frame(width: 13, alignment: .leading)
                }.accessibilityHidden(true)
            }
        }
    }

    private var latest: MeetingLine? { model.snapshot.partials.last ?? model.snapshot.lines.last }

    @ViewBuilder private func speakerButton(_ item: MeetingLine) -> some View {
        if item.speaker == "Call" {
            Button { model.chooseSpeaker(at: item.time) } label: {
                HStack(spacing: 3) {
                    Text(model.displayName(item)).lineLimit(1).truncationMode(.tail)
                    Image(systemName: "chevron.down").font(.system(size: 8))
                }
            }.buttonStyle(.plain)
        } else { Text(model.displayName(item)) }
    }

    private func line(_ item: MeetingLine) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("\(model.displayName(item))  ·  \(item.time)").font(BrainzFont.font(11)).foregroundStyle(.secondary)
            Text(item.text).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private var liveStatus: String? {
        if !model.status.isEmpty { return model.status }
        if model.snapshot.lines.isEmpty && model.snapshot.partials.isEmpty { return "Listening" }
        return nil
    }

    var body: some View {
        let compact = model.compact
        let showTip = compact ? model.check == nil && model.autoStop == nil : model.page != .suggestions
        VStack(spacing: compact ? 5 : 12) {
            HStack(spacing: compact ? 4 : 10) {
                recordingDot
                Text(model.paused ? "Paused" : model.elapsed)
                    .font(BrainzFont.font(13, .medium).monospacedDigit())
                    .foregroundStyle(model.paused ? .secondary : .primary)
                    .fixedSize()
                if compact && model.micOnly {
                    Text("Mic only").font(BrainzFont.font(11, .medium)).foregroundStyle(.orange).fixedSize()
                }
                if compact, showTip, let notice = model.notice {
                    statusLabel(notice)
                        .font(BrainzFont.font(12, .semibold)).lineLimit(1)
                        .foregroundStyle(Color.accentColor)
                } else if !model.compact {
                    HStack(spacing: 5) {
                        Image(systemName: "pencil").foregroundStyle(.secondary).accessibilityHidden(true)
                        TextField("Add title", text: $model.title)
                            .textFieldStyle(.plain).focused($focused)
                            .accessibilityLabel("Meeting title").accessibilityIdentifier("meeting-title")
                            .onSubmit { focused = false }
                            .onChange(of: model.title) { _, title in
                                if title.count > 120 { model.title = String(title.prefix(120)) }
                            }
                    }
                    .padding(.horizontal, 7).padding(.vertical, 4)
                    .background(.primary.opacity(0.07), in: RoundedRectangle(cornerRadius: 6))
                    .disabled(model.saving)
                }
                Spacer(minLength: 0)
                if !model.compact, let brief = model.brief {
                    Button(model.briefFailed ? "Retry brief" : brief.title) {
                        model.requestBrief()
                    }
                    .controlSize(.small)
                    .fixedSize()
                    .disabled(model.saving)
                    
                    .accessibilityIdentifier("meeting-brief")
                }
                if !compact { iconButton("star", label: "Flag this moment") { model.flag() } }
                meters
                iconButton(model.paused ? "play.fill" : "pause.fill",
                           label: model.paused ? "Resume recording" : "Pause recording") { model.togglePause() }
                Button { model.requestStop() } label: {
                    Label(model.saving ? "Saving…" : "Stop", systemImage: "stop.fill")
                }.fixedSize().disabled(model.saving).accessibilityLabel("Stop and save meeting")
            }
            if let deadline = model.deadline {
                Label(deadline.label, systemImage: deadline.seconds > 0 ? "timer" : "alarm.fill")
                    .font(BrainzFont.font(13, .bold).monospacedDigit())
                    .foregroundStyle(.white)
                    .frame(maxWidth: .infinity)
                    .frame(height: 22)
                    .background(Color(red: 0.77, green: 0.09, blue: 0.12), in: RoundedRectangle(cornerRadius: 6))
                    .accessibilityLabel("Scheduled meeting time, \(deadline.label)")
                    .accessibilityIdentifier("meeting-deadline")
            }
            if let stop = model.autoStop {
                HStack(spacing: 8) {
                    Text("\(stop.reason) · saving in \(stop.seconds)s")
                        .font(BrainzFont.font(12)).lineLimit(1)
                    Spacer(minLength: 0)
                    Button("Keep recording") { model.keepRecording() }.controlSize(.small)
                }
            } else if let check = model.check {
                Label(check, systemImage: "exclamationmark.triangle.fill")
                    .font(BrainzFont.font(12)).lineLimit(2).foregroundStyle(.orange)
                    .fixedSize(horizontal: false, vertical: compact)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            if showTip, let notice = model.notice {
                VStack(alignment: .leading, spacing: 3) {
                    if !model.compact {
                        statusLabel(notice)
                            .font(BrainzFont.font(12, .semibold)).foregroundStyle(Color.accentColor).lineLimit(1)
                    }
                    Text(notice.excerpt).font(BrainzFont.font(12))
                        .lineLimit(compact ? 2 : 3).fixedSize(horizontal: false, vertical: compact)
                        .textSelection(.enabled)
                }.frame(maxWidth: .infinity, alignment: .leading)
            }
            if !model.compact {
                Picker("Recording details", selection: $model.page) {
                    ForEach(MeetingPage.allCases, id: \.self) { page in
                        Text(page == .suggestions && !model.suggestions.isEmpty ? "Tips \(model.suggestions.count)" : page.rawValue).tag(page) }
                }.pickerStyle(.segmented).labelsHidden()
                if let warning = model.snapshot.warning, model.page != .transcript {
                    Text(warning).font(BrainzFont.font(11)).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading)
                }
                switch model.page {
                case .suggestions:
                    HStack {
                        Text("Suggestions").font(BrainzFont.font(12, .semibold))
                        Spacer()
                        if model.historyError { Button("Retry saving") { model.saveSuggestions() } }
                        else { Text("Only on this Mac").foregroundStyle(.secondary) }
                    }
                    if model.suggestions.isEmpty {
                        Text("Questions and suggestions will stay here during the call.")
                            .foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
                    } else {
                        ScrollView {
                            LazyVStack(spacing: 8) {
                                ForEach(model.suggestions.reversed()) { tip in
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text("\(tip.time) · \(tip.notice.label)")
                                            .font(BrainzFont.font(11, .semibold)).foregroundStyle(.secondary)
                                        Text(tip.notice.excerpt).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                                    }.padding(10).frame(maxWidth: .infinity, alignment: .leading)
                                        .background(.primary.opacity(0.05), in: RoundedRectangle(cornerRadius: 8))
                                }
                            }
                        }
                    }
                case .notes:
                    notesPanel
                case .transcript:
                    HStack(spacing: 6) {
                        Text("Live transcript").font(BrainzFont.font(12, .semibold))
                        Spacer()
                        if let note = model.snapshot.warning ?? liveStatus {
                            Text(note).font(BrainzFont.font(11)).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                    Group {
                        let rows = TranscriptRow.rows(model.snapshot)
                        if rows.isEmpty {
                            Text("Speech appears here as people talk.")
                                .foregroundStyle(.secondary).frame(maxWidth: .infinity, maxHeight: .infinity)
                        } else {
                            LiveTranscriptText(rows: rows, speakers: model.speakers, assign: model.chooseSpeaker)
                        }
                    }
                    .background(.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 10))
                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.primary.opacity(0.08)))
                case .highlights:
                    let items = MeetingSignals.highlights((model.snapshot.lines + model.snapshot.partials).map(\.text))
                    ScrollView {
                        VStack(alignment: .leading, spacing: 12) {
                            Text("Decisions and next steps · From captions").font(BrainzFont.font(11)).foregroundStyle(.secondary)
                            if items.isEmpty { Text("No clear decisions or requests yet.").foregroundStyle(.secondary) }
                            ForEach(items, id: \.self) { item in Text("• " + item).textSelection(.enabled) }
                        }.frame(maxWidth: .infinity, alignment: .leading)
                    }
                case .shots:
                    if model.publishMeeting {
                        Toggle("Include screenshots, including automatic captures", isOn: $model.shareShots)
                            .toggleStyle(.checkbox).font(BrainzFont.font(12)).disabled(model.saving)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if model.shots.isEmpty {
                        Text("Choose a screen area to save with this meeting.")
                            .font(BrainzFont.font(12)).foregroundStyle(.secondary)
                    }
                    ScrollView {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: 120))]) {
                            ForEach(model.shots, id: \.self) { url in
                                if let image = NSImage(contentsOf: url) {
                                    Button { NSWorkspace.shared.open(url) } label: {
                                        Image(nsImage: image).resizable().scaledToFit().frame(height: 84)
                                    }.buttonStyle(.plain).accessibilityLabel("Open \(url.lastPathComponent)")
                                }
                            }
                        }
                    }
                    shotButton
                }
                if let name = model.brainName {
                    Toggle(isOn: $model.shareMeeting) {
                        Text("Share notes and transcript with \(name) on stop")
                            .lineLimit(2).font(BrainzFont.font(12))
                    }
                    .toggleStyle(.checkbox).disabled(model.saving)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                HStack(spacing: 12) {
                    Button(model.dropped ? "Last 5 minutes removed" : "Remove last 5 minutes") { model.dropRecent() }
                        .buttonStyle(.borderless).disabled(model.saving || model.dropped)
                    Button("Copy recording notice") { model.copyRecordingNotice() }
                        .buttonStyle(.borderless).disabled(model.saving)
                    Spacer(minLength: 0)
                }.font(BrainzFont.font(11.5)).foregroundStyle(.secondary)
            }
        }
        .font(BrainzFont.font(13))
        .onChange(of: focused) { _, editing in model.editingTitle = editing }
        .onChange(of: model.compactSize) { _, _ in model.fitCompactPanel() }
        .padding(.horizontal, compact ? 9 : 14).padding(.vertical, compact ? 5 : 14)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: compact ? .center : .top)
        .background(Color(nsColor: .windowBackgroundColor))
        .overlay {
            if let deadline = model.deadline {
                let pulse = deadline.pulse && !reduceMotion
                TimelineView(.animation(minimumInterval: 1 / 20, paused: !pulse)) { tick in
                    let wave = sin(tick.date.timeIntervalSinceReferenceDate * 2 * .pi)
                    RoundedRectangle(cornerRadius: 15)
                        .strokeBorder(Color.red, lineWidth: pulse ? 3 : 2)
                        .opacity(pulse ? 0.62 + 0.38 * wave : 0.85)
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
        }
        .ignoresSafeArea()
        .onHover { model.hover($0) }
    }

    /// Breathes while recording, holds still when paused or with Reduce Motion.
    private var recordingDot: some View {
        TimelineView(.animation(minimumInterval: 1 / 15, paused: reduceMotion || model.paused)) { tick in
            let phase = reduceMotion || model.paused ? 1 : (sin(tick.date.timeIntervalSinceReferenceDate * 2.4) + 1) / 2
            Circle().fill(model.paused ? Color.secondary : Color.red)
                .frame(width: 8, height: 8)
                .opacity(0.55 + 0.45 * phase)
        }.accessibilityHidden(true)
    }

    /// Two small bars: you, then the call. A flat call bar with a mic-only
    /// recording is shown hollow, so it's plain the call isn't captured.
    private var meters: some View {
        HStack(alignment: .bottom, spacing: 3) {
            meter(model.micLevel, hollow: false)
            meter(model.callLevel, hollow: model.micOnly)
        }
        .frame(height: 14)
        .accessibilityElement()
        .accessibilityLabel(model.micOnly ? "Recording your mic only" : "Recording you and the call")
    }

    private func meter(_ level: Float, hollow: Bool) -> some View {
        let height = 3 + 11 * CGFloat(model.paused ? 0 : level)
        return Capsule()
            .fill(hollow ? Color.clear : Color.primary.opacity(0.55))
            .overlay(Capsule().strokeBorder(Color.primary.opacity(hollow ? 0.35 : 0), lineWidth: 1))
            .frame(width: 4, height: height)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.12), value: height)
    }

    private func iconButton(_ symbol: String, label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol).imageScale(.small).frame(width: 22, height: 22).contentShape(Rectangle())
        }
        .buttonStyle(.borderless).foregroundStyle(.secondary)
        .accessibilityLabel(label).disabled(model.saving)
    }

    private var notesPanel: some View {
        VStack(spacing: 9) {
            if let latest {
                HStack(spacing: 6) {
                    Image(systemName: "waveform").imageScale(.small)
                    speakerButton(latest).fontWeight(.medium)
                    Text(String(latest.text.suffix(160))).truncationMode(.head)
                }
                .font(BrainzFont.font(12)).lineLimit(1).foregroundStyle(.secondary)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            MeetingNotesEditor(model: model)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(.primary.opacity(0.045), in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.primary.opacity(0.08)))
                .overlay(alignment: .topLeading) {
                    if model.note.isEmpty {
                        Text("Add a note…").font(BrainzFont.font(14)).foregroundStyle(.tertiary)
                            .padding(13).allowsHitTesting(false)
                    }
                }
            HStack(spacing: 8) {
                listButton(numbered: false)
                listButton(numbered: true)
                Divider().frame(height: 14)
                if model.saveError { Button("Retry saving") { model.flush() } }
                else { Text("Autosaves locally").font(BrainzFont.font(11)).foregroundStyle(.secondary) }
                Spacer(minLength: 0)
                shotButton
            }
        }
    }

    private func listButton(numbered: Bool) -> some View {
        let title = numbered ? "Numbered list" : "Bulleted list"
        return Button {
            model.noteEditor?.toggleList(numbered: numbered)
        } label: {
            Image(systemName: numbered ? "list.number" : "list.bullet")
                .frame(width: 24, height: 24).contentShape(Rectangle())
        }
        .buttonStyle(.borderless).foregroundStyle(.secondary)
        .accessibilityLabel(title).disabled(model.saving)
    }

    var shotButton: some View {
        Button { model.capture() } label: {
            Label(model.shotError ? "Retry screenshot" : "Screenshot", systemImage: "camera")
        }.disabled(model.capturing || model.saving)
    }
}

// Pin the chosen workspace at confirmation. A later workspace switch or
// replacement of the directory must never redirect a recording.
final class BrainDestination {
    let root: URL
    let directory: Int32

    init?(_ root: URL) {
        self.root = root
        directory = open(root.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        if directory < 0 { return nil }
    }
    deinit { if directory >= 0 { close(directory) } }

    private func subfolder(_ name: String, parent: Int32) throws -> Int32 {
        guard mkdirat(parent, name, 0o700) == 0 || errno == EEXIST else { throw CaptureError.invalidWorkspace }
        let fd = openat(parent, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { throw CaptureError.invalidWorkspace }
        return fd
    }

    private func publish(_ text: String, in parent: Int32, name: String) throws {
        try publish(data: Data(text.utf8), in: parent, name: name)
    }

    private func publish(data: Data, in parent: Int32, name: String) throws {
        let temp = ".brainz-\(UUID().uuidString).tmp"
        let fd = openat(parent, temp, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw CaptureError.invalidWorkspace }
        defer { unlinkat(parent, temp, 0) }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        try file.write(contentsOf: data)
        try file.synchronize()
        try file.close()
        guard linkat(parent, temp, parent, name, 0) == 0 else { throw CaptureError.invalidWorkspace }
    }

    /// The exact files written to the Brain, kept so a later transcript pass
    /// can tell whether the user has edited them since.
    struct Rendered: Codable, Equatable {
        let name: String
        let note: String
        let transcript: String?
        /// Screenshot files copied beside the note, so a later transcript
        /// pass renders the same links.
        var shots: [String]? = nil
        /// The other people on the invite, so the transcript pass keeps
        /// their names.
        var guests: [String]? = nil
    }

    /// The other people on the call, from the calendar invite Brainz passed.
    static var guests: [String] {
        (ProcessInfo.processInfo.environment["BRAINZ_MEETING_GUESTS"] ?? "")
            .split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }.prefix(12).map { String($0) }
    }

    /// Who "Call" is in the transcript: the one guest's name on a one-to-one
    /// call, otherwise "Call".
    static func callLabel(_ guests: [String]) -> String {
        guests.count == 1 ? guests[0] : "Call"
    }

    // Map the original PNG instead of decoding and recompressing every shot at Stop.
    static func brainImage(_ url: URL) -> Data? {
        guard regular(url), let data = try? Data(contentsOf: url, options: .mappedIfSafe),
              let source = CGImageSourceCreateWithData(data as CFData, nil),
              CGImageSourceGetCount(source) == 1 else { return nil }
        if CGImageSourceGetType(source) as String? == "public.png" { return data }
        guard let image = CGImageSourceCreateImageAtIndex(source, 0, nil) else { return nil }
        return NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
    }

    /// Puts names in place of "Speaker N" in a meeting's Brain transcript.
    func renameSpeakers(note name: String, transform: (String) -> String) throws {
        guard !name.contains("/"), name.hasSuffix(".md") else { return }
        try verify()
        let meetings = try subfolder("meetings", parent: directory)
        defer { close(meetings) }
        let transcripts = try subfolder("transcripts", parent: meetings)
        defer { close(transcripts) }
        guard let text = read(name, in: transcripts) else { return }
        let next = transform(text)
        if next != text { try replace(next, in: transcripts, name: name) }
    }

    private func replace(_ text: String, in parent: Int32, name: String) throws {
        let temp = ".brainz-\(UUID().uuidString).tmp"
        let fd = openat(parent, temp, O_CREAT | O_EXCL | O_WRONLY | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else { throw CaptureError.invalidWorkspace }
        defer { unlinkat(parent, temp, 0) }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        try file.write(contentsOf: Data(text.utf8))
        try file.synchronize()
        try file.close()
        guard renameat(parent, temp, parent, name) == 0 else { throw CaptureError.invalidWorkspace }
    }

    private func read(_ name: String, in parent: Int32) -> String? {
        let fd = openat(parent, name, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { return nil }
        let file = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        return (try? file.readToEnd()).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }

    private func verify() throws {
        var original = stat(), current = stat()
        guard fstat(directory, &original) == 0, lstat(root.path, &current) == 0,
              original.st_dev == current.st_dev, original.st_ino == current.st_ino else {
            throw CaptureError.invalidWorkspace
        }
    }

    /// Nil when there is nothing to keep: no notes typed and no captions.
    func save(entry: Entry, title: String, notes: String, lines: [MeetingLine]) throws -> String? {
        try saveRendered(entry: entry, title: title, notes: notes, lines: lines)?.name
    }

    func saveRendered(entry: Entry, title: String, notes: String, lines: [MeetingLine],
                      shots: [URL] = [], guests: [String] = BrainDestination.guests) throws -> Rendered? {
        let images = shots.prefix(40).enumerated().compactMap { index, url in
            Self.brainImage(url).map { ("Screenshot-\(index + 1).png", $0) }
        }
        guard let rendered = render(entry: entry, title: title, notes: notes, lines: lines,
                                    shots: images.map(\.0), guests: guests) else { return nil }
        try verify()
        let meetings = try subfolder("meetings", parent: directory)
        defer { close(meetings) }
        if !images.isEmpty {
            let screenshots = try subfolder("screenshots", parent: meetings)
            defer { close(screenshots) }
            let own = try subfolder(String(rendered.name.dropLast(3)), parent: screenshots)
            defer { close(own) }
            for (name, data) in images { try publish(data: data, in: own, name: name) }
        }
        if let transcript = rendered.transcript {
            let transcripts = try subfolder("transcripts", parent: meetings)
            defer { close(transcripts) }
            try publish(transcript, in: transcripts, name: rendered.name)
        }
        try publish(rendered.note, in: meetings, name: rendered.name)
        return rendered
    }

    /// Swaps the live captions saved at Stop for the full transcript. A file
    /// the user has changed since is left alone, as My Man does.
    func upgrade(entry: Entry, title: String, notes: String, lines: [MeetingLine],
                 previous: Rendered?) throws -> Rendered? {
        guard let previous else { return try saveRendered(entry: entry, title: title, notes: notes, lines: lines) }
        guard let next = render(entry: entry, title: title, notes: notes, lines: lines, shots: previous.shots ?? [],
                                guests: previous.guests ?? []),
              next.name == previous.name else { return previous }
        try verify()
        let meetings = try subfolder("meetings", parent: directory)
        defer { close(meetings) }
        if let transcript = next.transcript {
            let transcripts = try subfolder("transcripts", parent: meetings)
            defer { close(transcripts) }
            let current = read(next.name, in: transcripts)
            if current == nil || current == previous.transcript {
                try replace(transcript, in: transcripts, name: next.name)
            }
        }
        if read(next.name, in: meetings) == previous.note {
            try replace(next.note, in: meetings, name: next.name)
        }
        return next
    }

    private func render(entry: Entry, title: String, notes: String, lines: [MeetingLine],
                        shots: [String] = [], guests: [String] = []) -> Rendered? {
        let notes = notes.trimmingCharacters(in: .whitespacesAndNewlines)
        if notes.isEmpty && lines.isEmpty && shots.isEmpty { return nil }
        let safeTitle = title.split(whereSeparator: \.isWhitespace).joined(separator: " ").prefix(120)
        let heading = safeTitle.isEmpty ? "Meeting" : String(safeTitle)
        let slug = heading.lowercased().split(whereSeparator: { !$0.isLetter && !$0.isNumber })
            .joined(separator: "-").unicodeScalars.prefix(34)
        let day = DateFormatter()
        day.locale = Locale(identifier: "en_US_POSIX")
        day.dateFormat = "yyyy-MM-dd-HHmm"
        let stamp = day.string(from: formatter.date(from: entry.captured) ?? Date())
        let name = "\(stamp)-\(slug.isEmpty ? "meeting" : String(slug))-\(entry.id.uuidString.prefix(8)).md"
        let metadata = "---\nbrainz_capture: \(entry.id.uuidString)\nrecorded: \(entry.captured)\n---\n\n"
        var note = metadata + "# \(heading)\n\n"
        if !guests.isEmpty { note += "With " + guests.joined(separator: ", ") + "\n\n" }
        if !lines.isEmpty { note += "[Open transcript](transcripts/\(name))\n\n" }
        if !notes.isEmpty { note += "## My notes\n\n\(notes)\n\n" }
        if !shots.isEmpty {
            let folder = "screenshots/" + name.dropLast(3)
            note += "## Screenshots\n\n" + shots.map { "![\($0.dropLast(4))](\(folder)/\($0))" }
                .joined(separator: "\n") + "\n\n"
        }
        let highlights = MeetingSignals.highlights(lines.map(\.text))
        if !highlights.isEmpty {
            note += "## Highlights from captions\n\n" + highlights.map { "> " + $0 }.joined(separator: "\n\n") + "\n"
        }
        let kept: [String]? = shots.isEmpty ? nil : shots
        let people: [String]? = guests.isEmpty ? nil : guests
        guard !lines.isEmpty else { return Rendered(name: name, note: note, transcript: nil, shots: kept, guests: people) }
        let call = Self.callLabel(guests)
        var transcript = metadata + "# \(heading) · Transcript\n\n[Meeting notes](../\(name))\n\n"
        for line in TranscriptText.paragraphs(lines, oneGuest: guests.count == 1) {
            let quote = line.text.split(whereSeparator: \.isNewline).joined(separator: " ")
            let speaker = line.speaker == "Call" ? call : line.speaker
            transcript += "> **\(line.time) · \(speaker)**  \(quote)\n\n"
        }
        return Rendered(name: name, note: note, transcript: transcript, shots: kept, guests: people)
    }
}

/// The whole call transcribed once it ends, on this Mac. Live captions
/// depend on Speech Recognition access and an older recognizer that can
/// quietly hear nothing; this pass reads the saved audio itself.
/// Voices on the call track, from the brainz-speakers helper beside this
/// one (FluidAudio, on this Mac), named from the voice library and the
/// invite. Your own voice is the microphone track, always "You".
enum Speakers {
    struct Segment: Codable, Equatable { let speaker: String; let start: Double; let end: Double }
    struct Analysis: Codable, Equatable {
        var segments: [Segment]
        var voices: [String: [Float]]
    }

    /// Same voice measured ~0.06 apart in clean clips and up to ~0.38 in
    /// mixed ones; different voices 0.45+.
    static let match: Float = 0.4
    /// The best match must beat the next name by this much.
    static let margin: Float = 0.1
    /// Only close matches refine a stored voice, so it doesn't drift.
    static let reinforce: Float = 0.25
    /// Voices heard for less than this are too short to name or learn.
    static let minimumSeconds = 2.0

    static func analyze(_ audio: URL) -> Analysis? {
        let helper = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
            .deletingLastPathComponent().appendingPathComponent("brainz-speakers")
        guard FileManager.default.isExecutableFile(atPath: helper.path) else { return nil }
        let process = Process()
        process.executableURL = helper
        process.arguments = [audio.path]
        let output = Pipe()
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return nil }
        let watchdog = DispatchWorkItem { if process.isRunning { process.terminate() } }
        DispatchQueue.global().asyncAfter(deadline: .now() + 600, execute: watchdog)
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        watchdog.cancel()
        guard process.terminationStatus == 0 else { return nil }
        return try? JSONDecoder().decode(Analysis.self, from: data)
    }

    static func distance(_ a: [Float], _ b: [Float]) -> Float {
        guard a.count == b.count, !a.isEmpty else { return 2 }
        var dot: Float = 0, left: Float = 0, right: Float = 0
        for index in a.indices {
            dot += a[index] * b[index]; left += a[index] * a[index]; right += b[index] * b[index]
        }
        guard left > 0, right > 0 else { return 2 }
        return 1 - dot / (left.squareRoot() * right.squareRoot())
    }

    /// A voice nobody could name yet, for the "Who was Speaker 2?" card.
    struct Question: Codable, Equatable {
        let label: String
        let embedding: [Float]
        let quote: String
        var candidates: [String]
        var clips: [Clip]? = nil
    }

    struct Clip: Codable, Equatable {
        let start: Double
        let duration: Double
        // Transcript timestamps include the recorder startup delay. Audio starts at zero.
        var turns: [String]? = nil
    }

    // The mix starts with whichever track began first. The speaker analysis
    // starts at the first sample of the call track, which can be later.
    static func clips(for voice: String, segments: [Segment], offset: Double,
                      excluding microphone: [Range<Double>] = []) -> [Clip] {
        let others = segments.compactMap { segment -> Range<Double>? in
            guard segment.speaker != voice, segment.end > segment.start else { return nil }
            return (segment.start + offset)..<(segment.end + offset)
        }
        let blocked = (others + microphone).sorted { $0.lowerBound < $1.lowerBound }
        var choices = [Clip]()
        func offer(_ start: Double, _ end: Double) {
            if end - start >= 1 { choices.append(Clip(start: start, duration: min(5, end - start))) }
        }
        var index = 0
        for segment in segments.filter({ $0.speaker == voice }).sorted(by: { $0.start < $1.start }) {
            var start = max(0, segment.start) + offset
            let end = segment.end + offset
            while index < blocked.count && blocked[index].upperBound <= start { index += 1 }
            for overlap in blocked[index...] {
                if overlap.lowerBound >= end { break }
                offer(start, overlap.lowerBound)
                start = max(start, overlap.upperBound)
                if start >= end { break }
            }
            offer(start, end)
        }
        choices.sort { $0.duration == $1.duration ? $0.start < $1.start : $0.duration > $1.duration }
        guard let first = choices.first else { return [] }
        guard let second = choices.first(where: {
            $0.start >= first.start + first.duration || first.start >= $0.start + $0.duration
        }) else { return [first] }
        return [first, second]
    }

    struct Resolution: Equatable {
        /// A label per phrase, or nil to keep the track's own label.
        var labels: [String]?
        /// Voices to remember: name, fingerprint, and whether you named them.
        var learned: [VoiceLibrary.Learned] = []
        var questions: [Question] = []
    }

    /// Names each voice on the call track. Known voices come from the
    /// library; then, if exactly one voice and one invitee are left, that's
    /// who it is, and Brainz learns them. Everyone else is Speaker 2, 3… and
    /// gets a question with the invitees still unaccounted for.
    static func resolve(_ phrases: [(Double, Double, String)], _ analysis: Analysis?, guests: [String],
                        library: [VoiceLibrary.Profile], mixOffset: Double = 0,
                        microphone: [Range<Double>] = []) -> Resolution {
        guard let analysis else { return Resolution(labels: nil) }
        let owners = phrases.map { start, end, _ -> String? in
            var best: (String, Double)?
            for segment in analysis.segments {
                let overlap = min(end, segment.end) - max(start, segment.start)
                if overlap > 0, overlap > (best?.1 ?? 0) { best = (segment.speaker, overlap) }
            }
            return best?.0
        }
        var heard = [String: Double]()
        for segment in analysis.segments { heard[segment.speaker, default: 0] += segment.end - segment.start }
        var order = [String]()
        for case let voice? in owners where !order.contains(voice) { order.append(voice) }
        let voices = order.filter { (heard[$0] ?? 0) >= minimumSeconds && analysis.voices[$0] != nil }

        // Closest pairs first, one name per voice and one voice per name.
        var named = [String: String]()
        var close = [String: Float]()
        var pairs = [(voice: String, name: String, distance: Float)]()
        for voice in voices {
            guard let print = analysis.voices[voice] else { continue }
            var byName = [String: Float]()
            for profile in library {
                let key = profile.name.lowercased()
                byName[key] = min(byName[key] ?? 2, distance(print, profile.embedding))
            }
            let ranked = byName.sorted { $0.value < $1.value }
            guard let best = ranked.first, best.value < match,
                  ranked.count < 2 || ranked[1].value - best.value >= margin,
                  let profile = library.first(where: { $0.name.lowercased() == best.key }) else { continue }
            pairs.append((voice, profile.name, best.value))
        }
        for pair in pairs.sorted(by: { $0.distance < $1.distance })
            where named[pair.voice] == nil && !named.values.contains(pair.name) {
            named[pair.voice] = pair.name
            close[pair.voice] = pair.distance
        }
        var learned = [VoiceLibrary.Learned]()
        for (voice, name) in named where (close[voice] ?? 1) < reinforce {
            if let print = analysis.voices[voice] { learned.append(.init(name: name, embedding: print, confirmed: false)) }
        }
        let taken = Set(named.values.map { $0.lowercased() })
        var open = guests.filter { !taken.contains($0.lowercased()) }
        let unknown = voices.filter { named[$0] == nil }
        if unknown.count == 1, open.count == 1, let print = analysis.voices[unknown[0]],
           // A stored voice that sounds clearly different says the invite is wrong.
           !library.contains(where: { $0.name.lowercased() == open[0].lowercased() && distance(print, $0.embedding) > 0.6 }) {
            named[unknown[0]] = open[0]
            learned.append(.init(name: open[0], embedding: print, confirmed: false))
            open = []
        }
        if named.isEmpty && voices.count <= 1 { return Resolution(labels: nil) }
        var numbers = [String: String]()
        for voice in order where named[voice] == nil { numbers[voice] = "Speaker \(numbers.count + 2)" }
        let labels = owners.map { voice in voice.flatMap { named[$0] ?? numbers[$0] } ?? "Call" }
        var questions = [Question]()
        for voice in voices where named[voice] == nil {
            guard let label = numbers[voice], let print = analysis.voices[voice] else { continue }
            let said = zip(owners, phrases).filter { $0.0 == voice }.map { $0.1.2 }
            let quote = said.first { $0.split(separator: " ").count >= 5 } ?? said.first ?? ""
            questions.append(Question(label: label, embedding: print, quote: String(quote.prefix(160)),
                                      candidates: Array(open.prefix(4)),
                                      clips: clips(for: voice, segments: analysis.segments, offset: mixOffset,
                                                   excluding: microphone)))
        }
        return Resolution(labels: labels, learned: learned, questions: questions)
    }

    /// Kept old name: labels only, for callers that don't learn.
    static func label(_ phrases: [(Double, Double, String)], _ segments: [Segment]) -> [String]? {
        var voices = [String: [Float]]()
        for segment in segments { voices[segment.speaker] = [1] }
        return resolve(phrases, Analysis(segments: segments, voices: voices), guests: [], library: []).labels
    }
}

/// The voices Brainz has learned, on this Mac only:
/// ~/Library/Application Support/Brainz/Voices.json, readable only by you.
/// Each is a name and a fingerprint, never audio.
struct VoiceLibrary {
    struct Profile: Codable, Equatable {
        var name: String
        var embedding: [Float]
        var samples: Int
        /// You named this voice; inferred ones never replace it.
        var confirmed: Bool
        var updated: Date
    }

    struct Learned: Equatable {
        let name: String
        let embedding: [Float]
        let confirmed: Bool
    }

    let url: URL
    var profiles: [Profile]

    static var standard: URL {
        FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Brainz/Voices.json")
    }

    static func load(_ url: URL = standard) -> VoiceLibrary {
        let profiles = regular(url) ? (try? JSONDecoder().decode([Profile].self, from: Data(contentsOf: url))) : nil
        return VoiceLibrary(url: url, profiles: profiles ?? [])
    }

    mutating func learn(_ learned: Learned, now: Date = Date()) {
        let name = learned.name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, name.count <= 80, !name.hasPrefix("Speaker "), name != "Call", name != "You",
              learned.embedding.count >= 64, learned.embedding.allSatisfy(\.isFinite) else { return }
        if let index = profiles.firstIndex(where: { $0.name.lowercased() == name.lowercased() }) {
            var profile = profiles[index]
            // An inferred guess never moves a voice you named far from itself.
            if profile.confirmed && !learned.confirmed && Speakers.distance(profile.embedding, learned.embedding) > Speakers.match {
                return
            }
            let weight = Float(min(profile.samples, 10))
            var mixed = zip(profile.embedding, learned.embedding).map { $0 * weight + $1 }
            if mixed.count != learned.embedding.count { mixed = learned.embedding }
            let length = mixed.reduce(0) { $0 + $1 * $1 }.squareRoot()
            profile.embedding = length > 0 ? mixed.map { $0 / length } : learned.embedding
            profile.samples += 1
            profile.confirmed = profile.confirmed || learned.confirmed
            profile.updated = now
            profiles[index] = profile
        } else {
            profiles.append(Profile(name: name, embedding: learned.embedding, samples: 1,
                                    confirmed: learned.confirmed, updated: now))
        }
    }

    func save() throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(profiles).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }
}

/// The voices in one meeting still waiting for a name, beside its audio:
/// Voices.json in the capture folder. The Brainz menu asks about them.
struct VoiceQuestions: Codable {
    static let file = "Voices.json"
    var title: String
    var questions: [Speakers.Question]

    func store(in folder: URL) throws {
        let url = folder.appendingPathComponent(Self.file)
        if questions.isEmpty {
            if regular(url) { try FileManager.default.removeItem(at: url) }
            return
        }
        try JSONEncoder().encode(self).write(to: url, options: .atomic)
        try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }

    static func load(_ folder: URL) -> VoiceQuestions? {
        let url = folder.appendingPathComponent(file)
        guard regular(url), let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(VoiceQuestions.self, from: data)
    }

    /// Records your answer and works out what else it settles: the name
    /// leaves the other questions' choices, and a last voice with one name
    /// left is that person. Returns every label → name it decided.
    mutating func answer(_ label: String, name: String, library: inout VoiceLibrary) -> [(String, String)] {
        guard let index = questions.firstIndex(where: { $0.label == label }) else { return [] }
        let question = questions.remove(at: index)
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return [] }
        library.learn(.init(name: name, embedding: question.embedding, confirmed: true))
        var renamed = [(label, name)]
        for position in questions.indices {
            questions[position].candidates.removeAll { $0.lowercased() == name.lowercased() }
        }
        if question.candidates.contains(name), questions.count == 1, questions[0].candidates.count == 1 {
            let last = questions.removeFirst()
            library.learn(.init(name: last.candidates[0], embedding: last.embedding, confirmed: false))
            renamed.append((last.label, last.candidates[0]))
        }
        return renamed
    }
}

enum TranscriptText {
    /// Your own spellings for words speech recognition gets wrong, from
    /// `[transcript_words]` in the Brain's brainz.toml, passed in by Brainz
    /// as JSON: {"heard": "Preferred"}. Kept to 100 short entries.
    static var corrections: [String: String] {
        guard let json = ProcessInfo.processInfo.environment["BRAINZ_TRANSCRIPT_WORDS"],
              json.utf8.count <= 16_000,
              let object = try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: String] else { return [:] }
        var kept = [String: String]()
        for (heard, preferred) in object.sorted(by: { $0.key < $1.key }).prefix(100) {
            let heard = heard.trimmingCharacters(in: .whitespaces), preferred = preferred.trimmingCharacters(in: .whitespaces)
            if !heard.isEmpty, !preferred.isEmpty, heard.count <= 60, preferred.count <= 60 { kept[heard] = preferred }
        }
        return kept
    }

    /// Replaces each heard phrase, as whole words in any case, where its
    /// words may also run together or be hyphenated ("acme labs",
    /// "acme-labs", "acmelabs").
    static func normalized(_ text: String, _ corrections: [String: String]) -> String {
        var text = text
        for (heard, preferred) in corrections.sorted(by: { $0.key.count > $1.key.count }) {
            let words = heard.split(whereSeparator: { $0 == " " || $0 == "-" })
                .map { NSRegularExpression.escapedPattern(for: String($0)) }
            guard !words.isEmpty else { continue }
            let pattern = "\\b" + words.joined(separator: "[ -]?") + "\\b"
            text = text.replacingOccurrences(of: pattern, with: NSRegularExpression.escapedTemplate(for: preferred),
                                             options: [.caseInsensitive, .regularExpression])
        }
        return text
    }

    static func seconds(_ time: String) -> Int? {
        let parts = time.split(separator: ":")
        guard parts.count == 2, let minute = Int(parts[0]), let second = Int(parts[1]),
              (0...100_000).contains(minute), (0..<60).contains(second) else { return nil }
        return minute * 60 + second
    }

    // Keep short pauses together without crossing a speaker change or
    // manufacturing a single turn from unidentified people on a group call.
    static func paragraphs(_ lines: [MeetingLine], oneGuest: Bool) -> [MeetingLine] {
        var turns: [MeetingLine] = []
        var previous: Int?
        for line in lines {
            let time = seconds(line.time)
            defer { previous = time }
            guard let last = turns.last, last.speaker == line.speaker, last.voiceClip == line.voiceClip,
                  oneGuest || line.speaker != "Call",
                  let time, let previous, let start = seconds(last.time),
                  (0...8).contains(time - previous), time - start <= 24,
                  last.text.count + line.text.count < 360 else {
                turns.append(line)
                continue
            }
            turns[turns.count - 1] = MeetingLine(speaker: last.speaker, time: last.time,
                                                text: last.text + " " + line.text, voiceClip: line.voiceClip)
        }
        return turns
    }

    static func counts(_ lines: [MeetingLine]) -> [String: Int] {
        var totals: [String: Int] = [:]
        for line in lines {
            totals[line.speaker == "Me" ? "Me" : "Call", default: 0] += line.text.split(whereSeparator: \.isWhitespace).count
        }
        return totals
    }

    static func coversLive(_ final: [MeetingLine], _ live: [String: Int]) -> Bool {
        let totals = counts(final)
        return live.allSatisfy { key, count in
            count <= 0 || (totals[key, default: 0] > 0 && totals[key, default: 0] >= count / 2)
        }
    }
}

enum CallTranscript {
    static var available: Bool {
        if #available(macOS 26.0, *) { return true }
        return false
    }

    /// One saved track: its file in the capture folder and where it starts,
    /// in seconds from the start of the meeting.
    struct Source: Codable, Equatable {
        let speaker: String
        let file: String
        let offset: Double
    }

    /// Throws when a track could not be transcribed, so the caller can retry.
    /// With a library, names the call's voices, learns the ones it's sure
    /// of, and leaves Voices.json in the folder for the rest. Nothing is
    /// learned unless every track transcribed.
    static func lines(_ sources: [Source], in folder: URL, guests: [String] = [], title: String = "",
                      voices: VoiceLibrary? = nil,
                      corrections: [String: String] = [:], speakers: SpeakerLabels = SpeakerLabels()) async throws -> [MeetingLine] {
        guard #available(macOS 26.0, *) else { return [] }
        var lines = [(Double, MeetingLine)]()
        var resolution: Speakers.Resolution?
        let first = sources.map(\.offset).min() ?? 0
        var microphone = [Range<Double>]()
        for source in sources.sorted(by: { $0.speaker == "Me" && $1.speaker != "Me" }) {
            let url = folder.appendingPathComponent(source.file)
            guard !source.file.contains("/"), regular(url) else { throw CaptureError.badAudio }
            do {
                let phrases = try await transcribe(url)
                // The call side can hold several people on one track: name
                // each voice when the separation helper tells them apart.
                var labels: [String]?
                let mixOffset = source.offset - first
                if source.speaker == "Me" {
                    for (start, end, _) in phrases where end > start {
                        microphone.append((mixOffset + start)..<(mixOffset + end))
                    }
                } else if source.speaker == "Call" && speakers.all == nil {
                    let resolved = Speakers.resolve(phrases, Speakers.analyze(url), guests: guests,
                                                    library: voices?.profiles ?? [], mixOffset: mixOffset, microphone: microphone)
                    labels = resolved.labels
                    resolution = resolved
                }
                for (index, (offset, end, text)) in phrases.enumerated() {
                    let at = source.offset + offset
                    let override = source.speaker == "Call" ? speakers.name(at: clock(at)) : nil
                    let speaker = override ?? labels?[index] ?? source.speaker
                    let clips = resolution?.questions.first { $0.label == speaker }?.clips ?? []
                    let matches = clips.indices.filter { index in
                        let clip = clips[index]
                        return clip.start < end + mixOffset && clip.start + clip.duration > offset + mixOffset
                    }
                    lines.append((at, MeetingLine(speaker: speaker, time: clock(at),
                                                  text: TranscriptText.normalized(text, corrections),
                                                  voiceClip: matches.count == 1 ? matches.first : nil)))
                }
            } catch {
                FileHandle.standardError.write(Data("Transcription failed for \(source.speaker).\n".utf8))
                throw error
            }
        }
        let sorted = lines.sorted { $0.0 < $1.0 }.map(\.1)
        if var library = voices, let resolution {
            for learned in resolution.learned { library.learn(learned) }
            if !resolution.learned.isEmpty { try? library.save() }
            let turns = TranscriptText.paragraphs(sorted, oneGuest: guests.count == 1)
            let questions = resolution.questions.compactMap { original -> Speakers.Question? in
                var question = original
                let spoken = turns.filter { $0.speaker == original.label }
                guard !spoken.isEmpty else { return nil }
                if var clips = question.clips {
                    for index in clips.indices {
                        clips[index].turns = spoken.filter { $0.voiceClip == index }.map(\.time)
                    }
                    question.clips = clips
                }
                return question
            }
            try? VoiceQuestions(title: title, questions: questions).store(in: folder)
        }
        return sorted
    }

    static func clock(_ seconds: Double) -> String {
        let seconds = max(0, Int(seconds))
        return String(format: "%02d:%02d", seconds / 60, seconds % 60)
    }

    @available(macOS 26.0, *)
    static func transcribe(_ url: URL) async throws -> [(Double, Double, String)] {
        var locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale.current)
        if locale == nil { locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: "en-US")) }
        guard let locale else { return [] }
        let transcriber = SpeechTranscriber(locale: locale, transcriptionOptions: [], reportingOptions: [],
                                            attributeOptions: [.audioTimeRange])
        if let install = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            try await install.downloadAndInstall()
        }
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let file = try AVAudioFile(forReading: url)
        let collected = Task {
            var results = [(Double, Double, String)]()
            for try await result in transcriber.results {
                let text = String(result.text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty { results.append((result.range.start.seconds, result.range.end.seconds, text)) }
            }
            return results
        }
        if let end = try await analyzer.analyzeSequence(from: file) {
            try await analyzer.finalizeAndFinish(through: end)
        } else {
            await analyzer.cancelAndFinishNow()
        }
        return try await collected.value
    }

    static func document(_ lines: [MeetingLine]) -> String {
        "# Meeting transcript\n\n" + lines.map { "**\($0.speaker) · \($0.time)**  \($0.text)\n\n" }.joined()
    }

    static func write(_ lines: [MeetingLine], to url: URL) throws {
        try Data(document(lines).utf8).write(to: url, options: .atomic)
    }
}

/// Live captions from the on-device transcriber: words appear while they
/// are spoken and settle into lines after each pause. No Speech Recognition
/// permission and no network.
@available(macOS 26.0, *)
final class StreamingCaptions: LiveCaptions {
    private let speaker: String
    private let folder: URL
    private let queue: DispatchQueue
    private let log: MeetingLog
    private let input: AsyncStream<AnalyzerInput>.Continuation
    private var format: AVAudioFormat?
    private var converter: AVAudioConverter?
    private var began: Date?
    private var latest = ""
    private var latestStart = 0.0
    private var analysis: Task<Void, Never>?

    var partial: MeetingLine? {
        guard !latest.isEmpty, let began else { return nil }
        return MeetingLine(speaker: speaker, time: log.time(began.addingTimeInterval(latestStart)), text: latest)
    }

    /// Called on `queue`, like every other method here.
    init(_ speaker: String, folder: URL, queue: DispatchQueue, log: MeetingLog) {
        self.speaker = speaker
        self.folder = folder
        self.queue = queue
        self.log = log
        let (stream, input) = AsyncStream<AnalyzerInput>.makeStream()
        self.input = input
        analysis = Task { [weak self] in
            await self?.run(stream)
        }
    }

    private func run(_ stream: AsyncStream<AnalyzerInput>) async {
        do {
            var locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale.current)
            if locale == nil { locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: "en-US")) }
            guard let locale else { throw CaptureError.noAudio }
            let transcriber = SpeechTranscriber(locale: locale, transcriptionOptions: [], reportingOptions: [.volatileResults],
                                                attributeOptions: [.audioTimeRange])
            if let install = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
                try await install.downloadAndInstall()
            }
            guard let format = await SpeechAnalyzer.bestAvailableAudioFormat(compatibleWith: [transcriber]) else {
                throw CaptureError.badAudio
            }
            queue.async { [weak self] in self?.format = format }
            let analyzer = SpeechAnalyzer(modules: [transcriber])
            let results = Task {
                for try await result in transcriber.results {
                    let text = String(result.text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
                    let start = result.range.start.seconds
                    let final = result.isFinal
                    self.queue.async { self.receive(text, start: start.isFinite ? start : 0, final: final) }
                }
            }
            try await analyzer.start(inputSequence: stream)
            try await results.value
        } catch {
            queue.async { [weak self] in self?.log.warning = "Live captions unavailable · Transcript arrives after the call" }
        }
    }

    private func receive(_ text: String, start: Double, final: Bool) {
        guard !text.isEmpty else { return }
        latest = TranscriptText.normalized(text, log.corrections)
        latestStart = start
        guard final, let line = partial else { return }
        latest = ""
        appendCaption(line, log: log, folder: folder)
        offerQuestion(text, speaker: speaker, log: log, folder: folder, final: true)
    }

    func append(_ buffer: AVAudioPCMBuffer) {
        // Audio before the model is ready is dropped; the after-call pass still hears it.
        guard let format, let speech = Captions.convert(buffer, to: format, with: &converter) else { return }
        if began == nil { began = Date() }
        input.yield(AnalyzerInput(buffer: speech))
    }

    func finish() {
        input.finish()
        if let line = partial { appendCaption(line, log: log, folder: folder) }
        latest = ""
    }
}


/// One speaker's turn: consecutive lines from the same side read as one
/// paragraph, and words still being spoken trail it in a lighter color.
struct TranscriptRow: Equatable {
    let speaker: String
    let time: String
    var text: String
    var pending = ""

    static func label(_ speaker: String) -> String {
        speaker == "Me" ? "You" : speaker == "Call" ? BrainDestination.callLabel(BrainDestination.guests) : speaker
    }

    static func rows(_ snapshot: MeetingSnapshot) -> [TranscriptRow] {
        var rows = [TranscriptRow]()
        for line in snapshot.lines {
            if let last = rows.last, last.speaker == line.speaker {
                rows[rows.count - 1].text += " " + line.text
            } else {
                rows.append(TranscriptRow(speaker: line.speaker, time: line.time, text: line.text))
            }
        }
        for partial in snapshot.partials.sorted(by: { $0.time < $1.time }) {
            if let last = rows.last, last.speaker == partial.speaker {
                rows[rows.count - 1].pending = partial.text
            } else {
                rows.append(TranscriptRow(speaker: partial.speaker, time: partial.time, text: "", pending: partial.text))
            }
        }
        return rows
    }
}

/// Native text keeps selection and reading position steady while words
/// arrive. It follows the newest words until the reader scrolls up, and
/// picks up again once they scroll back to the end.
struct LiveTranscriptText: NSViewRepresentable {
    let rows: [TranscriptRow]
    let speakers: SpeakerLabels
    let assign: (String) -> Void

    final class Coordinator: NSObject, NSTextViewDelegate {
        var speakers = SpeakerLabels()
        var assign: ((String) -> Void)?

        func textView(_ textView: NSTextView, clickedOnLink link: Any, at charIndex: Int) -> Bool {
            guard let time = (link as? String) ?? (link as? URL)?.absoluteString else { return false }
            assign?(time)
            return true
        }
        var rows: [TranscriptRow] = []
        var follows = true
        private var observer: NSObjectProtocol?

        func watch(_ scroll: NSScrollView) {
            observer = NotificationCenter.default.addObserver(forName: NSScrollView.didLiveScrollNotification,
                                                              object: scroll, queue: .main) { [weak self, weak scroll] _ in
                guard let self, let scroll, let text = scroll.documentView else { return }
                self.follows = scroll.contentView.bounds.maxY >= text.bounds.height - 24
            }
        }

        deinit { if let observer { NotificationCenter.default.removeObserver(observer) } }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.drawsBackground = false
        let text = NSTextView(frame: .zero)
        text.isEditable = false
        text.isSelectable = true
        text.drawsBackground = false
        text.isVerticallyResizable = true
        text.isHorizontallyResizable = false
        text.autoresizingMask = [.width]
        text.textContainerInset = NSSize(width: 10, height: 12)
        text.textContainer?.widthTracksTextView = true
        text.delegate = context.coordinator
        text.linkTextAttributes = [.foregroundColor: NSColor.linkColor]
        text.setAccessibilityLabel("Live meeting transcript")
        scroll.documentView = text
        context.coordinator.watch(scroll)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.assign = assign
        guard let text = scroll.documentView as? NSTextView,
              context.coordinator.rows != rows || context.coordinator.speakers != speakers else { return }
        context.coordinator.speakers = speakers
        context.coordinator.rows = rows
        let font = { (size: CGFloat, weight: NSFont.Weight) -> NSFont in
            BrainzFont.family.flatMap { family in
                NSFontManager.shared.font(withFamily: family, traits: weight == .regular ? [] : .boldFontMask,
                                          weight: weight == .regular ? 5 : 8, size: size)
            } ?? .systemFont(ofSize: size, weight: weight)
        }
        let content = NSMutableAttributedString()
        for (index, row) in rows.enumerated() {
            if index > 0 { content.append(NSAttributedString(string: "\n\n")) }
            let remote = row.speaker == "Call"
            let name = remote ? speakers.name(at: row.time) ?? TranscriptRow.label("Call") : TranscriptRow.label(row.speaker)
            var attributes: [NSAttributedString.Key: Any] = [.font: font(12.5, .semibold), .foregroundColor: NSColor.labelColor]
            if remote {
                attributes[.link] = row.time
                attributes[.toolTip] = "Assign speaker"
            }
            content.append(NSAttributedString(string: name + (remote ? " ⌄" : ""), attributes: attributes))
            content.append(NSAttributedString(string: "  " + row.time + "\n", attributes: [
                .font: font(11, .regular), .foregroundColor: NSColor.secondaryLabelColor]))
            content.append(NSAttributedString(string: row.text, attributes: [
                .font: font(13, .regular), .foregroundColor: NSColor.labelColor]))
            if !row.pending.isEmpty {
                content.append(NSAttributedString(string: (row.text.isEmpty ? "" : " ") + row.pending, attributes: [
                    .font: font(13, .regular), .foregroundColor: NSColor.secondaryLabelColor]))
            }
        }
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineSpacing = 3
        content.addAttribute(.paragraphStyle, value: paragraph, range: NSRange(location: 0, length: content.length))
        let position = scroll.contentView.bounds.origin
        let selection = text.selectedRange()
        text.textStorage?.setAttributedString(content)
        text.setSelectedRange(NSRange(location: min(selection.location, content.length),
                                      length: min(selection.length, max(0, content.length - selection.location))))
        if let container = text.textContainer { text.layoutManager?.ensureLayout(for: container) }
        let target = context.coordinator.follows
            ? NSPoint(x: 0, y: max(0, text.bounds.height - scroll.contentSize.height)) : position
        scroll.contentView.scroll(to: target)
        scroll.reflectScrolledClipView(scroll.contentView)
    }
}

/// Screenshots taken during a call whenever the screen changes enough, such
/// as a new slide or a shared prototype, like a notetaker that watches the
/// shared screen. Brainz's own windows are left out by the filter.
@available(macOS 15.0, *)
enum MeetingShots {
    static let limit = 30
    static let interval: Duration = .seconds(15)

    @MainActor static func watch(filter: SCContentFilter, config: SCStreamConfiguration,
                                 folder: URL, widget: MeetingWidget) async {
        var last: [UInt8]?
        var taken = 0
        while !Task.isCancelled && taken < limit {
            try? await Task.sleep(for: interval)
            if Task.isCancelled || widget.saving { return }
            guard let image = try? await SCScreenshotManager.captureImage(contentFilter: filter,
                                                                         configuration: config),
                  let print = fingerprint(image) else { continue }
            if let last, !changed(last, print) { continue }
            last = print
            let png = await Task.detached(priority: .utility) {
                NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
            }.value
            guard !Task.isCancelled, !widget.saving else { return }
            guard let data = png else { continue }
            taken += 1
            let url = folder.appendingPathComponent("Auto-\(taken).png")
            guard (try? data.write(to: url, options: .atomic)) != nil else { continue }
            widget.shots.append(url)
        }
    }

    /// A 32 × 18 grey thumbnail, enough to tell a new slide from a cursor.
    static func fingerprint(_ image: CGImage) -> [UInt8]? {
        let width = 32, height = 18
        var pixels = [UInt8](repeating: 0, count: width * height)
        let drawn = pixels.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(data: buffer.baseAddress, width: width, height: height,
                                          bitsPerComponent: 8, bytesPerRow: width,
                                          space: CGColorSpaceCreateDeviceGray(),
                                          bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return false }
            context.interpolationQuality = .medium
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            return true
        }
        return drawn ? pixels : nil
    }

    /// Whether enough of the thumbnail moved: an average shift over 6%.
    static func changed(_ old: [UInt8], _ new: [UInt8]) -> Bool {
        guard old.count == new.count, !old.isEmpty else { return true }
        let total = zip(old, new).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }
        return Double(total) / Double(old.count * 255) > 0.06
    }
}


/// Apps reading from a microphone right now, other than Brainz, from the
/// audio system itself. Needs no permission.
enum MicrophoneUsers {
    private static func property<T>(_ object: AudioObjectID, _ selector: AudioObjectPropertySelector, _ value: inout T) -> Bool {
        var address = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var size = UInt32(MemoryLayout<T>.size)
        return AudioObjectGetPropertyData(object, &address, 0, nil, &size, &value) == noErr
    }

    static func bundles() -> [String] {
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyProcessObjectList,
                                                 mScope: kAudioObjectPropertyScopeGlobal,
                                                 mElement: kAudioObjectPropertyElementMain)
        var size: UInt32 = 0
        let system = AudioObjectID(kAudioObjectSystemObject)
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr else { return [] }
        var ids = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &ids) == noErr else { return [] }
        let own = getpid()
        return ids.compactMap { id in
            var running: UInt32 = 0
            var pid: pid_t = 0
            guard property(id, kAudioProcessPropertyIsRunningInput, &running), running != 0,
                  property(id, kAudioProcessPropertyPID, &pid), pid != own else { return nil }
            var name: Unmanaged<CFString>?
            guard property(id, kAudioProcessPropertyBundleID, &name), let bundle = name?.takeRetainedValue() as String?,
                  !bundle.lowercased().contains("brainz") else { return nil }
            return bundle
        }
    }

    /// Whether the default input is muted at the system level.
    static func inputMuted() -> Bool {
        var device = AudioDeviceID(0)
        guard property(AudioObjectID(kAudioObjectSystemObject), kAudioHardwarePropertyDefaultInputDevice, &device) else { return false }
        var address = AudioObjectPropertyAddress(mSelector: kAudioDevicePropertyMute, mScope: kAudioDevicePropertyScopeInput,
                                                 mElement: kAudioObjectPropertyElementMain)
        var muted: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(device, &address, 0, nil, &size, &muted) == noErr && muted != 0
    }
}

/// Watches a recording for the call ending and for sound problems.
struct RecordingWatch {
    static let callEndedAfter: TimeInterval = 20
    static let silenceAfter: TimeInterval = 5 * 60
    static let countdown = 15
    static let heard: Float = 0.08

    var sawCall = false
    var lastCall = Date()
    var lastSound = Date()
    var started = Date()
    var micPeak: Float = 0
    var callPeak: Float = 0

    /// Why the recording should stop on its own now, if it should.
    mutating func reasonToStop(callApps: [String], mic: Float, call: Float, paused: Bool, now: Date = Date()) -> String? {
        if !callApps.isEmpty { sawCall = true; lastCall = now }
        if paused || mic > Self.heard || call > Self.heard { lastSound = now }
        if sawCall && callApps.isEmpty && now.timeIntervalSince(lastCall) >= Self.callEndedAfter { return "Call ended" }
        if now.timeIntervalSince(lastSound) >= Self.silenceAfter { return "No one's talking" }
        return nil
    }

    /// Keep recording re-arms the watch from now.
    mutating func keep(now: Date = Date()) {
        sawCall = false
        lastSound = now
    }

    mutating func soundCheck(mic: Float, call: Float, micOnly: Bool, paused: Bool, muted: Bool, now: Date = Date()) -> String? {
        micPeak = max(micPeak, mic)
        callPeak = max(callPeak, call)
        if muted { return "Your mic is muted in Sound settings" }
        if paused { return nil }
        let age = now.timeIntervalSince(started)
        if age >= 20 && micPeak < Self.heard {
            let name = AVCaptureDevice.default(for: .audio)?.localizedName
            return "Brainz can't hear your mic" + (name.map { " (\($0))" } ?? "") + ". Check it isn't muted."
        }
        if !micOnly && age >= 120 && callPeak < Self.heard {
            return "No call audio yet. If others are talking, check the call's speaker."
        }
        return nil
    }
}

/// Loudness of a buffer, 0 to 1, on a scale that suits speech.
func audioLevel(_ buffer: AVAudioPCMBuffer) -> Float {
    guard let channels = buffer.floatChannelData, buffer.frameLength > 0 else { return 0 }
    let count = Int(buffer.frameLength)
    var sum: Float = 0
    for index in 0..<count { let sample = channels[0][index]; sum += sample * sample }
    let rms = (sum / Float(count)).squareRoot()
    guard rms > 0 else { return 0 }
    return min(1, max(0, (20 * log10(rms) + 55) / 45))
}

/// Replaces stretches of a recorded track with silence, keeping its length so
/// every later timestamp still lines up.
func silence(_ url: URL, trackStart: Double, cuts: [(Double, Double)]) throws {
    guard !cuts.isEmpty, regular(url) else { return }
    let temp = url.deletingLastPathComponent().appendingPathComponent("Cut-" + url.lastPathComponent)
    do {
        let source = try AVAudioFile(forReading: url)
        let format = source.processingFormat
        let output = try AVAudioFile(forWriting: temp, settings: source.fileFormat.settings,
                                     commonFormat: format.commonFormat, interleaved: format.isInterleaved)
        let rate = format.sampleRate
        let ranges = cuts.map { (AVAudioFramePosition(max(0, $0.0 - trackStart) * rate),
                                 AVAudioFramePosition(max(0, $0.1 - trackStart) * rate)) }
        guard let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 32768) else { throw CaptureError.badAudio }
        while source.framePosition < source.length {
            let position = source.framePosition
            try source.read(into: buffer)
            let length = AVAudioFramePosition(buffer.frameLength)
            if length == 0 { break }
            if let channels = buffer.floatChannelData {
                for (from, to) in ranges {
                    let first = max(from, position) - position
                    let last = min(to, position + length) - position
                    guard first < last else { continue }
                    for channel in 0..<Int(format.channelCount) {
                        for frame in Int(first)..<Int(last) { channels[channel][frame] = 0 }
                    }
                }
            }
            try output.write(from: buffer)
        }
    }
    try files.removeItem(at: url)
    try files.moveItem(at: temp, to: url)
}
