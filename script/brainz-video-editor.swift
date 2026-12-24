import AppKit
import AVFoundation
import AVKit
import SwiftUI

// The video editor that opens from the post-recording preview: trim with
// QuickTime's own handles, pick a background, turn click zooms on or off and
// watch it all play live. Every save renders from the untouched master, so
// edits never stack up or lose quality.

private let honey = Color(red: 0.99, green: 0.84, blue: 0.46)

@available(macOS 15.0, *)
@MainActor
final class VideoEditorModel: ObservableObject {
    let movie: URL
    let master: URL
    let player: AVPlayer
    private(set) var item: AVPlayerItem
    weak var playerView: AVPlayerView?
    /// Every spoken word, once the transcript is ready (macOS 26 or later).
    @Published var words: [VideoWord]?
    @Published var transcribing = false
    /// Words taken out of the video.
    @Published var removed: Set<Int> = []
    private var savedCuts: [VideoSpan]
    private var recutting: Task<Void, Never>?
    @Published var backdrop: VideoBackdrop
    @Published var custom: Color
    @Published var zoom: Bool
    @Published var trim: VideoSpan?
    @Published var duration: Double = 0
    @Published var saving = false
    @Published var problem: String?
    let clicks: [VideoClick]
    let pointer: VideoPointer?
    private var styling: Task<Void, Never>?

    init(movie: URL) {
        self.movie = movie
        let folder = movie.deletingLastPathComponent()
        let kept = folder.appendingPathComponent(VideoEdit.master)
        master = regular(kept) ? kept : movie
        let edit = VideoEdit.load(beside: movie)
        // Without a master the movie is the clean original, so styles start off.
        let restored = regular(kept) ? edit : VideoEdit(clicks: edit.clicks)
        backdrop = VideoBackdrop(rawValue: restored.backdrop) ?? .none
        custom = Color(red: restored.custom[safe: 0] ?? 1, green: restored.custom[safe: 1] ?? 1, blue: restored.custom[safe: 2] ?? 1)
        zoom = restored.zoom
        trim = regular(kept) ? restored.trim : nil
        clicks = edit.clicks
        pointer = regular(kept) ? edit.pointer : nil
        savedCuts = regular(kept) ? edit.cuts ?? [] : []
        item = AVPlayerItem(asset: AVURLAsset(url: master))
        player = AVPlayer(playerItem: item)
        if let trim {
            item.reversePlaybackEndTime = CMTime(seconds: trim.start, preferredTimescale: 600)
            item.forwardPlaybackEndTime = CMTime(seconds: trim.end, preferredTimescale: 600)
        }
        Task { [weak self] in
            guard let self, let length = try? await self.item.asset.load(.duration) else { return }
            self.duration = length.seconds
            if let trim = self.trim { await self.player.seek(to: CMTime(seconds: trim.start, preferredTimescale: 600)) }
        }
        restyle()
        transcribe()
        if !savedCuts.isEmpty { recut() }
    }

    var cuts: [VideoSpan] {
        guard let words else { return savedCuts }
        return VideoWord.cuts(words, removing: removed)
    }

    var fillers: [Int] { words?.indices.filter { words?[$0].isFiller == true } ?? [] }

    /// Reads the master's words in the background, kept beside the master
    /// so the next edit opens instantly.
    func transcribe() {
        let cache = master.deletingLastPathComponent().appendingPathComponent(".master-words.json")
        if master != movie, regular(cache), let data = try? Data(contentsOf: cache),
           let saved = try? JSONDecoder().decode([VideoWord].self, from: data) {
            words = saved
            removed = VideoWord.chosen(saved, by: savedCuts)
            return
        }
        transcribing = true
        let master = self.master, keep = master != movie
        Task {
            let found = try? await VideoTranscript.words(in: master)
            transcribing = false
            guard let found else { return }
            if keep { try? JSONEncoder().encode(found).write(to: cache, options: .atomic) }
            words = found
            removed = VideoWord.chosen(found, by: savedCuts)
        }
    }

