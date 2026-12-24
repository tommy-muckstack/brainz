import AppKit
import AVKit
import ImageIO
import SwiftUI
import UniformTypeIdentifiers

struct LibraryCapture: Identifiable {
    let entry: Entry
    let file: URL
    let date: Date
    let title: String
    let size: Int
    let modified: Date
    var match: Match?

    struct Match {
        let excerpt: String
        let seconds: Int?

        init(line: String, kind: Kind) {
            let parts = line.components(separatedBy: "**")
            if kind != .screenshot, line.hasPrefix("**"), parts.count >= 3,
               let stamp = parts[1].split(separator: " ").last {
                let clock = stamp.split(separator: ":")
                if clock.count == 2, let minutes = Int(clock[0]), let seconds = Int(clock[1]),
                   (0...100_000).contains(minutes), (0..<60).contains(seconds) {
                    self.seconds = minutes * 60 + seconds
                    self.excerpt = String(parts[2].trimmingCharacters(in: .whitespaces).prefix(220))
                    return
                }
            }
            excerpt = String(line.prefix(220))
            seconds = nil
        }
    }

    var id: UUID { entry.id }
    var kind: Kind { entry.kind }
    var timestamp: String { date.formatted(date: .abbreviated, time: .shortened) }
    var filename: String {
        "Brainz \(kind.rawValue) \(entry.captured.replacingOccurrences(of: ":", with: "-")).\(file.pathExtension)"
    }

    static func read(_ url: URL, limit: Int) -> String? {
        guard regular(url), let length = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize,
              length <= limit, let text = try? String(contentsOf: url, encoding: .utf8) else { return nil }
        return text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    func text() -> String? {
        let url = file.deletingLastPathComponent().appendingPathComponent("Text.md")
        guard regular(file),
              let current = try? file.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate,
              let saved = try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate,
              kind == .meeting || saved >= current,
              let text = Self.read(url, limit: 4_000_000), !text.isEmpty else { return nil }
        if kind == .video && text == "# Screen recording\n\nNo speech was heard." { return nil }
        return text
    }

    static func search(_ root: URL, kind: Kind?, query: String) async throws -> [LibraryCapture] {
        let words = query.split(whereSeparator: \.isWhitespace).map(String.init)
        let dates = ISO8601DateFormatter()
        var results: [LibraryCapture] = []
        for entry in try entries(root) where kind == nil || kind == entry.kind {
            try Task.checkCancellation()
            let folder = root.appendingPathComponent(entry.id.uuidString)
            let url = folder.appendingPathComponent(entry.kind.file)
            guard let date = dates.date(from: entry.captured),
                  let attributes = try? url.resourceValues(forKeys: [.fileSizeKey, .contentModificationDateKey]),
                  let size = attributes.fileSize, let modified = attributes.contentModificationDate else { continue }
            let title: String
            switch entry.kind {
            case .screenshot: title = "Screenshot"
            case .video: title = "Screen recording"
            case .meeting: title = read(folder.appendingPathComponent("Title.txt"), limit: 1024) ?? "Meeting"
            }
            var item = LibraryCapture(entry: entry, file: url, date: date, title: title, size: size, modified: modified)
            if !words.isEmpty {
                let label = "\(title) \(item.timestamp) \(entry.captured) \(entry.kind.rawValue)"
                let missing = words.filter { !label.localizedStandardContains($0) }
                if !missing.isEmpty {
                    guard let text = item.text(), missing.allSatisfy({ text.localizedStandardContains($0) }) else { continue }
                    let lines = text.split(whereSeparator: \.isNewline)
                    if let first = lines.first(where: { line in missing.allSatisfy { line.localizedStandardContains($0) } })
                        ?? lines.first(where: { line in missing.contains { line.localizedStandardContains($0) } }) {
                        item.match = Match(line: String(first), kind: item.kind)
                    }
                }
            }
            results.append(item)
        }
        return results
    }

    func thumbnail(pixels: Int) async -> CGImage? {
        let url = kind == .screenshot ? file : file.deletingLastPathComponent().appendingPathComponent("Poster.png")
        guard kind != .meeting, regular(url),
              let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { return nil }
        return CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: pixels
        ] as CFDictionary)
    }

    static func frame(_ asset: AVAsset, at time: CMTime) async throws -> Data {
        let generator = AVAssetImageGenerator(asset: asset)
        generator.appliesPreferredTrackTransform = true
        generator.requestedTimeToleranceBefore = CMTime(value: 1, timescale: 15)
        generator.requestedTimeToleranceAfter = .zero
        let (image, _) = try await generator.image(at: time)
        guard let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else {
            throw CaptureError.recordingFailed
        }
        return png
    }
}

