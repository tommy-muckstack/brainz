import AppKit
import CoreImage
import ScreenCaptureKit
import SwiftUI

// Each selection and each pause invalidates all previously issued stream tokens.
// Local preview never authorizes a frame for the audience.
struct PresentationGate {
    private(set) var generation = 0
    private(set) var previewed = false
    private(set) var sharing = false
    private(set) var active = false

    mutating func blank() {
        generation += 1
        active = false
        previewed = false
        sharing = false
    }

    mutating func select() -> Int {
        blank()
        active = true
        return generation
    }

    mutating func receive(_ token: Int) -> Bool {
        guard active && token == generation else { return false }
        previewed = true
        return sharing
    }

    mutating func show() {
        if active && previewed { sharing = true }
    }
}

@available(macOS 14.0, *)
@MainActor
private final class PresentationOutput: NSObject, @preconcurrency SCStreamOutput, SCStreamDelegate {
    weak var owner: PresentationController?
    let token: Int
    init(_ owner: PresentationController, token: Int) {
        self.owner = owner
        self.token = token
    }
    nonisolated func stream(_ stream: SCStream, didStopWithError error: Error) {
        DispatchQueue.main.async { [weak self] in
            guard let self, let owner = self.owner, owner.gate.generation == self.token else { return }
            owner.pause("Stream interrupted. Choose a window again or present one window.")
        }
    }
    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard let owner, owner.gate.generation == token, type == .screen else { return }
        guard sample.isValid,
              let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let raw = attachments.first?[.status] as? Int, let status = SCFrameStatus(rawValue: raw) else {
            owner.pause()
            return
        }
        if status == .started { return }
        if status == .idle {
            // ScreenCaptureKit sends idle heartbeats while content is unchanged.
            owner.heartbeat = ProcessInfo.processInfo.systemUptime
            return
        }
        guard status == .complete, let buffer = sample.imageBuffer else { owner.pause(); return }
        let image = CIImage(cvPixelBuffer: buffer)
        guard let frame = owner.context.createCGImage(image, from: image.extent) else { owner.pause(); return }
        owner.receive(NSImage(cgImage: frame, size: .zero), token: token)
    }
}