    func toggle(_ index: Int) {
        if removed.contains(index) { removed.remove(index) } else { removed.insert(index) }
        recut()
    }

    func removeFillers() {
        let all = Set(fillers)
        if all.isSubset(of: removed) { removed.subtract(all) } else { removed.formUnion(all) }
        recut()
    }

    /// Plays the video with the chosen words taken out.
    func recut() {
        recutting?.cancel()
        let cuts = self.cuts, master = self.master
        recutting = Task {
            try? await Task.sleep(for: .milliseconds(150))
            guard !Task.isCancelled,
                  let (asset, _, _) = try? await VideoFinish.cut(AVURLAsset(url: master), style: style, clicks: [], removing: cuts),
                  !Task.isCancelled else { return }
            let time = player.currentTime()
            let next = AVPlayerItem(asset: asset)
            item = next
            if let length = try? await asset.load(.duration) { duration = length.seconds }
            // A trim stays on the shorter cut as long as it still fits.
            if let trim, trim.end <= duration + 0.05 {
                next.reversePlaybackEndTime = CMTime(seconds: trim.start, preferredTimescale: 600)
                next.forwardPlaybackEndTime = CMTime(seconds: trim.end, preferredTimescale: 600)
            } else {
                trim = nil
            }
            player.replaceCurrentItem(with: next)
            await player.seek(to: min(time, CMTime(seconds: duration, preferredTimescale: 600)))
            restyle()
        }
    }

    var style: VideoStyle {
        VideoStyle(backdrop: backdrop, custom: NSColor(custom), zoom: zoom && !clicks.isEmpty, pointer: pointer)
    }

    /// Re-applies the style to the live preview.
    func restyle() {
        styling?.cancel()
        let style = self.style, clicks = self.clicks, item = self.item, cuts = self.cuts
        styling = Task {
            // The item already has the cuts; only the clicks and pointer move.
            let shifted = try? await VideoFinish.cut(AVURLAsset(url: master), style: style, clicks: clicks, removing: cuts)
            let composition = try? await VideoFinish.composition(for: item.asset, style: shifted?.1 ?? style,
                                                                  clicks: shifted?.2 ?? clicks)
            guard !Task.isCancelled else { return }
            item.videoComposition = composition
        }
    }

    func beginTrim() {
        guard let view = playerView, view.canBeginTrimming else { return }
        view.beginTrimming { [weak self] result in
            guard let self, result == .okButton else { return }
            let start = self.item.reversePlaybackEndTime.isValid ? self.item.reversePlaybackEndTime.seconds : 0
            let end = self.item.forwardPlaybackEndTime.isValid ? self.item.forwardPlaybackEndTime.seconds : self.duration
            self.trim = start > 0.05 || end < self.duration - 0.05 ? VideoSpan(start: start, end: end) : nil
        }
    }

    func resetTrim() {
        trim = nil
        item.reversePlaybackEndTime = .invalid
        item.forwardPlaybackEndTime = .invalid
    }

    func save() async -> Bool {
        saving = true
        problem = nil
        defer { saving = false }
        player.pause()
        do {
            let folder = movie.deletingLastPathComponent()
            let kept = folder.appendingPathComponent(VideoEdit.master)
            // The first edit keeps the original as the master for later ones.
            if master == movie { try files.copyItem(at: movie, to: kept) }
            try await VideoFinish.render(kept, style: style, clicks: clicks, trim: trim, cuts: cuts, to: movie)
            let components = NSColor(custom).usingColorSpace(.sRGB).map { [Double($0.redComponent), Double($0.greenComponent), Double($0.blueComponent)] }
            try VideoEdit(backdrop: backdrop.rawValue, custom: components ?? [0.98, 0.95, 0.89], zoom: zoom, trim: trim, clicks: clicks, pointer: pointer,
                          cuts: cuts.isEmpty ? nil : cuts)
                .save(beside: movie)
            VideoFinish.poster(for: movie, to: folder.appendingPathComponent("Poster.png"))
            let item = NSPasteboardItem()
            item.setString(movie.absoluteString, forType: .fileURL)
            item.setString(movie.path, forType: .string)
            NSPasteboard.general.clearContents()
            NSPasteboard.general.writeObjects([item])
            return true
        } catch {
            problem = "Couldn't save the video. The original is unchanged."
            return false
        }
    }
}