private struct LibraryThumbnail: View {
    let item: LibraryCapture
    @CaptureState private var thumbnail: CGImage?

    var body: some View {
        ZStack {
            Color.secondary.opacity(0.08)
            if let thumbnail {
                Image(decorative: thumbnail, scale: 1).resizable().scaledToFit()
            }
            if item.kind != .screenshot {
                Image(systemName: item.kind == .video ? "play.fill" : "waveform")
                    .font(.system(size: 10, weight: .bold)).foregroundStyle(.white)
                    .frame(width: 22, height: 22).background(.black.opacity(0.6), in: Circle())
            }
        }
        .frame(width: 72, height: 48).clipShape(RoundedRectangle(cornerRadius: 6))
        .task(id: item.modified) { thumbnail = await item.thumbnail(pixels: 180) }
    }
}

private struct TranscriptSource: Identifiable {
    let movie: URL
    var id: URL { movie }
}

@available(macOS 26.0, *)
private struct VideoTranscriptSheet: View {
    let movie: URL
    @Environment(\.dismiss) private var dismiss
    @CaptureState private var cues: [VideoTranscript.Cue] = []
    @CaptureState private var query = ""
    @CaptureState private var failure: String?
    @CaptureState private var status = ""

    private var title: String { movie.deletingPathExtension().lastPathComponent }
    private var transcript: String { VideoTranscript.text(cues, title: title) }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack {
                Image(systemName: "text.bubble").foregroundStyle(Color.accentColor)
                Text("Video transcript").font(.title2.bold())
                Spacer()
                Button(cues.isEmpty && failure == nil ? "Cancel" : "Done") { dismiss() }
                    .keyboardShortcut(.cancelAction)
            }
            Text(movie.lastPathComponent).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            if let failure {
                Text(failure).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if cues.isEmpty {
                VStack(spacing: 12) {
                    ProgressView()
                    Text("Transcribing on this Mac…").font(.headline)
                    Text("The first transcript may require a speech model download.").foregroundStyle(.secondary)
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                TextField("Find in transcript", text: $query).textFieldStyle(.roundedBorder)
                let matches = cues.indices.filter { query.isEmpty || cues[$0].text.localizedStandardContains(query) }
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        if matches.isEmpty { Text("No matching speech").foregroundStyle(.secondary) }
                        ForEach(matches, id: \.self) { index in
                            let cue = cues[index]
                            HStack(alignment: .firstTextBaseline, spacing: 12) {
                                Text(CallTranscript.clock(cue.start)).monospacedDigit().foregroundStyle(.secondary)
                                Text(verbatim: cue.text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }.padding(12)
                }.background(.background, in: RoundedRectangle(cornerRadius: 8))
                HStack {
                    Text(status.isEmpty ? "Copy or save the full transcript before closing." : status)
                        .font(.callout).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                    Spacer()
                    Menu("Save as…") {
                        Button("Markdown (.md)") { save(captions: false) }
                        Button("Subtitles (.srt)") { save(captions: true) }
                    }.fixedSize()
                    Button("Copy transcript") {
                        NSPasteboard.general.clearContents()
                        status = NSPasteboard.general.setString(transcript, forType: .string) ? "Transcript copied" : "Copy failed"
                    }.buttonStyle(.borderedProminent)
                }
            }
        }
        .padding(22).frame(width: 640, height: 450).background(Color(nsColor: .windowBackgroundColor))
        .task {
            do {
                guard let speech = try await VideoTranscript.cues(for: movie) else {
                    failure = "This video has no audio track."
                    return
                }
                if speech.isEmpty { failure = "No speech was heard in this video." }
                else { cues = speech }
            } catch CaptureError.unsupportedMac {
                failure = "On-device speech recognition is unavailable on this Mac."
            } catch {
                if !Task.isCancelled { failure = "Couldn’t transcribe this file. Check that it plays with sound in QuickTime and that Brainz can read it." }
            }
        }
    }

    private func save(captions: Bool) {
        let panel = NSSavePanel()
        let suffix = captions ? "srt" : "md"
        panel.nameFieldStringValue = "\(title).\(suffix)"
        if let type = UTType(filenameExtension: suffix) { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let url = panel.url else { return }
        guard url.standardizedFileURL.resolvingSymlinksInPath() != movie.standardizedFileURL.resolvingSymlinksInPath() else {
            status = "Choose a different filename."
            return
        }
        do {
            try (captions ? VideoTranscript.srt(cues) : transcript).write(to: url, atomically: true, encoding: .utf8)
            status = "Saved \(url.lastPathComponent)"
        } catch { status = "Couldn’t save. Choose another destination." }
    }
}

struct CaptureLibrary: View {
    let root: URL
    @CaptureState private var query = ""
    @CaptureState private var kind: Kind?
    @CaptureState private var results: [LibraryCapture] = []
    @CaptureState private var selection: UUID?
    @CaptureState private var revision = 0
    @CaptureState private var loading = true
    @CaptureState private var failure = false
    @FocusState private var searching: Bool
    @CaptureState private var source: TranscriptSource?
    @CaptureState private var notice: String?
    @CaptureState private var targeting = false

    private func chooseVideo() {
        let panel = NSOpenPanel()
        panel.directoryURL = files.urls(for: .downloadsDirectory, in: .userDomainMask).first
        panel.allowedContentTypes = [.movie]
        panel.prompt = "Transcribe"
        panel.message = "Choose a video to transcribe on this Mac."
        if panel.runModal() == .OK, let url = panel.url { source = TranscriptSource(movie: url) }
    }

    private struct Request: Equatable {
        let query: String
        let kind: Kind?
        let revision: Int
    }

    var body: some View {
        HStack(spacing: 0) {
            VStack(spacing: 12) {
                HStack {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Search text, speech or date", text: $query).textFieldStyle(.plain).focused($searching)
                    if !query.isEmpty {
                        Button { query = "" } label: { Image(systemName: "xmark.circle.fill") }
                            .buttonStyle(.plain).foregroundStyle(.secondary).accessibilityLabel("Clear search")
                    }
                }
                .padding(9).background(.background, in: RoundedRectangle(cornerRadius: 9))
                .overlay(RoundedRectangle(cornerRadius: 9).stroke(searching ? Color.accentColor : Color.secondary.opacity(0.18)))
                .padding(.horizontal, 14).padding(.top, 16)
                Picker("Type", selection: $kind) {
                    Text("All").tag(nil as Kind?)
                    Text("Shots").tag(Kind.screenshot as Kind?)
                    Text("Videos").tag(Kind.video as Kind?)
                    Text("Meetings").tag(Kind.meeting as Kind?)
                }.pickerStyle(.segmented).labelsHidden().padding(.horizontal, 14)
                if #available(macOS 26.0, *) {
                    Button(action: chooseVideo) {
                        Label("Transcribe video…", systemImage: "waveform").frame(maxWidth: .infinity)
                    }.controlSize(.large).padding(.horizontal, 14)
                    .help("Choose a video or drop one into Captures")
                }
                List(results, selection: $selection) { item in
                    HStack(spacing: 10) {
                        LibraryThumbnail(item: item)
                        VStack(alignment: .leading, spacing: 5) {
                            Text(item.title).fontWeight(.medium).lineLimit(1)
                            Text(item.timestamp).font(.caption).foregroundStyle(.secondary)
                        }
                    }.padding(.vertical, 4).tag(item.id)
                    .onDrag { NSItemProvider(contentsOf: item.file) ?? NSItemProvider() }
                    .contextMenu {
                        if item.kind == .video {
                            if #available(macOS 26.0, *) {
                                Button("Transcribe video…") { source = TranscriptSource(movie: item.file) }
                            }
                            Button("Copy transcript") {
                                guard let text = item.text() else {
                                    notice = "Transcript unavailable. Try again after processing finishes."
                                    return
                                }
                                NSPasteboard.general.clearContents()
                                notice = NSPasteboard.general.setString(text, forType: .string) ? "Transcript copied" : "Copy failed"
                            }
                        }
                    }
                }.listStyle(.sidebar)
                if let notice {
                    Text(notice).font(.callout).foregroundStyle(.secondary).padding(.horizontal)
                        .task(id: notice) {
                            try? await Task.sleep(nanoseconds: 3_000_000_000)
                            if !Task.isCancelled { self.notice = nil }
                        }
                }
                Divider()
                HStack {
                    Text("\(results.count) \(results.count == 1 ? "capture" : "captures")").foregroundStyle(.secondary)
                    Spacer()
                    if loading { ProgressView().controlSize(.small) }
                    Button { revision += 1 } label: { Image(systemName: "arrow.clockwise") }
                        .keyboardShortcut("r").help("Refresh captures").accessibilityLabel("Refresh captures")
                }.padding(.horizontal, 16).padding(.bottom, 12).buttonStyle(.plain)
            }.frame(width: 285).background(.thinMaterial)
            Divider()
            if let item = results.first(where: { $0.id == selection }) {
                CaptureDetail(item: item, revision: revision).id(item.id)
            } else {
                VStack(spacing: 12) {
                    Image(systemName: "rectangle.stack").font(.largeTitle).foregroundStyle(.secondary)
                    Text(failure ? "Couldn’t load captures" : loading ? "Loading…" : results.isEmpty ? "No captures found" : "Choose a capture")
                    if results.isEmpty && !loading && !query.isEmpty {
                        Text("New text may still be processing. Press ⌘R to check again.").font(.callout).foregroundStyle(.secondary)
                    }
                    if !query.isEmpty || kind != nil {
                        Button("Clear filters") { query = ""; kind = nil }
                    }
                }.frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .frame(minWidth: 860, minHeight: 510)
        .background(Color(nsColor: .windowBackgroundColor))
        .background(Button("Find") { searching = true }.keyboardShortcut("f").opacity(0))
        .overlay {
            if targeting {
                RoundedRectangle(cornerRadius: 12).stroke(Color.accentColor, lineWidth: 3).padding(4)
                    .overlay(Text("Drop a video to transcribe").font(.headline).padding().background(.regularMaterial, in: Capsule()))
                    .allowsHitTesting(false)
            }
        }
        .dropDestination(for: URL.self) { urls, _ in
            guard #available(macOS 26.0, *) else { notice = "Video transcription requires macOS 26 or later."; return false }
            guard urls.count == 1, let url = urls.first, url.isFileURL,
                  UTType(filenameExtension: url.pathExtension)?.conforms(to: .movie) == true else {
                notice = "Drop one video file at a time."
                return false
            }
            source = TranscriptSource(movie: url)
            return true
        } isTargeted: { targeting = $0 }
        .sheet(item: $source) { item in
            if #available(macOS 26.0, *) { VideoTranscriptSheet(movie: item.movie) }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in revision += 1 }
        .task(id: Request(query: query, kind: kind, revision: revision)) {
            loading = true
            do {
                if !query.isEmpty { try await Task.sleep(nanoseconds: 150_000_000) }
                let items = try await LibraryCapture.search(root, kind: kind, query: query)
                try Task.checkCancellation()
                results = items
                if !items.contains(where: { $0.id == selection }) { selection = items.first?.id }
                failure = false
            } catch {
                if Task.isCancelled { return }
                results = []
                failure = true
            }
            loading = false
        }
    }

    @MainActor static func open(root: URL, name: String) async {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let menu = NSMenu()
        let file = NSMenu(title: "File")
        file.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        menu.addItem(withTitle: "File", action: nil, keyEquivalent: "").submenu = file
        let edit = NSMenu(title: "Edit")
        for (title, action, key) in [("Cut", #selector(NSText.cut(_:)), "x"), ("Copy", #selector(NSText.copy(_:)), "c"),
                                     ("Paste", #selector(NSText.paste(_:)), "v"), ("Select All", #selector(NSText.selectAll(_:)), "a")] {
            edit.addItem(withTitle: title, action: action, keyEquivalent: key)
        }
        menu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        app.mainMenu = menu
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1040, height: 680),
                              styleMask: [.titled, .resizable, .closable, .miniaturizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Captures · \(name)"
        window.contentView = NSHostingView(rootView: CaptureLibrary(root: root))
        window.contentMinSize = NSSize(width: 860, height: 510)
        window.center()
        window.makeKeyAndOrderFront(nil)
        app.activate(ignoringOtherApps: true)
        for await _ in NotificationCenter.default.notifications(named: NSWindow.willCloseNotification, object: window) { break }
    }
}

private struct CaptureDetail: View {
    let item: LibraryCapture
    let revision: Int
    @CaptureState private var player: AVPlayer?
    @CaptureState private var image: CGImage?
    @CaptureState private var fullSize = false
    @CaptureState private var hasText = false
    @CaptureState private var status = ""
    @CaptureState private var loading = true
    @CaptureState private var busy = false
    @Environment(\.displayScale) private var scale

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack {
                VStack(alignment: .leading, spacing: 5) {
                    Text(item.title).font(.title2.bold()).lineLimit(1)
                    HStack(spacing: 6) {
                        Text(item.timestamp)
                        Text("·")
                        Text(ByteCountFormatter.string(fromByteCount: Int64(item.size), countStyle: .file))
                        if let image { Text("·  \(image.width) × \(image.height)") }
                        else if let seconds = item.entry.durationSeconds { Text(String(format: "·  %d:%02d", seconds / 60, seconds % 60)) }
                    }.font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                if item.kind != .meeting {
                    Button("Edit") { launch(item.kind == .video ? "edit-video" : "edit") }.keyboardShortcut("e")
                }
                Button {
                    NSWorkspace.shared.activateFileViewerSelecting([item.file])
                } label: { Image(systemName: "folder") }.help("Show in Finder").accessibilityLabel("Show in Finder")
            }
            ZStack {
                Color.secondary.opacity(0.07)
                if let image {
                    if fullSize {
                        ScrollView([.vertical, .horizontal]) {
                            Image(decorative: image, scale: scale)
                        }
                    } else {
                        Image(decorative: image, scale: scale).resizable().scaledToFit().padding(12)
                            .onDrag { NSItemProvider(contentsOf: item.file) ?? NSItemProvider() }
                    }
                } else if let player {
                    VideoPlayer(player: player)
                } else if loading { ProgressView() }
                else { Text("Preview unavailable").foregroundStyle(.secondary) }
            }.clipShape(RoundedRectangle(cornerRadius: 12))
            if let match = item.match {
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    if let seconds = match.seconds {
                        Button {
                            player?.seek(to: CMTime(seconds: Double(seconds), preferredTimescale: 600),
                                         toleranceBefore: .zero, toleranceAfter: .zero)
                        } label: {
                            Label(CallTranscript.clock(Double(seconds)), systemImage: "forward.end").monospacedDigit()
                        }.help("Jump to this moment").disabled(player == nil)
                    }
                    Text(match.excerpt).lineLimit(2).textSelection(.enabled).foregroundStyle(.secondary)
                }
            }
            HStack(spacing: 10) {
                if item.kind == .screenshot {
                    Button(fullSize ? "Fit" : "1:1") { fullSize.toggle() }.help("Toggle actual pixels")
                    Button("Pin") { launch("pin") }
                } else if item.kind == .video {
                    Button("Copy frame", action: copyFrame).disabled(player == nil || busy)
                }
                if hasText {
                    Button(item.kind == .screenshot ? "Copy text" : "Copy transcript") {
                        guard let text = item.text() else { hasText = false; status = "Text unavailable"; return }
                        NSPasteboard.general.clearContents()
                        status = NSPasteboard.general.setString(text, forType: .string) ? "Text copied" : "Copy failed"
                    }
                }
                Spacer()
                Button("Save as…", action: save).keyboardShortcut("s").disabled(busy)
                Button(item.kind == .screenshot ? "Copy PNG" : "Copy file", action: copy)
                    .keyboardShortcut("c", modifiers: [.command, .shift]).buttonStyle(.borderedProminent).disabled(busy)
            }
            Text(status.isEmpty ? "Drag a thumbnail to share the original file." : status)
                .font(.caption).foregroundStyle(.secondary)
        }
        .padding(22).frame(maxWidth: .infinity, maxHeight: .infinity)
        .task(id: item.modified) {
            if item.kind == .screenshot {
                let file = item.file
                let decoded = await Task.detached {
                    guard regular(file), let source = CGImageSourceCreateWithURL(file as CFURL, nil) else { return nil as CGImage? }
                    return CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
                }.value
                if !Task.isCancelled { image = decoded }
            } else {
                player?.pause()
                player = AVPlayer(url: item.file)
            }
            loading = false
        }
        .task(id: TextRequest(revision: revision, modified: item.modified)) {
            hasText = false
            for delay in [0, 1, 3, 6, 10, 20] {
                if delay > 0 { try? await Task.sleep(nanoseconds: UInt64(delay) * 1_000_000_000) }
                if Task.isCancelled { return }
                let capture = item
                let result = await Task.detached { capture.text() }.value
                if Task.isCancelled { return }
                if result != nil { hasText = true; break }
            }
        }
        .onDisappear { player?.pause() }
    }

    private struct TextRequest: Equatable {
        let revision: Int
        let modified: Date
    }

    private func launch(_ action: String) {
        player?.pause()
        do {
            guard regular(item.file) else { throw CaptureError.missingCapture }
            try Process.run(URL(fileURLWithPath: CommandLine.arguments[0]), arguments: [action, item.file.path])
        } catch { status = "Couldn’t open this capture. Refresh the library and try again." }
    }

    private func copyPNG(_ data: Data) {
        NSPasteboard.general.clearContents()
        status = NSPasteboard.general.setData(data, forType: .png) ? "PNG copied" : "Copy failed"
    }

    private func copyFrame() {
        guard let player, let asset = player.currentItem?.asset else { return }
        player.pause()
        let time = player.currentTime()
        busy = true
        Task {
            defer { busy = false }
            do { copyPNG(try await LibraryCapture.frame(asset, at: time)) }
            catch { status = "Couldn’t read this frame. Move the playhead and try again." }
        }
    }

    private func copy() {
        guard regular(item.file) else { status = "File unavailable"; return }
        if item.kind == .screenshot {
            guard let data = try? Data(contentsOf: item.file) else { status = "Couldn’t read this image"; return }
            copyPNG(data)
        } else {
            NSPasteboard.general.clearContents()
            status = NSPasteboard.general.writeObjects([item.file as NSURL]) ? "File copied" : "Copy failed"
        }
    }

    private func save() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = item.filename
        if let type = UTType(filenameExtension: item.file.pathExtension) { panel.allowedContentTypes = [type] }
        guard panel.runModal() == .OK, let destination = panel.url else { return }
        let source = item.file
        busy = true
        Task {
            defer { busy = false }
            do {
                try await Task.detached {
                    guard regular(source), destination.standardizedFileURL != source.standardizedFileURL else {
                        throw CaptureError.invalidCommand
                    }
                    let temp = destination.deletingLastPathComponent().appendingPathComponent(".\(UUID().uuidString)")
                    try files.copyItem(at: source, to: temp)
                    defer { try? files.removeItem(at: temp) }
                    if files.fileExists(atPath: destination.path) {
                        _ = try files.replaceItemAt(destination, withItemAt: temp)
                    } else {
                        try files.moveItem(at: temp, to: destination)
                    }
                }.value
                status = "Saved \(destination.lastPathComponent)"
            } catch { status = "Couldn’t save a copy. Choose another destination." }
        }
    }
}