@available(macOS 14.0, *)
@MainActor
private final class PresentationController: NSObject, ObservableObject, NSWindowDelegate {
    let context = CIContext(options: [.cacheIntermediates: false])
    private let output = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 480, height: 270),
                                  styleMask: [.titled, .resizable, .closable], backing: .buffered, defer: false)
    private let controls = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 360, height: 466),
                                   styleMask: [.titled, .closable, .nonactivatingPanel], backing: .buffered, defer: false)
    private let picture = NSImageView()
    private var stream: SCStream?
    private var handler: PresentationOutput?
    private var watchdog: Timer?
    private var transition: Task<Void, Never>?
    private var ending = false
    var gate = PresentationGate()
    var heartbeat: TimeInterval = 0
    @Published var choices: [VideoWindowChoice] = []
    @Published var selected = "Choose window"
    @Published var preview: NSImage?
    @Published var message = "Select a window for a private preview."
    @Published var access = false
    @Published var showing = false

    func run() {
        output.title = "Brainz Presentation"
        output.contentAspectRatio = NSSize(width: 16, height: 9)
        output.contentMinSize = NSSize(width: 320, height: 180)
        output.backgroundColor = NSColor(calibratedWhite: 0.10, alpha: 1)
        picture.imageScaling = .scaleProportionallyUpOrDown
        output.contentView = picture
        controls.title = "Present multiple windows"
        controls.level = .floating
        controls.sharingType = .none
        controls.hidesOnDeactivate = false
        controls.contentView = NSHostingView(rootView: PresentationControls(model: self))
        for window in [output, controls] {
            window.isReleasedWhenClosed = false
            window.delegate = self
        }
        if let area = NSScreen.main?.visibleFrame {
            output.setFrameTopLeftPoint(NSPoint(x: area.minX + 12, y: area.maxY - 12))
            controls.setFrameTopLeftPoint(NSPoint(x: area.maxX - 372, y: area.maxY - 12))
        }
        output.orderFrontRegardless()
        controls.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        let workspace = NSWorkspace.shared.notificationCenter
        for name in [NSWorkspace.screensDidSleepNotification, NSWorkspace.willSleepNotification,
                     NSWorkspace.sessionDidResignActiveNotification] {
            workspace.addObserver(self, selector: #selector(interrupt), name: name, object: nil)
        }
        NotificationCenter.default.addObserver(self, selector: #selector(interrupt),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        DistributedNotificationCenter.default().addObserver(self, selector: #selector(interrupt),
            name: Notification.Name("com.apple.screenIsLocked"), object: nil)
        FileHandle.standardInput.readabilityHandler = { [weak self] handle in
            // No input commands. EOF or unexpected input ends the private session.
            _ = handle.readData(ofLength: 1)
            handle.readabilityHandler = nil
            DispatchQueue.main.async { [weak self] in self?.finish(remind: false) }
        }
        refresh()
        NSApp.run()
    }

    func refresh(request: Bool = false) {
        pause("Choose a window for a private preview.")
        choices = []
        access = CGPreflightScreenCaptureAccess() || (request && CGRequestScreenCaptureAccess())
        guard access else {
            message = "Allow Screen Recording for Brainz Capture to preview and show selected windows."
            return
        }
        let generation = gate.generation
        Task {
            let windows = await VideoSetup.windowChoices()
            guard generation == gate.generation, !ending else { return }
            let documents = (ProcessInfo.processInfo.environment["BRAINZ_DOCUMENTS"] ?? "")
                .split(separator: ",").prefix(64).compactMap { UInt32($0) }
            choices = windows.filter { choice in
                guard let app = choice.window.owningApplication, let running = NSRunningApplication(processIdentifier: app.processID),
                      running.activationPolicy == .regular else { return false }
                if app.processID == getppid() { return documents.contains(choice.window.windowID) }
                return !app.bundleIdentifier.hasPrefix("app.brainz.")
            }
            if choices.isEmpty { message = "No eligible windows. Check access and try again." }
        }
    }

    // Drain the previous stream before starting a replacement. A late start
    // completes before the queued stop, and its token is already invalid.
    func pause(_ text: String = "Presentation paused. Choose a window again.") {
        gate.blank()
        picture.image = nil
        picture.displayIfNeeded()
        preview = nil
        showing = false
        selected = "Choose window"
        message = text
        watchdog?.invalidate()
        watchdog = nil
        if let stream {
            self.stream = nil
            let prior = transition
            transition = Task {
                await prior?.value
                try? await stream.stopCapture()
            }
        }
        handler = nil
    }

    @objc private func interrupt() { pause(); choices = [] }

    func select(_ choice: VideoWindowChoice) {
        pause("Preparing preview…")
        let token = gate.select()
        selected = choice.label
        let prior = transition
        transition = Task {
            await prior?.value
            guard gate.generation == token, !ending else { return }
            let source = choice.window
            let configuration = SCStreamConfiguration()
            let scale = min(2, 1920 / source.frame.width, 1080 / source.frame.height)
            configuration.width = max(2, Int(source.frame.width * scale))
            configuration.height = max(2, Int(source.frame.height * scale))
            configuration.queueDepth = 3
            configuration.minimumFrameInterval = CMTime(value: 1, timescale: 24)
            configuration.pixelFormat = kCVPixelFormatType_32BGRA
            configuration.capturesAudio = false
            configuration.showsCursor = true
            configuration.preservesAspectRatio = true
            configuration.ignoreShadowsSingleWindow = true
            if #available(macOS 15.0, *) { configuration.captureMicrophone = false }
            let sink = PresentationOutput(self, token: token)
            let next = SCStream(filter: SCContentFilter(desktopIndependentWindow: source),
                                configuration: configuration, delegate: sink)
            do {
                try next.addStreamOutput(sink, type: .screen, sampleHandlerQueue: .main)
                stream = next
                handler = sink
                heartbeat = ProcessInfo.processInfo.systemUptime
                startWatchdog(source.windowID)
                try await next.startCapture()
            } catch {
                if gate.generation == token { pause("Capture unavailable. Check access or use Present a window.") }
            }
        }
    }

    private func startWatchdog(_ id: CGWindowID) {
        let timer = Timer(timeInterval: 0.5, target: self, selector: #selector(checkSource), userInfo: id, repeats: true)
        watchdog = timer
        RunLoop.main.add(timer, forMode: .common)
    }

    @objc private func checkSource(_ timer: Timer) {
        guard let id = timer.userInfo as? CGWindowID,
              ProcessInfo.processInfo.systemUptime - heartbeat < 3,
              CGPreflightScreenCaptureAccess(),
              let windows = CGWindowListCopyWindowInfo(.optionIncludingWindow, id) as? [[String: Any]],
              windows.first?[kCGWindowIsOnscreen as String] as? Bool == true else { interrupt(); return }
    }

    func receive(_ image: NSImage, token: Int) {
        guard token == gate.generation, gate.active else { return }
        heartbeat = ProcessInfo.processInfo.systemUptime
        let first = preview == nil
        preview = image
        if gate.receive(token) { picture.image = image }
        if first { message = "Only you see this preview. The output is blank." }
    }

    func show() {
        guard let preview, gate.previewed else { return }
        gate.show()
        picture.image = preview
        showing = true
        message = "Showing this window in Brainz Presentation."
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool { finish(); return false }

    func finish(remind: Bool = true) {
        guard !ending else { return }
        ending = true
        pause("Output blank. Stop sharing in your meeting app.")
        FileHandle.standardInput.readabilityHandler = nil
        NotificationCenter.default.removeObserver(self)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        DistributedNotificationCenter.default().removeObserver(self)
        if remind {
            let alert = NSAlert()
            alert.messageText = "Stop sharing in Meet or Zoom"
            alert.informativeText = "Brainz Presentation is blank. End sharing in your meeting app."
            alert.addButton(withTitle: "Done")
            alert.runModal()
        }
        NSApp.stop(nil)
        NSApp.postEvent(NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [],
            timestamp: 0, windowNumber: 0, context: nil, subtype: 0, data1: 0, data2: 0)!, atStart: true)
    }
}

@available(macOS 14.0, *)
private struct PresentationControls: View {
    @ObservedObject var model: PresentationController
    var body: some View {
        VStack(spacing: 12) {
            Text("Share **Brainz Presentation** under Windows in Meet or Zoom.")
            HStack {
                Menu(model.selected) {
                    ForEach(model.choices.indices, id: \.self) { index in
                        Button(model.choices[index].label) { model.select(model.choices[index]) }
                    }
                }.disabled(model.choices.isEmpty).lineLimit(1)
                Button("Refresh") { model.refresh() }.help("Blank output and refresh available windows")
            }
            ZStack {
                Color.black.opacity(0.85)
                if let preview = model.preview { Image(nsImage: preview).resizable().scaledToFit() }
                else { Image(systemName: "display").font(.largeTitle).foregroundStyle(Color.gray) }
            }.frame(height: 168).clipShape(RoundedRectangle(cornerRadius: 8))
            Text(model.message).font(.callout).frame(height: 36)
            if model.access {
                HStack {
                    Button("Pause") { model.pause() }.keyboardShortcut("p", modifiers: [.command])
                    Button("Show this window") { model.show() }
                        .buttonStyle(.borderedProminent).disabled(model.preview == nil || model.showing)
                }
            } else {
                HStack {
                    Button("Open Settings") {
                        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture") { NSWorkspace.shared.open(url) }
                    }
                    Button("Try again") { model.refresh(request: true) }
                }
            }
            Text("Viewers can see tab changes in this window. Use a dedicated browser window.").font(.callout).foregroundStyle(.secondary)
            Button("End presentation") { model.finish() }
        }.multilineTextAlignment(.center).padding(16).frame(width: 360, height: 466)
            .onExitCommand { model.pause() }
    }
}

@MainActor
func runPresentation() {
    guard #available(macOS 14.0, *),
          ProcessInfo.processInfo.environment["BRAINZ_DOCUMENTS"] != nil,
          isatty(fileno(stdin)) == 0 else { exit(1) }
    NSApplication.shared.setActivationPolicy(.accessory)
    PresentationController().run()
}