@available(macOS 15.0, *)
enum VideoEditor {
    @MainActor static func open(_ movie: URL) {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        guard regular(movie) else {
            FileHandle.standardError.write(Data("missingCapture\n".utf8))
            exit(1)
        }
        let model = VideoEditorModel(movie: movie)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 980, height: 700),
                              styleMask: [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView],
                              backing: .buffered, defer: false)
        window.title = "Edit video"
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = true
        window.appearance = NSAppearance(named: .darkAqua)
        window.minSize = NSSize(width: 720, height: 520)
        window.contentView = NSHostingView(rootView: VideoEditorView(model: model) {
            window.orderOut(nil)
            Task {
                // Captions follow the saved cut; the window is already gone.
                try? await VideoTranscript.write(for: movie)
                exit(0)
            }
        })
        window.center()
        window.makeKeyAndOrderFront(nil)
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: .main) { _ in exit(0) }
        app.activate(ignoringOtherApps: true)
        withExtendedLifetime((model, window)) { app.run() }
    }
}

@available(macOS 15.0, *)
private struct PlayerView: NSViewRepresentable {
    let model: VideoEditorModel

    func makeNSView(context: Context) -> AVPlayerView {
        let view = AVPlayerView()
        view.player = model.player
        view.controlsStyle = .floating
        view.showsFullScreenToggleButton = true
        view.allowsPictureInPicturePlayback = true
        model.playerView = view
        return view
    }

    func updateNSView(_ view: AVPlayerView, context: Context) {}
}

@available(macOS 15.0, *)
private struct VideoEditorView: View {
    @ObservedObject var model: VideoEditorModel
    let saved: () -> Void

    var body: some View {
        VStack(spacing: 0) {
            PlayerView(model: model)
                .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                .padding(.horizontal, 16).padding(.top, 36)
            transcript.padding(.horizontal, 16).padding(.top, 12)
            controls.padding(16)
        }
        .background(Color(white: 0.07))
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
        .onChange(of: model.backdrop) { model.restyle() }
        .onChange(of: model.custom) { model.restyle() }
        .onChange(of: model.zoom) { model.restyle() }
    }

    /// The words, to cut by clicking: struck through when removed.
    @ViewBuilder private var transcript: some View {
        if let words = model.words {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Transcript · click a word to cut it").font(BrainzFont.font(12, .medium))
                        .foregroundStyle(.white.opacity(0.55))
                    Spacer()
                    if !model.fillers.isEmpty {
                        let all = Set(model.fillers).isSubset(of: model.removed)
                        Button(action: model.removeFillers) {
                            Label(all ? "Keep filler words" : "Remove \(model.fillers.count) filler word\(model.fillers.count == 1 ? "" : "s")",
                                  systemImage: "scissors")
                                .font(BrainzFont.font(12, .semibold))
                                .padding(.horizontal, 10).frame(height: 26)
                                .background(.white.opacity(0.08), in: Capsule())
                        }
                        .buttonStyle(.plain)
                    }
                }
                ScrollView {
                    WordFlow(spacing: 4) {
                        ForEach(Array(words.enumerated()), id: \.offset) { index, word in
                            let cut = model.removed.contains(index)
                            Text(word.text)
                                .font(BrainzFont.font(13))
                                .strikethrough(cut, color: .white.opacity(0.5))
                                .foregroundStyle(cut ? .white.opacity(0.35) : word.isFiller ? honey : .white.opacity(0.9))
                                .padding(.horizontal, 3).padding(.vertical, 1)
                                .background(cut ? Color.white.opacity(0.06) : .clear, in: RoundedRectangle(cornerRadius: 4))
                                .contentShape(Rectangle())
                                .onTapGesture { model.toggle(index) }
                                .accessibilityAddTraits(.isButton)
                                .accessibilityLabel(cut ? "\(word.text), cut" : word.text)
                        }
                    }
                }
                .frame(maxHeight: 120)
            }
        } else if model.transcribing {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Reading the transcript…").font(BrainzFont.font(12)).foregroundStyle(.white.opacity(0.55))
                Spacer()
            }
        }
    }

    private var controls: some View {
        HStack(spacing: 14) {
            Button(action: model.beginTrim) {
                Label("Trim", systemImage: "timeline.selection").font(BrainzFont.font(13, .semibold))
                    .padding(.horizontal, 12).frame(height: 32)
                    .background(.white.opacity(0.08), in: Capsule())
            }
            .buttonStyle(.plain)
            .keyboardShortcut("t", modifiers: .command)
            if let trim = model.trim {
                HStack(spacing: 6) {
                    Text("\(clock(trim.start)) – \(clock(trim.end))").font(BrainzFont.font(12, .medium)).monospacedDigit()
                        .foregroundStyle(.white.opacity(0.7))
                    Button(action: model.resetTrim) { Image(systemName: "xmark.circle.fill").foregroundStyle(.white.opacity(0.45)) }
                        .buttonStyle(.plain).help("Undo trim").accessibilityLabel("Undo trim")
                }
            }
            Rectangle().fill(.white.opacity(0.12)).frame(width: 1, height: 24)
            HStack(spacing: 5) {
                ForEach(VideoBackdrop.allCases.filter { $0 != .custom }) { backdrop in
                    Button { model.backdrop = backdrop } label: { BackdropSwatch(backdrop: backdrop, selected: model.backdrop == backdrop) }
                        .buttonStyle(.plain).help(backdrop.label).accessibilityLabel(backdrop.label)
                }
                ColorPicker("", selection: Binding(get: { model.custom }, set: { model.custom = $0; model.backdrop = .custom }),
                            supportsOpacity: false)
                    .labelsHidden().frame(width: 26)
                    .overlay(Circle().strokeBorder(model.backdrop == .custom ? honey : .clear, lineWidth: 2).allowsHitTesting(false))
                    .accessibilityLabel("Custom background color")
            }
            Toggle(isOn: $model.zoom) {
                Label("Zoom on clicks", systemImage: "plus.magnifyingglass").font(BrainzFont.font(13, .medium))
            }
            .toggleStyle(.switch).tint(honey)
            .disabled(model.clicks.isEmpty)
            .help(model.clicks.isEmpty ? "No clicks were recorded" : "Zoom toward each click")
            Spacer()
            if let problem = model.problem {
                Text(problem).font(BrainzFont.font(12)).foregroundStyle(.orange).lineLimit(2)
            }
            if model.saving {
                ProgressView().controlSize(.small)
                Text("Saving…").font(BrainzFont.font(13, .medium))
            } else {
                Button {
                    Task { if await model.save() { saved() } }
                } label: {
                    Text("Save").font(BrainzFont.font(13, .semibold))
                        .padding(.horizontal, 18).frame(height: 32)
                        .background(honey, in: Capsule()).foregroundStyle(.black)
                }
                .buttonStyle(.plain)
                .keyboardShortcut("s", modifiers: .command)
                .accessibilityLabel("Save and copy video")
            }
        }
    }

    private func clock(_ seconds: Double) -> String {
        let whole = max(0, Int(seconds.rounded()))
        return String(format: "%d:%02d", whole / 60, whole % 60)
    }
}

/// Lays words out left to right, wrapping like a paragraph.
@available(macOS 15.0, *)
private struct WordFlow: Layout {
    var spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 600
        var x = 0.0, y = 0.0, line = 0.0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width { x = 0; y += line + spacing; line = 0 }
            x += size.width + spacing
            line = max(line, size.height)
        }
        return CGSize(width: width, height: y + line)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var x = bounds.minX, y = bounds.minY, line = 0.0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > bounds.minX, x + size.width > bounds.maxX { x = bounds.minX; y += line + spacing; line = 0 }
            view.place(at: CGPoint(x: x, y: y), proposal: ProposedViewSize(size))
            x += size.width + spacing
            line = max(line, size.height)
        }
    }
}
