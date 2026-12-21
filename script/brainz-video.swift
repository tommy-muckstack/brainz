import AppKit
import AVFoundation
import ScreenCaptureKit
import SwiftUI

// Screen recording. Setup shows a live camera bubble and microphone meter
// while you choose an area, a window or a whole screen. After a short
// countdown it records native-resolution 60 fps video with the camera,
// clean narration, Mac audio, click ripples and drag trails. Pause, mute,
// restart or discard at any time. The saved file is one H.264 track and one
// AAC track, which plays everywhere it is pasted.

private let honey = Color(red: 0.99, green: 0.84, blue: 0.46)
private let honeyColor = NSColor(red: 0.99, green: 0.84, blue: 0.46, alpha: 1)
/// The selection overlay sits above the menu bar and Dock but below menus,
/// so the camera and microphone pickers can open over it.
private let overlayLevel = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue - 2)
private let chromeLevel = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue - 1)

/// Host-clock seconds, the clock capture sample times are stamped with.
func hostSeconds() -> Double { CMClockGetTime(CMClockGetHostTimeClock()).seconds }

enum VideoSource: String, CaseIterable, Identifiable {
    case area, window, screen
    var id: String { rawValue }
    var label: String { rawValue.capitalized }
    var symbol: String {
        switch self {
        case .area: return "rectangle.dashed"
        case .window: return "macwindow"
        case .screen: return "display"
        }
    }
    var hint: String {
        switch self {
        case .area: return "Drag to select an area · Click for the whole screen"
        case .window: return "Click a window to record it"
        case .screen: return "Click a screen to record it"
        }
    }
}

enum CameraSize: String, CaseIterable, Identifiable {
    case small, medium, large
    var id: String { rawValue }
    var side: CGFloat {
        switch self {
        case .small: return 168
        case .medium: return 232
        case .large: return 312
        }
    }
}

enum CameraShape: String, CaseIterable, Identifiable {
    case circle, rounded
    var id: String { rawValue }
}

/// Choices carry over between recordings.
@MainActor
final class VideoOptions: ObservableObject {
    private let defaults: UserDefaults
    var needsCameraChoice: Bool { defaults.object(forKey: "BrainzVideo.camera") == nil }
    @Published var source: VideoSource { didSet { defaults.set(source.rawValue, forKey: "BrainzVideo.source") } }
    @Published var camera: Bool { didSet { defaults.set(camera, forKey: "BrainzVideo.camera") } }
    @Published var systemAudio: Bool { didSet { defaults.set(systemAudio, forKey: "BrainzVideo.systemAudio") } }
    @Published var microphone: Bool { didSet { defaults.set(microphone, forKey: "BrainzVideo.microphone") } }
    @Published var cameraID: String? { didSet { defaults.set(cameraID, forKey: "BrainzVideo.cameraID") } }
    @Published var microphoneID: String? { didSet { defaults.set(microphoneID, forKey: "BrainzVideo.microphoneID") } }
    @Published var cameraSize: CameraSize { didSet { defaults.set(cameraSize.rawValue, forKey: "BrainzVideo.cameraSize") } }
    @Published var cameraShape: CameraShape { didSet { defaults.set(cameraShape.rawValue, forKey: "BrainzVideo.cameraShape") } }
    @Published var clicks: Bool { didSet { defaults.set(clicks, forKey: "BrainzVideo.clicks") } }
    @Published var zoom: Bool { didSet { defaults.set(zoom, forKey: "BrainzVideo.zoom") } }
    /// Draw a larger, gliding pointer instead of recording the system one.
    @Published var smoothCursor: Bool { didSet { defaults.set(smoothCursor, forKey: "BrainzVideo.smoothCursor") } }
    @Published var backdrop: VideoBackdrop { didSet { defaults.set(backdrop.rawValue, forKey: "BrainzVideo.backdrop") } }
    @Published var custom: Color {
        didSet {
            if let color = NSColor(custom).usingColorSpace(.sRGB) {
                defaults.set([color.redComponent, color.greenComponent, color.blueComponent], forKey: "BrainzVideo.customColor")
            }
        }
    }

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        source = VideoSource(rawValue: defaults.string(forKey: "BrainzVideo.source") ?? "") ?? .area
        camera = defaults.bool(forKey: "BrainzVideo.camera")
        systemAudio = defaults.object(forKey: "BrainzVideo.systemAudio") as? Bool ?? true
        microphone = defaults.bool(forKey: "BrainzVideo.microphone")
        cameraID = defaults.string(forKey: "BrainzVideo.cameraID")
        microphoneID = defaults.string(forKey: "BrainzVideo.microphoneID")
        cameraSize = CameraSize(rawValue: defaults.string(forKey: "BrainzVideo.cameraSize") ?? "") ?? .medium
        cameraShape = CameraShape(rawValue: defaults.string(forKey: "BrainzVideo.cameraShape") ?? "") ?? .rounded
        clicks = defaults.object(forKey: "BrainzVideo.clicks") as? Bool ?? true
        zoom = defaults.object(forKey: "BrainzVideo.zoom") as? Bool ?? false
        smoothCursor = defaults.object(forKey: "BrainzVideo.smoothCursor") as? Bool ?? true
        backdrop = VideoBackdrop(rawValue: defaults.string(forKey: "BrainzVideo.backdrop") ?? "") ?? .none
        let stored = defaults.array(forKey: "BrainzVideo.customColor") as? [Double] ?? [0.98, 0.95, 0.89]
        custom = stored.count == 3 ? Color(red: stored[0], green: stored[1], blue: stored[2]) : Color(red: 0.98, green: 0.95, blue: 0.89)
    }

    var customComponents: [Double] {
        guard let color = NSColor(custom).usingColorSpace(.sRGB) else { return [0.98, 0.95, 0.89] }
        return [color.redComponent, color.greenComponent, color.blueComponent]
    }

    var style: VideoStyle {
        VideoStyle(backdrop: backdrop, custom: NSColor(custom), zoom: zoom)
    }

    func style(pointer: VideoPointer?) -> VideoStyle {
        VideoStyle(backdrop: backdrop, custom: NSColor(custom), zoom: zoom, pointer: pointer)
    }
}

// MARK: - Devices

enum VideoDevices {
    static func cameras() -> [AVCaptureDevice] {
        AVCaptureDevice.DiscoverySession(deviceTypes: [.builtInWideAngleCamera, .continuityCamera, .external],
                                         mediaType: .video, position: .unspecified).devices
    }

    static func microphones() -> [AVCaptureDevice] {
        AVCaptureDevice.DiscoverySession(deviceTypes: [.microphone, .external], mediaType: .audio, position: .unspecified).devices
    }

    static func camera(_ id: String?) -> AVCaptureDevice? {
        id.flatMap { AVCaptureDevice(uniqueID: $0) } ?? AVCaptureDevice.systemPreferredCamera ?? AVCaptureDevice.default(for: .video)
    }

    static func microphone(_ id: String?) -> AVCaptureDevice? {
        id.flatMap { AVCaptureDevice(uniqueID: $0) } ?? AVCaptureDevice.default(for: .audio)
    }

    /// The sharpest smooth format: full HD where the camera has it (the
    /// bubble is at most about 620 Retina pixels, so more only costs power),
    /// preferring 60 fps, then the most detail.
    static func bestFormat(_ device: AVCaptureDevice) -> (format: AVCaptureDevice.Format, rate: Double)? {
        device.formats.compactMap { format -> (AVCaptureDevice.Format, Double, Int32)? in
            let size = CMVideoFormatDescriptionGetDimensions(format.formatDescription)
            let rate = format.videoSupportedFrameRateRanges.map(\.maxFrameRate).max() ?? 0
            guard rate >= 24, size.width <= 3840 else { return nil }
            return (format, rate, size.height)
        }
        .max { left, right in
            let leftKey = (min(left.2, 1080), left.1 >= 50 ? 1 : 0, left.2), rightKey = (min(right.2, 1080), right.1 >= 50 ? 1 : 0, right.2)
            return leftKey < rightKey
        }
        .map { ($0.0, min(60, $0.1)) }
    }

    static func allowed(_ media: AVMediaType) async -> Bool {
        switch AVCaptureDevice.authorizationStatus(for: media) {
        case .authorized: return true
        case .notDetermined: return await AVCaptureDevice.requestAccess(for: media)
        default: return false
        }
    }
}

/// Device lists and the live microphone level, shared by setup and the bar.
@MainActor
final class VideoLive: ObservableObject {
    enum CameraState { case ready, starting, blocked, unavailable }
    @Published var cameraState: CameraState = .ready

    func cameraStarted(_ enabled: Bool) {
        if enabled {
            cameraState = .ready
        } else {
            cameraState = AVCaptureDevice.authorizationStatus(for: .video) == .denied ? .blocked : .unavailable
        }
    }
    @Published var cameras: [AVCaptureDevice] = VideoDevices.cameras()
    @Published var microphones: [AVCaptureDevice] = VideoDevices.microphones()
    @Published var level: Float = 0
}

// MARK: - The camera

/// The camera in a bubble you can drag anywhere. It is a real window, so the
/// screen recording films it; mirrored, like looking in a mirror.
@MainActor
final class CameraBubble: NSObject {
    private(set) var panel: NSPanel?
    private var view: CameraView?
    private var session: AVCaptureSession?
    private var device: AVCaptureDevice?
    private let sessionQueue = DispatchQueue(label: "app.brainz.capture.camera")
    /// The bubble stays inside this rect (the recorded area, once chosen).
    var bounds: CGRect?
    var isOn: Bool { panel != nil }
    private var request = 0
    var onMove: (() -> Void)?

    func show(_ options: VideoOptions, near anchor: CGRect) async {
        guard !isOn else { return }
        request += 1
        let pending = request
        guard await VideoDevices.allowed(.video), request == pending, let device = VideoDevices.camera(options.cameraID),
              let input = try? AVCaptureDeviceInput(device: device) else { return }
        let session = AVCaptureSession()
        session.beginConfiguration()
        guard session.canAddInput(input) else { return }
        session.addInput(input)
        session.commitConfiguration()
        // Set after the input is in, or the session's preset chooses for us.
        if let (format, rate) = VideoDevices.bestFormat(device), (try? device.lockForConfiguration()) != nil {
            device.activeFormat = format
            device.activeVideoMinFrameDuration = CMTime(value: 1, timescale: CMTimeScale(rate.rounded(.down)))
            device.unlockForConfiguration()
        }
        let side = Self.side(options.cameraSize, in: anchor)
        let view = CameraView(side: side, session: session, shape: options.cameraShape)
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: side, height: side),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isFloatingPanel = true
        panel.level = chromeLevel
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.isMovableByWindowBackground = true
        panel.contentView = view
        panel.setFrame(NSRect(x: anchor.minX + 24, y: anchor.minY + 24, width: side, height: side), display: true)
        panel.orderFrontRegardless()
        NotificationCenter.default.addObserver(self, selector: #selector(moved), name: NSWindow.didMoveNotification, object: panel)
        view.bloom()
        self.panel = panel
        self.view = view
        self.session = session
        self.device = device
        sessionQueue.async { session.startRunning() }
    }

    func hide() {
        request += 1 // Invalidate a pending permission request on cancel or stop.
        guard let panel else { return }
        NotificationCenter.default.removeObserver(self, name: NSWindow.didMoveNotification, object: panel)
        panel.orderOut(nil)
        self.panel = nil
        view = nil
        if let session { sessionQueue.async { session.stopRunning() } }
        session = nil
        device = nil
    }

    /// Switches camera, keeping the bubble where it is.
    func use(_ options: VideoOptions) async {
        guard let frame = panel?.frame else { return }
        let anchor = panel?.screen?.visibleFrame ?? frame
        hide()
        await show(options, near: anchor)
        if let panel { panel.setFrameOrigin(frame.origin); keepInside() }
    }

    func restyle(_ options: VideoOptions) {
        guard let panel, let session else { return }
        let side = Self.side(options.cameraSize, in: bounds ?? panel.screen?.frame ?? panel.frame)
        let view = CameraView(side: side, session: session, shape: options.cameraShape)
        panel.contentView = view
        let center = NSPoint(x: panel.frame.midX, y: panel.frame.midY)
        panel.setFrame(NSRect(x: center.x - side / 2, y: center.y - side / 2, width: side, height: side), display: true, animate: true)
        self.view = view
        keepInside()
    }

    /// Moves the bubble into `rect` if it isn't already there.
    func place(in rect: CGRect) {
        bounds = rect
        guard let panel else { return }
        let frame = Self.fitted(panel.frame, in: rect)
        panel.setFrame(frame, display: true)
        view?.resize(frame.width)
    }

    static func fitted(_ frame: CGRect, in rect: CGRect) -> CGRect {
        let shortEdge = min(rect.width, rect.height)
        let side = frame.width > shortEdge * 0.6 ? min(shortEdge, max(64, floor(shortEdge * 0.4))) : frame.width
        var fitted = CGRect(origin: frame.origin, size: CGSize(width: side, height: side))
        if !rect.contains(fitted) {
            let inset = min(20, (shortEdge - side) / 2)
            fitted.origin = CGPoint(x: rect.minX + inset, y: rect.minY + inset)
        }
        return fitted
    }

    func showEffects() {
        AVCaptureDevice.showSystemUserInterface(.videoEffects)
    }

    @objc private func moved() { keepInside() }

    private func keepInside() {
        guard let panel, let bounds else { return }
        var frame = panel.frame
        frame.origin.x = min(max(bounds.minX, frame.minX), bounds.maxX - frame.width)
        frame.origin.y = min(max(bounds.minY, frame.minY), bounds.maxY - frame.height)
        if frame != panel.frame { panel.setFrameOrigin(frame.origin) }
        onMove?()
    }

    private static func side(_ size: CameraSize, in rect: CGRect) -> CGFloat {
        min(size.side, max(96, min(rect.width, rect.height) * 0.4))
    }
}

private final class CameraView: NSView {
    private let preview: AVCaptureVideoPreviewLayer
    private let shape: CameraShape

    init(side: CGFloat, session: AVCaptureSession, shape: CameraShape) {
        preview = AVCaptureVideoPreviewLayer(session: session)
        self.shape = shape
        super.init(frame: NSRect(x: 0, y: 0, width: side, height: side))
        wantsLayer = true
        guard let layer else { return }
        layer.masksToBounds = false
        layer.shadowColor = NSColor.black.cgColor
        layer.shadowOpacity = 0.35
        layer.shadowRadius = 12
        layer.shadowOffset = CGSize(width: 0, height: -4)
        preview.videoGravity = .resizeAspectFill
        preview.masksToBounds = true
        preview.borderWidth = 2
        preview.borderColor = NSColor.white.withAlphaComponent(0.85).cgColor
        preview.backgroundColor = NSColor.black.cgColor
        if let connection = preview.connection, connection.isVideoMirroringSupported {
            connection.automaticallyAdjustsVideoMirroring = false
            connection.isVideoMirrored = true
        }
        layer.addSublayer(preview)
        resize(side)
    }

    required init?(coder: NSCoder) { nil }

    func resize(_ side: CGFloat) {
        setFrameSize(NSSize(width: side, height: side))
        let inset = bounds.insetBy(dx: 8, dy: 8)
        preview.frame = inset
        preview.cornerCurve = shape == .circle ? .circular : .continuous
        preview.cornerRadius = shape == .circle ? inset.width / 2 : inset.width * 0.27
        layer?.shadowPath = CGPath(roundedRect: inset, cornerWidth: preview.cornerRadius, cornerHeight: preview.cornerRadius, transform: nil)
    }

    // Added sublayers don't follow the backing scale; without this the
    // camera is drawn at 1× and filmed soft.
    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        let scale = window?.backingScaleFactor ?? 2
        layer?.contentsScale = scale
        preview.contentsScale = scale
    }

    override func resetCursorRects() { addCursorRect(bounds, cursor: .openHand) }

    func bloom() {
        let scale = CAKeyframeAnimation(keyPath: "transform.scale")
        scale.values = [0.72, 1.06, 0.98, 1.0]
        scale.keyTimes = [0, 0.58, 0.82, 1]
        scale.duration = 0.42
        let fade = CABasicAnimation(keyPath: "opacity")
        fade.fromValue = 0
        fade.toValue = 1
        fade.duration = 0.2
        layer?.add(scale, forKey: "bloom")
        layer?.add(fade, forKey: "fade")
    }
}

// MARK: - Choosing what to record

enum VideoTarget {
    case area(NSScreen, CGRect)
    case window(NSScreen, CGRect, SCWindow)
    case screen(NSScreen)

    var screen: NSScreen {
        switch self {
        case .area(let screen, _), .window(let screen, _, _), .screen(let screen): return screen
        }
    }

    /// AppKit global points.
    var frame: CGRect {
        switch self {
        case .area(_, let rect), .window(_, let rect, _): return rect
        case .screen(let screen): return screen.frame
        }
    }
}

/// A window you could record, front to back, in AppKit global points.
struct VideoWindowChoice {
    let window: SCWindow
    let frame: CGRect
    let label: String
}

/// AppKit global (bottom-left origin) ↔ Core Graphics global (top-left).
func flipped(_ rect: CGRect) -> CGRect {
    let height = NSScreen.screens.first?.frame.height ?? 0
    return CGRect(x: rect.minX, y: height - rect.maxY, width: rect.width, height: rect.height)
}

@MainActor
private final class KeyWindow: NSWindow {
    override var canBecomeKey: Bool { true }
}

/// Setup: dimmed overlays on every display, the toolbar, and a live camera
/// bubble and microphone meter. Returns what to record.
@MainActor
final class VideoSetup {
    let options: VideoOptions
    let live: VideoLive
    let camera: CameraBubble
    let narration: Narration
    private var overlays: [OverlayView] = []
    private var windows: [NSWindow] = []
    private var toolbar: NSPanel?
    private var continuation: CheckedContinuation<VideoTarget?, Never>?
    private(set) var choices: [VideoWindowChoice] = []
    /// What the pointer would pick right now, for every overlay to draw.
    var highlight: (rect: CGRect, label: String)? { didSet { overlays.forEach { $0.needsDisplay = true } } }
    var drag: CGRect? { didSet { overlays.forEach { $0.needsDisplay = true } } }

    init(options: VideoOptions, live: VideoLive, camera: CameraBubble, narration: Narration) {
        self.options = options
        self.live = live
        self.camera = camera
        self.narration = narration
    }

    func pick() async -> VideoTarget? {
        NSApp.activate(ignoringOtherApps: true)
        choices = await Self.windowChoices()
        let pointer = NSEvent.mouseLocation
        let home = NSScreen.screens.first { $0.frame.contains(pointer) } ?? NSScreen.main ?? NSScreen.screens[0]
        if options.microphone { await startMicrophone() }
        if options.camera { await enableCamera() }
        for screen in NSScreen.screens {
            let window = KeyWindow(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.level = overlayLevel
            window.isOpaque = false
            window.backgroundColor = .clear
            window.acceptsMouseMovedEvents = true
            window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            window.setFrame(screen.frame, display: false)
            let view = OverlayView(frame: NSRect(origin: .zero, size: screen.frame.size), screen: screen, setup: self)
            window.contentView = view
            window.makeKeyAndOrderFront(nil)
            window.invalidateCursorRects(for: view)
            windows.append(window)
            overlays.append(view)
        }
        windows.first { $0.frame.contains(pointer) }?.makeKey()
        showToolbar(on: home)
        refreshHighlight(at: pointer)
        return await withCheckedContinuation { continuation = $0 }
    }

    private func showToolbar(on screen: NSScreen) {
        let size = NSSize(width: 1000, height: 92)
        let panel = NSPanel(contentRect: NSRect(origin: .zero, size: size),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = chromeLevel
        panel.hidesOnDeactivate = false
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.contentView = NSHostingView(rootView: SetupToolbar(options: options, live: live, setup: self))
        panel.setFrameOrigin(NSPoint(x: screen.frame.midX - size.width / 2, y: screen.visibleFrame.maxY - size.height - 16))
        panel.orderFrontRegardless()
        toolbar = panel
        // The color panel has to sit above the overlay to be usable.
        NSColorPanel.shared.level = NSWindow.Level(rawValue: chromeLevel.rawValue + 1)
    }

    // MARK: Toolbar actions

    func choose(_ source: VideoSource) {
        options.source = source
        drag = nil
        refreshHighlight(at: NSEvent.mouseLocation)
    }

    func screenOnly() {
        options.camera = false
        live.cameraState = .ready
        camera.hide()
    }

    func enableCamera(_ device: AVCaptureDevice? = nil) async {
        guard live.cameraState != .starting else { return }
        live.cameraState = .starting
        if let device { options.cameraID = device.uniqueID }
        if camera.isOn {
            await camera.use(options)
        } else {
            let screen = NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) } ?? NSScreen.screens[0]
            await camera.show(options, near: screen.visibleFrame)
        }
        live.cameras = VideoDevices.cameras()
        if camera.isOn { options.camera = true }
        live.cameraStarted(camera.isOn)
    }

    func pickMicrophone(_ device: AVCaptureDevice?) async {
        guard let device else {
            options.microphone = false
            narration.stop()
            live.level = 0
            return
        }
        options.microphoneID = device.uniqueID
        options.microphone = true
        await startMicrophone()
    }

    private func startMicrophone() async {
        guard await VideoDevices.allowed(.audio), let device = VideoDevices.microphone(options.microphoneID),
              narration.listen(to: device) else {
            options.microphone = false
            return
        }
        narration.onLevel = { [weak live] level in live?.level = level }
    }

    func restyleCamera() { camera.restyle(options) }

    func cancel() { done(nil) }

    func wholeScreen() {
        let screen = NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) } ?? NSScreen.screens[0]
        done(.screen(screen))
    }

    // MARK: Pointer

    func refreshHighlight(at point: NSPoint) {
        switch options.source {
        case .area:
            highlight = nil
        case .screen:
            highlight = NSScreen.screens.first { $0.frame.contains(point) }.map { screen in
                (screen.frame, screen.localizedName)
            }
        case .window:
            highlight = choices.first { $0.frame.contains(point) }.map { ($0.frame, $0.label) }
        }
    }

    func choose(at point: NSPoint, on screen: NSScreen) {
        guard live.cameraState == .ready else { return }
        switch options.source {
        case .area:
            if let drag, drag.width >= 24, drag.height >= 24 {
                done(.area(screen, drag.integral))
            } else {
                done(.screen(screen))
            }
        case .screen:
            done(.screen(NSScreen.screens.first { $0.frame.contains(point) } ?? screen))
        case .window:
            guard let choice = choices.first(where: { $0.frame.contains(point) }) else { return }
            let home = NSScreen.screens.max { left, right in
                left.frame.intersection(choice.frame).width * left.frame.intersection(choice.frame).height
                    < right.frame.intersection(choice.frame).width * right.frame.intersection(choice.frame).height
            } ?? screen
            done(.window(home, choice.frame.intersection(home.frame).integral, choice.window))
        }
    }

    private func done(_ target: VideoTarget?) {
        for window in windows { window.orderOut(nil) }
        windows = []
        overlays = []
        toolbar?.orderOut(nil)
        toolbar = nil
        NSColorPanel.shared.orderOut(nil)
        continuation?.resume(returning: target)
        continuation = nil
    }

    /// Ordinary app windows, front to back, never our own.
    static func windowChoices() async -> [VideoWindowChoice] {
        guard let content = try? await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true) else { return [] }
        let order = (CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? [])
            .compactMap { $0[kCGWindowNumber as String] as? CGWindowID }
        let rank = Dictionary(order.enumerated().map { ($1, $0) }, uniquingKeysWith: { first, _ in first })
        return content.windows
            .filter { window in
                window.windowLayer == 0 && window.isOnScreen && window.frame.width >= 80 && window.frame.height >= 60
                    && window.owningApplication?.processID != getpid()
            }
            .sorted { (rank[$0.windowID] ?? .max) < (rank[$1.windowID] ?? .max) }
            .map { window in
                let app = window.owningApplication?.applicationName ?? "Window"
                let title = window.title.flatMap { $0.isEmpty ? nil : $0 }
                return VideoWindowChoice(window: window, frame: flipped(window.frame), label: title.map { "\(app) — \($0)" } ?? app)
            }
    }
}

private final class OverlayView: NSView {
    let screen: NSScreen
    private weak var setup: VideoSetup?
    private var anchor: NSPoint?

    init(frame: NSRect, screen: NSScreen, setup: VideoSetup) {
        self.screen = screen
        self.setup = setup
        super.init(frame: frame)
    }

    required init?(coder: NSCoder) { nil }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func viewDidMoveToWindow() { window?.makeFirstResponder(self) }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: setup?.options.source == .area ? .crosshair : .pointingHand)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect, .cursorUpdate],
                                       owner: self, userInfo: nil))
    }

    private func global(_ event: NSEvent) -> NSPoint {
        let local = convert(event.locationInWindow, from: nil)
        return NSPoint(x: local.x + screen.frame.minX, y: local.y + screen.frame.minY)
    }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { setup?.cancel() } else if event.keyCode == 36 { setup?.wholeScreen() }
    }

    override func mouseMoved(with event: NSEvent) {
        window?.invalidateCursorRects(for: self)
        setup?.refreshHighlight(at: global(event))
    }

    override func mouseDown(with event: NSEvent) {
        anchor = global(event)
        setup?.drag = nil
    }

    override func mouseDragged(with event: NSEvent) {
        guard let anchor, setup?.options.source == .area else { return }
        let point = global(event)
        setup?.drag = NSRect(x: min(anchor.x, point.x), y: min(anchor.y, point.y),
                             width: abs(point.x - anchor.x), height: abs(point.y - anchor.y)).intersection(screen.frame)
    }

    override func mouseUp(with event: NSEvent) {
        setup?.choose(at: global(event), on: screen)
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.black.withAlphaComponent(0.34).setFill()
        bounds.fill()
        guard let setup else { return }
        let target: (CGRect, String)?
        if let drag = setup.drag {
            target = (drag, "\(Int(drag.width)) × \(Int(drag.height))")
        } else {
            target = setup.highlight.map { ($0.rect, $0.label) }
        }
        guard let (rect, label) = target else { return }
        let local = rect.offsetBy(dx: -screen.frame.minX, dy: -screen.frame.minY)
        guard local.intersects(bounds) else { return }
        let radius: CGFloat = setup.options.source == .window && setup.drag == nil ? 10 : 2
        let cutout = NSBezierPath(roundedRect: local, xRadius: radius, yRadius: radius)
        NSGraphicsContext.current?.compositingOperation = .copy
        NSColor.clear.setFill()
        cutout.fill()
        NSGraphicsContext.current?.compositingOperation = .sourceOver
        let border = NSBezierPath(roundedRect: local.insetBy(dx: -1.5, dy: -1.5), xRadius: radius + 1.5, yRadius: radius + 1.5)
        border.lineWidth = 3
        honeyColor.setStroke()
        border.stroke()
        let attributes: [NSAttributedString.Key: Any] = [.font: BrainzFont.family.flatMap { NSFont(name: $0, size: 12) }.map { NSFontManager.shared.convert($0, toHaveTrait: .boldFontMask) } ?? NSFont.systemFont(ofSize: 12, weight: .semibold), .foregroundColor: NSColor.black]
        let text = label as NSString
        let size = text.size(withAttributes: attributes)
        let width = min(size.width + 20, max(80, local.width))
        var box = NSRect(x: local.minX, y: local.minY - size.height - 14, width: width, height: size.height + 8)
        if box.minY < 6 { box.origin.y = local.minY + 8; box.origin.x += 8 }
        honeyColor.setFill()
        NSBezierPath(roundedRect: box, xRadius: box.height / 2, yRadius: box.height / 2).fill()
        text.draw(with: box.insetBy(dx: 10, dy: 4), options: [.truncatesLastVisibleLine, .usesLineFragmentOrigin], attributes: attributes)
    }
}

private struct SetupToolbar: View {
    @ObservedObject var options: VideoOptions
    @ObservedObject var live: VideoLive
    let setup: VideoSetup

    var body: some View {
        VStack(spacing: 8) {
            HStack(spacing: 7) {
                sourcePicker
                divider
                cameraMenu
                microphoneMenu
                toggle(options.systemAudio ? "speaker.wave.2.fill" : "speaker.slash.fill", "Mac audio", $options.systemAudio)
                divider
                toggle("cursorarrow.click.2", "Clicks", $options.clicks)
                toggle("plus.magnifyingglass", "Zoom", $options.zoom)
                toggle("cursorarrow.motionlines", "Smooth cursor", $options.smoothCursor)
                backgroundMenu
                Spacer(minLength: 0)
                Button(action: setup.cancel) {
                    Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).frame(width: 28, height: 28)
                        .background(.white.opacity(0.08), in: Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Cancel")
            }
            .padding(.horizontal, 12)
            .frame(height: 56)
            .background(.ultraThinMaterial, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            .background(Color.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 18, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(.white.opacity(0.12)))
            .shadow(color: .black.opacity(0.35), radius: 18, y: 8)
            HStack(spacing: 14) {
                switch live.cameraState {
                case .ready:
                    Text(options.source.hint + " · Esc to cancel")
                    if options.needsCameraChoice {
                        Divider().frame(height: 14)
                        Text("Include your camera?")
                        Button("Enable camera") { Task { await setup.enableCamera() } }.foregroundStyle(honey)
                        Button("Screen only", action: setup.screenOnly)
                    }
                case .starting:
                    Text("Starting camera… Allow camera access if macOS asks.")
                case .blocked:
                    Text("Camera access is off")
                    Button("Open Camera Settings") {
                        setup.cancel()
                        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Camera") {
                            NSWorkspace.shared.open(url)
                        }
                    }.foregroundStyle(honey)
                    Button("Screen only", action: setup.screenOnly)
                case .unavailable:
                    Text("Camera unavailable")
                    Button("Retry") { Task { await setup.enableCamera() } }.foregroundStyle(honey)
                    Button("Screen only", action: setup.screenOnly)
                }
            }
                .buttonStyle(.plain)
                .font(BrainzFont.font(12, .medium))
                .padding(.horizontal, 12).padding(.vertical, 5)
                .background(Capsule().fill(Color.black.opacity(0.6)))
                .foregroundStyle(.white.opacity(0.85))
                .animation(.easeOut(duration: 0.15), value: options.source)
        }
        .frame(width: 1000, height: 92, alignment: .top)
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
    }

    private var divider: some View { Rectangle().fill(.white.opacity(0.12)).frame(width: 1, height: 26) }

    private var sourcePicker: some View {
        HStack(spacing: 2) {
            ForEach(VideoSource.allCases) { source in
                let selected = options.source == source
                Button { withAnimation(.spring(response: 0.28, dampingFraction: 0.8)) { setup.choose(source) } } label: {
                    HStack(spacing: 5) {
                        Image(systemName: source.symbol).font(.system(size: 12, weight: .semibold))
                        Text(source.label).font(BrainzFont.font(12, .semibold))
                    }
                    .fixedSize()
                    .padding(.horizontal, 10).frame(height: 30)
                    .foregroundStyle(selected ? Color.black : .white.opacity(0.75))
                    .background(selected ? honey : .clear, in: RoundedRectangle(cornerRadius: 9, style: .continuous))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Record \(source.label.lowercased())")
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(3)
        .background(.white.opacity(0.07), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    private func name(_ device: AVCaptureDevice?, off: String) -> String {
        device?.localizedName ?? off
    }

    private var cameraMenu: some View {
        Menu {
            ForEach(live.cameras, id: \.uniqueID) { device in
                Button { Task { await setup.enableCamera(device) } } label: {
                    if options.camera && VideoDevices.camera(options.cameraID)?.uniqueID == device.uniqueID {
                        Label(device.localizedName, systemImage: "checkmark")
                    } else {
                        Text(device.localizedName)
                    }
                }
            }
            if live.cameras.isEmpty {
                Button("Enable camera") { Task { await setup.enableCamera() } }
            }
            Button("Screen only", action: setup.screenOnly)
            Divider()
            Picker("Size", selection: Binding(get: { options.cameraSize }, set: { options.cameraSize = $0; setup.restyleCamera() })) {
                ForEach(CameraSize.allCases) { Text($0.rawValue.capitalized).tag($0) }
            }
            Picker("Shape", selection: Binding(get: { options.cameraShape }, set: { options.cameraShape = $0; setup.restyleCamera() })) {
                Text("Circle").tag(CameraShape.circle)
                Text("Rounded square").tag(CameraShape.rounded)
            }
            Divider()
            Button("Video effects…") { setup.camera.showEffects() }
        } label: {
            let enabled = options.camera && live.cameraState == .ready
            chip(symbol: enabled ? "video.fill" : "video.slash.fill", on: enabled,
                 title: enabled ? name(VideoDevices.camera(options.cameraID), off: "Camera") : "Camera off")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .frame(maxWidth: 158)
        .disabled(live.cameraState == .starting)
        .accessibilityLabel("Camera")
    }

    private var microphoneMenu: some View {
        Menu {
            ForEach(live.microphones, id: \.uniqueID) { device in
                Button { Task { await setup.pickMicrophone(device) } } label: {
                    if options.microphone && VideoDevices.microphone(options.microphoneID)?.uniqueID == device.uniqueID {
                        Label(device.localizedName, systemImage: "checkmark")
                    } else {
                        Text(device.localizedName)
                    }
                }
            }
            Button("No microphone") { Task { await setup.pickMicrophone(nil) } }
        } label: {
            chip(symbol: options.microphone ? "mic.fill" : "mic.slash.fill", on: options.microphone,
                 title: options.microphone ? name(VideoDevices.microphone(options.microphoneID), off: "Microphone") : "No microphone",
                 level: options.microphone ? live.level : nil)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .frame(maxWidth: 158)
        .accessibilityLabel("Microphone")
    }

    private func chip(symbol: String, on: Bool, title: String, level: Float? = nil) -> some View {
        HStack(spacing: 6) {
            Image(systemName: symbol).font(.system(size: 12, weight: .semibold))
                .foregroundStyle(on ? honey : .white.opacity(0.5))
            Text(title).font(BrainzFont.font(12, .medium)).lineLimit(1).truncationMode(.tail).frame(maxWidth: 112, alignment: .leading)
            if let level { LevelMeter(level: level).frame(width: 18, height: 14) }
            Image(systemName: "chevron.down").font(.system(size: 8, weight: .bold)).foregroundStyle(.white.opacity(0.45))
        }
        .padding(.horizontal, 10).frame(height: 34)
        .background(.white.opacity(on ? 0.1 : 0.05), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        .contentShape(Rectangle())
    }

    private func toggle(_ symbol: String, _ label: String, _ value: Binding<Bool>) -> some View {
        Button { withAnimation(.spring(response: 0.25, dampingFraction: 0.7)) { value.wrappedValue.toggle() } } label: {
            Image(systemName: symbol).font(.system(size: 13, weight: .semibold))
                .frame(width: 34, height: 34)
                .foregroundStyle(value.wrappedValue ? honey : .white.opacity(0.45))
                .background(value.wrappedValue ? honey.opacity(0.14) : .white.opacity(0.05), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
        .accessibilityValue(value.wrappedValue ? "On" : "Off")
    }

    private var backgroundMenu: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(options.backdrop == .none ? "Backdrop" : "Backdrop · \(options.backdrop.label)")
                .font(BrainzFont.font(11, .medium)).foregroundStyle(.white.opacity(0.8)).lineLimit(1)
            swatches
        }
        .fixedSize()
    }

    private var swatches: some View {
        HStack(spacing: 4) {
            ForEach(VideoBackdrop.allCases.filter { $0 != .custom }) { backdrop in
                Button { options.backdrop = backdrop } label: { BackdropSwatch(backdrop: backdrop, selected: options.backdrop == backdrop) }
                    .buttonStyle(.plain)
                    .help("Backdrop · \(backdrop.label)")
                    .accessibilityLabel(backdrop.label)
            }
            ColorPicker("", selection: Binding(get: { options.custom }, set: { options.custom = $0; options.backdrop = .custom }),
                        supportsOpacity: false)
                .labelsHidden()
                .frame(width: 48)
                .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(options.backdrop == .custom ? honey : .clear, lineWidth: 2).allowsHitTesting(false))
                .help("Choose a custom backdrop color")
                .accessibilityLabel("Custom background color")
        }
    }
}

struct BackdropSwatch: View {
    let backdrop: VideoBackdrop
    let selected: Bool

    var body: some View {
        ZStack {
            if let colors = backdrop.colors {
                Circle().fill(LinearGradient(colors: colors.map(Color.init), startPoint: .topLeading, endPoint: .bottomTrailing))
            } else {
                Circle().strokeBorder(.white.opacity(0.35), style: StrokeStyle(lineWidth: 1.2, dash: [2, 2]))
                Image(systemName: "nosign").font(.system(size: 9)).foregroundStyle(.white.opacity(0.5))
            }
        }
        .frame(width: 18, height: 18)
        .padding(2)
        .overlay(Circle().strokeBorder(selected ? honey : .clear, lineWidth: 2))
        .scaleEffect(selected ? 1.08 : 1)
        .animation(.spring(response: 0.25, dampingFraction: 0.7), value: selected)
    }
}

/// Five bars that light up with the voice.
struct LevelMeter: View {
    let level: Float

    var body: some View {
        // Speech peaks sit low on a linear scale; a square root reads naturally.
        let loudness = Double(min(1, sqrt(max(0, level)) * 1.25))
        HStack(alignment: .bottom, spacing: 1.5) {
            ForEach(0..<5) { index in
                let lit = loudness > Double(index) / 5
                RoundedRectangle(cornerRadius: 1)
                    .fill(lit ? honey : .white.opacity(0.22))
                    .frame(width: 2, height: 4 + CGFloat(index) * 2.5)
            }
        }
        .animation(.easeOut(duration: 0.08), value: loudness)
        .accessibilityHidden(true)
    }
}

// MARK: - While recording

/// Click ripples and the drag path, drawn on a click-through panel that IS
/// the recorded area, so they land in the video and never outside it.
@MainActor
final class PointerEffects {
    private(set) var panel: NSPanel?
    private let model = PointerModel()
    private var monitors: [Any] = []
    private var timer: Timer?
    private var area = CGRect.zero

    func show(_ area: CGRect) {
        self.area = area
        let panel = NSPanel(contentRect: area, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        panel.contentView = NSHostingView(rootView: PointerView(model: model))
        model.origin = area.origin
        model.height = area.height
        panel.setFrame(area, display: true)
        panel.orderFrontRegardless()
        self.panel = panel
        let handler: (NSEvent) -> Void = { [weak self] event in
            let location = NSEvent.mouseLocation
            let type = event.type
            Task { @MainActor in self?.model.handle(type, at: location) }
        }
        let kinds: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .leftMouseUp, .leftMouseDragged]
        if let global = NSEvent.addGlobalMonitorForEvents(matching: kinds, handler: handler) { monitors.append(global) }
        if let local = NSEvent.addLocalMonitorForEvents(matching: kinds, handler: { handler($0); return $0 }) { monitors.append(local) }
        let timer = Timer(timeInterval: 1 / 60, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.model.tick() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    func move(to area: CGRect) {
        self.area = area
        model.origin = area.origin
        model.height = area.height
        panel?.setFrame(area, display: true)
    }

    func hide() {
        timer?.invalidate()
        timer = nil
        for monitor in monitors { NSEvent.removeMonitor(monitor) }
        monitors = []
        panel?.orderOut(nil)
        panel = nil
    }
}

@MainActor
final class PointerModel: ObservableObject {
    struct Mark: Identifiable { let id = UUID(); let point: CGPoint; let time: Date }
    @Published var ripples: [Mark] = []
    @Published var drag: [Mark] = []
    @Published var fading: [[Mark]] = []
    var origin = CGPoint.zero
    var height: CGFloat = 0
    private var dragging = false
    static let rippleLife = 0.55
    static let dragLife = 0.7

    func handle(_ type: NSEvent.EventType, at point: CGPoint) {
        switch type {
        case .leftMouseDown, .rightMouseDown:
            ripples.append(Mark(point: point, time: Date()))
            if type == .leftMouseDown { dragging = true; drag = [Mark(point: point, time: Date())] }
        case .leftMouseDragged:
            if dragging { drag.append(Mark(point: point, time: Date())) }
        case .leftMouseUp:
            dragging = false
            if drag.count > 2 { fading.append(drag.map { Mark(point: $0.point, time: Date()) }) }
            drag = []
        default: break
        }
    }

    func tick() {
        let now = Date()
        ripples.removeAll { now.timeIntervalSince($0.time) > Self.rippleLife }
        fading.removeAll { ($0.first.map { now.timeIntervalSince($0.time) } ?? 1) > Self.dragLife }
    }

}

private struct PointerView: View {
    @ObservedObject var model: PointerModel

    var body: some View {
        let origin = model.origin, height = model.height
        let drag = model.drag, fading = model.fading, ripples = model.ripples
        return TimelineView(.animation) { context in
            Canvas { canvas, _ in
                let now = context.date
                func local(_ point: CGPoint) -> CGPoint { CGPoint(x: point.x - origin.x, y: origin.y + height - point.y) }
                func path(_ marks: [PointerModel.Mark]) -> Path {
                    var path = Path()
                    for (index, mark) in marks.enumerated() {
                        let point = local(mark.point)
                        if index == 0 { path.move(to: point) } else { path.addLine(to: point) }
                    }
                    return path
                }
                let stroke = StrokeStyle(lineWidth: 5, lineCap: .round, lineJoin: .round)
                if drag.count > 1 {
                    canvas.stroke(path(drag), with: .color(honey.opacity(0.75)), style: stroke)
                }
                for marks in fading {
                    let age = marks.first.map { now.timeIntervalSince($0.time) } ?? 1
                    canvas.stroke(path(marks), with: .color(honey.opacity(0.75 * max(0, 1 - age / PointerModel.dragLife))), style: stroke)
                }
                for ripple in ripples {
                    let progress = min(1, max(0, now.timeIntervalSince(ripple.time) / PointerModel.rippleLife))
                    let radius = 8 + 30 * progress
                    let center = local(ripple.point)
                    let ring = Path(ellipseIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2))
                    canvas.fill(ring, with: .color(honey.opacity(0.22 * (1 - progress))))
                    canvas.stroke(ring, with: .color(honey.opacity(0.9 * (1 - progress))), lineWidth: 3 * (1 - progress) + 0.6)
                }
            }
        }
        .allowsHitTesting(false)
        .ignoresSafeArea()
    }
}

@MainActor
final class RecordingBar: ObservableObject {
    @Published var started: Date?
    @Published var pausedAt: Date?
    @Published var pausedFor: TimeInterval = 0
    @Published var camera = false
    @Published var microphone = false
    var onStop: () -> Void = {}
    var onDiscard: () -> Void = {}
    var onRestart: () -> Void = {}
    var onPause: () -> Void = {}
    var onCamera: () -> Void = {}
    var onMicrophone: () -> Void = {}
    let live: VideoLive
    private(set) var panel: NSPanel?
    private var border: NSPanel?
    /// Room for the pill with its hover controls; it grows leftward.
    static let size = NSSize(width: 340, height: 44)

    init(live: VideoLive) {
        self.live = live
    }

    /// The pill starts where the countdown was and is drawn up into the
    /// top-right corner, out of the way.
    func show(on screen: NSScreen, area: CGRect) {
        let size = Self.size
        let panel = NSPanel(contentRect: NSRect(origin: .zero, size: size),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = chromeLevel
        panel.hidesOnDeactivate = false
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.contentView = NSHostingView(rootView: RecordingBarView(bar: self, live: live))
        let visible = screen.visibleFrame
        let corner = NSRect(x: visible.maxX - size.width - 12, y: visible.maxY - size.height - 10, width: size.width, height: size.height)
        panel.setFrame(NSRect(x: area.midX - size.width / 2, y: area.midY - size.height / 2, width: size.width, height: size.height),
                       display: false)
        panel.alphaValue = 0
        panel.orderFrontRegardless()
        NSAnimationContext.runAnimationGroup { context in
            context.duration = 0.5
            context.timingFunction = CAMediaTimingFunction(controlPoints: 0.6, 0, 0.2, 1)
            panel.animator().setFrame(corner, display: true)
            panel.animator().alphaValue = 1
        }
        self.panel = panel
        if area != screen.frame { showBorder(around: area) }
    }

    func showBorder(around area: CGRect) {
        let frame = area.insetBy(dx: -4, dy: -4)
        if let border {
            border.setFrame(frame, display: true)
            return
        }
        let border = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        border.level = .statusBar
        border.hidesOnDeactivate = false
        border.isOpaque = false
        border.backgroundColor = .clear
        border.hasShadow = false
        border.ignoresMouseEvents = true
        border.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        border.contentView = AreaBorder(frame: NSRect(origin: .zero, size: frame.size))
        border.contentView?.autoresizingMask = [.width, .height]
        border.setFrame(frame, display: true)
        border.orderFrontRegardless()
        self.border = border
    }

    /// Windows that must never appear in the video.
    var privateWindows: [NSWindow] { [panel, border].compactMap { $0 } }

    var paused: Bool { pausedAt != nil }

    func elapsed(_ now: Date) -> TimeInterval {
        guard let started else { return 0 }
        return max(0, (pausedAt ?? now).timeIntervalSince(started) - pausedFor)
    }

    func close() {
        panel?.orderOut(nil)
        border?.orderOut(nil)
        panel = nil
        border = nil
    }
}

/// Drawn just outside the recorded area, so it never enters the video.
private final class AreaBorder: NSView {
    override func draw(_ dirtyRect: NSRect) {
        let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 1.5, dy: 1.5), xRadius: 5, yRadius: 5)
        path.lineWidth = 2
        path.setLineDash([6, 4], count: 2, phase: 0)
        honeyColor.withAlphaComponent(0.9).setStroke()
        path.stroke()
    }
}

private struct RecordingBarView: View {
    @ObservedObject var bar: RecordingBar
    @ObservedObject var live: VideoLive

    var body: some View {
        HStack(spacing: 4) {
            icon(bar.microphone ? "mic.fill" : "mic.slash.fill", bar.microphone ? "Mute microphone" : "Unmute microphone",
                 tint: bar.microphone ? honey : .white.opacity(0.6), action: bar.onMicrophone)
            if live.cameraState == .blocked || live.cameraState == .unavailable {
                icon("exclamationmark.triangle.fill", live.cameraState == .blocked
                     ? "Allow camera access in System Settings → Privacy & Security → Camera, then retry" : "Camera unavailable · Retry",
                     tint: honey, action: bar.onCamera)
            } else {
                icon(bar.camera ? "video.fill" : "video.slash.fill", bar.camera ? "Hide camera" : "Show camera",
                     tint: bar.camera ? honey : .white.opacity(0.6), action: bar.onCamera)
                    .disabled(live.cameraState == .starting)
            }
            Rectangle().fill(.white.opacity(0.14)).frame(width: 1, height: 18).padding(.horizontal, 2)
            status
            icon(bar.paused ? "play.fill" : "pause.fill", bar.paused ? "Resume" : "Pause", action: bar.onPause)
            icon("arrow.counterclockwise", "Restart", action: bar.onRestart)
            Button(action: bar.onStop) {
                RoundedRectangle(cornerRadius: 2.5).fill(Color.black).frame(width: 10, height: 10)
                    .frame(width: 28, height: 28)
                    .background(honey, in: Circle())
            }
            .buttonStyle(.plain)
            .help("Stop and save")
            .accessibilityLabel("Stop and save")
            icon("xmark", "Discard recording", action: bar.onDiscard)
        }
        .padding(.horizontal, 6)
        .frame(height: 38)
        .background(.ultraThinMaterial, in: Capsule())
        .background(Color.black.opacity(0.62), in: Capsule())
        .overlay(Capsule().strokeBorder(.white.opacity(0.12)))
        .shadow(color: .black.opacity(0.3), radius: 10, y: 4)
        .frame(width: RecordingBar.size.width, height: RecordingBar.size.height, alignment: .trailing)
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
    }

    private var status: some View {
        HStack(spacing: 6) {
            if bar.paused {
                Image(systemName: "pause.circle.fill").font(.system(size: 12)).foregroundStyle(honey)
            } else {
                PulsingDot()
            }
            TimelineView(.periodic(from: .now, by: 0.5)) { context in
                let seconds = Int(bar.elapsed(context.date))
                Text(String(format: "%d:%02d", seconds / 60, seconds % 60))
                    .font(BrainzFont.font(12, .semibold)).monospacedDigit()
                    .foregroundStyle(bar.paused ? .white.opacity(0.55) : .white)
            }
            .frame(minWidth: 34, alignment: .leading)
        }
        .padding(.leading, 6).padding(.trailing, 2)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(bar.paused ? "Paused" : "Recording")
    }

    private func icon(_ name: String, _ label: String, tint: Color = .white.opacity(0.85), action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: name).font(.system(size: 11, weight: .semibold)).frame(width: 28, height: 28)
                .foregroundStyle(tint)
                .background(.white.opacity(0.07), in: Circle())
        }
        .buttonStyle(.plain)
        .help(label)
        .accessibilityLabel(label)
    }
}

private struct PulsingDot: View {
    @CaptureState private var glow = false

    var body: some View {
        Circle().fill(Color.red).frame(width: 9, height: 9)
            .shadow(color: .red.opacity(glow ? 0.8 : 0.2), radius: glow ? 5 : 1)
            .onAppear { withAnimation(.easeInOut(duration: 0.9).repeatForever()) { glow = true } }
    }
}

/// 3, 2, 1 in the middle of the chosen area. Esc cancels.
@MainActor
func countdown(in area: CGRect) async -> Bool {
    // Room for the ring's pulse and the shake.
    let size = NSSize(width: 220, height: 220)
    let panel = NSPanel(contentRect: NSRect(origin: .zero, size: size),
                        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    panel.level = chromeLevel
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
    let model = CountdownModel()
    panel.contentView = NSHostingView(rootView: CountdownView(model: model))
    panel.setFrameOrigin(NSPoint(x: area.midX - size.width / 2, y: area.midY - size.height / 2))
    panel.orderFrontRegardless()
    defer { panel.orderOut(nil) }
    var cancelled = false
    let monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
        if event.keyCode == 53 { cancelled = true; return nil }
        return event
    }
    let global = NSEvent.addGlobalMonitorForEvents(matching: .keyDown) { event in
        if event.keyCode == 53 { cancelled = true }
    }
    defer {
        if let monitor { NSEvent.removeMonitor(monitor) }
        if let global { NSEvent.removeMonitor(global) }
    }
    let tick = NSSound(named: "Tink")
    for next in [3, 2, 1] {
        withAnimation(.spring(response: 0.3, dampingFraction: 0.6)) { model.count = next }
        model.beat += 1
        tick?.stop()
        tick?.volume = 0.6
        tick?.play()
        for _ in 0..<9 {
            try? await Task.sleep(for: .milliseconds(100))
            if cancelled { return false }
        }
    }
    if cancelled { return false }
    // Played before capture starts, so it never lands in the recording.
    let go = NSSound(named: "Pop")
    go?.volume = 0.7
    go?.play()
    model.beat += 1
    try? await Task.sleep(for: .milliseconds(180))
    return !cancelled
}

@MainActor
private final class CountdownModel: ObservableObject {
    @Published var count = 3
    /// Bumped on every tick to replay the shake and pulse.
    @Published var beat = 0
}

@MainActor
private struct CountdownView: View {
    @ObservedObject var model: CountdownModel

    private struct Kick {
        var scale = 1.0
        var angle = 0.0
        var offset = 0.0
    }

    var body: some View {
        ZStack {
            // A ring that bursts outward on each tick.
            Circle().strokeBorder(honey, lineWidth: 3)
                .frame(width: 132, height: 132)
                .keyframeAnimator(initialValue: Kick(), trigger: model.beat) { ring, kick in
                    ring.scaleEffect(kick.scale).opacity(max(0, 1.6 - kick.scale))
                } keyframes: { _ in
                    KeyframeTrack(\.scale) {
                        LinearKeyframe(1, duration: 0.01)
                        CubicKeyframe(1.55, duration: 0.55)
                    }
                }
            Text("\(model.count)")
                .font(BrainzFont.font(60, .bold))
                .contentTransition(.numericText(countsDown: true))
                .foregroundStyle(.white)
                .frame(width: 132, height: 132)
                .background(.ultraThinMaterial, in: Circle())
                .background(Circle().fill(Color.black.opacity(0.55)))
                .overlay(Circle().strokeBorder(honey.opacity(0.85), lineWidth: 3))
                .keyframeAnimator(initialValue: Kick(), trigger: model.beat) { badge, kick in
                    badge.scaleEffect(kick.scale).rotationEffect(.degrees(kick.angle)).offset(x: kick.offset)
                } keyframes: { _ in
                    KeyframeTrack(\.scale) {
                        SpringKeyframe(1.14, duration: 0.09, spring: .snappy)
                        SpringKeyframe(1, duration: 0.45, spring: .bouncy)
                    }
                    KeyframeTrack(\.angle) {
                        LinearKeyframe(-7, duration: 0.05)
                        LinearKeyframe(6, duration: 0.07)
                        LinearKeyframe(-4, duration: 0.07)
                        LinearKeyframe(2, duration: 0.06)
                        SpringKeyframe(0, duration: 0.2)
                    }
                    KeyframeTrack(\.offset) {
                        LinearKeyframe(-6, duration: 0.05)
                        LinearKeyframe(5, duration: 0.07)
                        LinearKeyframe(-3, duration: 0.07)
                        SpringKeyframe(0, duration: 0.2)
                    }
                }
        }
        .frame(width: 220, height: 220)
        .environment(\.colorScheme, .dark)
    }
}

// MARK: - Recording

enum TakeEnd { case saved, discarded, restart }

@available(macOS 15.0, *)
extension Recorder {
    @MainActor func recordVideo(_ entry: Entry, root: URL, managed: Bool, workspace: URL?) async throws -> Bool {
        let options = VideoOptions()
        let live = VideoLive()
        let camera = CameraBubble()
        let narration = Narration(url: folder.appendingPathComponent("Microphone.caf"))
        defer {
            camera.hide()
            narration.stop()
        }
        let setup = VideoSetup(options: options, live: live, camera: camera, narration: narration)
        guard let target = await setup.pick() else { return false }
        camera.place(in: target.frame)

        while true {
            guard await countdown(in: target.frame) else { return false }
            let (end, take) = try await recordTake(target, entry: entry, root: root, options: options, live: live, camera: camera,
                                                   narration: narration, managed: managed)
            switch end {
            case .discarded:
                return false
            case .restart:
                for leftover in ["Capture.mov", "Microphone.caf"] { try? files.removeItem(at: folder.appendingPathComponent(leftover)) }
                narration.reset()
                queue.sync {
                    videoDone = false
                    videoStarted = nil
                    failure = nil
                }
                stop = false
                continue
            case .saved:
                let output = folder.appendingPathComponent(entry.kind.file)
                let capture = folder.appendingPathComponent("Capture.mov")
                try await VideoFinish.finish(capture: capture, narration: take.narration, pauses: take.pauses, style: options.style(pointer: take.pointer),
                                             clicks: take.clicks, to: output)
                for leftover in [capture, narration.url] { try? files.removeItem(at: leftover) }
                let edit = VideoEdit(backdrop: options.backdrop.rawValue, custom: options.customComponents, zoom: options.zoom,
                                     trim: nil, clicks: take.clicks, pointer: take.pointer)
                try? edit.save(beside: output)
                VideoFinish.poster(for: output, to: folder.appendingPathComponent("Poster.png"))
                let item = NSPasteboardItem()
                item.setString(output.absoluteString, forType: .fileURL)
                item.setString(output.path, forType: .string)
                NSPasteboard.general.clearContents()
                NSPasteboard.general.writeObjects([item])
                TranscriptJob.spawn((workspace.map { ["--workspace", $0.path] } ?? []) + ["transcribe-video", entry.id.uuidString])
                return true
            }
        }
    }

    struct Take {
        var narration: VideoNarration?
        var pauses: [VideoSpan] = []
        var clicks: [VideoClick] = []
        var pointer: VideoPointer?
    }

    @MainActor func recordTake(_ target: VideoTarget, entry: Entry, root: URL, options: VideoOptions, live: VideoLive,
                                       camera: CameraBubble, narration: Narration, managed: Bool) async throws -> (TakeEnd, Take) {
        let screen = target.screen
        var area = target.frame
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let screenID = (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value
        guard let display = content.displays.first(where: { $0.displayID == screenID }) else { throw CaptureError.noDisplay }

        let bar = RecordingBar(live: live)
        let pointer = PointerEffects()
        var end = TakeEnd.saved
        var videoStart: Double?
        var pausedSince: Double?
        var mutedSince: Double?
        var mutes = [VideoSpan]()
        var take = Take()
        func videoTime() -> Double { videoStart.map { hostSeconds() - $0 } ?? 0 }

        bar.camera = camera.isOn
        bar.microphone = options.microphone
        bar.show(on: screen, area: area)
        if options.clicks { pointer.show(area) }
        defer {
            pointer.hide()
            bar.close()
        }

        // The controls stay out of the video; the camera and pointer stay in.
        // A window recording films only that window, the camera and the pointer.
        func filter() async throws -> SCContentFilter {
            let windows = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true).windows
            if case .window(_, _, let chosen) = target {
                let ours = Set([camera.panel, pointer.panel].compactMap { $0 }.map { CGWindowID($0.windowNumber) })
                return SCContentFilter(display: display, including: [chosen] + windows.filter { ours.contains($0.windowID) })
            }
            let hidden = Set(bar.privateWindows.map { CGWindowID($0.windowNumber) })
            return SCContentFilter(display: display, excludingWindows: windows.filter { hidden.contains($0.windowID) })
        }
        let config = SCStreamConfiguration()
        func frame(for area: CGRect) {
            config.sourceRect = area == screen.frame ? .zero
                : CGRect(x: area.minX - screen.frame.minX, y: screen.frame.maxY - area.maxY, width: area.width, height: area.height)
        }
        frame(for: area)
        let pixels = Self.pixelSize(points: area.size, scale: screen.backingScaleFactor)
        config.width = Int(pixels.width)
        config.height = Int(pixels.height)
        config.captureResolution = .best
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.queueDepth = 8
        // A smooth cursor is drawn afterwards from the recorded moves.
        config.showsCursor = !options.smoothCursor
        config.preservesAspectRatio = true
        config.capturesAudio = options.systemAudio
        // The microphone is ours (see Narration): SCK echo-cancels it.
        config.captureMicrophone = false
        config.excludesCurrentProcessAudio = true
        let stream = SCStream(filter: try await filter(), configuration: config, delegate: self)
        let capture = folder.appendingPathComponent("Capture.mov")
        let settings = SCRecordingOutputConfiguration()
        settings.outputURL = capture
        settings.outputFileType = .mov
        settings.videoCodecType = .h264
        let recording = SCRecordingOutput(configuration: settings, delegate: self)
        video = recording
        try stream.addRecordingOutput(recording)

        bar.onStop = { [weak self] in end = .saved; self?.stopRecording() }
        bar.onDiscard = { [weak self] in end = .discarded; self?.stopRecording() }
        bar.onRestart = { [weak self] in end = .restart; self?.stopRecording() }
        bar.onPause = {
            if let since = pausedSince {
                take.pauses.append(VideoSpan(start: since, end: videoTime()))
                pausedSince = nil
                if let pausedAt = bar.pausedAt { bar.pausedFor += Date().timeIntervalSince(pausedAt) }
                bar.pausedAt = nil
            } else {
                pausedSince = videoTime()
                bar.pausedAt = Date()
            }
        }
        bar.onMicrophone = {
            if bar.microphone {
                mutedSince = videoTime()
                bar.microphone = false
            } else if let since = mutedSince {
                mutes.append(VideoSpan(start: since, end: videoTime()))
                mutedSince = nil
                bar.microphone = true
            } else {
                // Off from the start: begin narrating now.
                Task { @MainActor in
                    guard await VideoDevices.allowed(.audio), bar.panel != nil,
                          let device = VideoDevices.microphone(options.microphoneID), narration.listen(to: device) else { return }
                    narration.onLevel = { [weak live] level in live?.level = level }
                    narration.beginWriting()
                    // A restart keeps narrating.
                    options.microphone = true
                    bar.microphone = true
                }
            }
        }
        bar.onCamera = {
            Task { @MainActor in
                if camera.isOn {
                    camera.hide()
                    options.camera = false
                } else {
                    live.cameraState = .starting
                    await camera.show(options, near: area)
                    live.cameraStarted(camera.isOn)
                    camera.place(in: area)
                    if camera.isOn { options.camera = true }
                }
                bar.camera = camera.isOn
                if case .window = target { try? await stream.updateContentFilter(try await filter()) }
            }
        }

        let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        status.button?.title = "● Brainz · Stop"
        status.button?.target = self
        status.button?.action = #selector(stopRecording)
        defer { NSStatusBar.system.removeStatusItem(status) }

        let began = Date()
        let watcher = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown]) { _ in
            let point = NSEvent.mouseLocation
            guard pausedSince == nil, area.contains(point) else { return }
            take.clicks.append(VideoClick(time: videoStart.map { hostSeconds() - $0 } ?? Date().timeIntervalSince(began),
                                          x: (point.x - area.minX) / area.width, y: 1 - (point.y - area.minY) / area.height))
        }
        defer { if let watcher { NSEvent.removeMonitor(watcher) } }
        var moves: [VideoClick] = []
        func move() {
            guard options.smoothCursor, pausedSince == nil else { return }
            let point = NSEvent.mouseLocation
            let time = videoStart.map { hostSeconds() - $0 } ?? Date().timeIntervalSince(began)
            if let last = moves.last, time - last.time < 1.0 / 120 { return }
            moves.append(VideoClick(time: max(0, time), x: (point.x - area.minX) / area.width,
                                    y: 1 - (point.y - area.minY) / area.height))
        }
        let mover = options.smoothCursor
            ? NSEvent.addGlobalMonitorForEvents(matching: [.mouseMoved, .leftMouseDragged, .rightMouseDragged, .leftMouseDown]) { _ in
                MainActor.assumeIsolated { move() }
            }
            : nil
        defer { if let mover { NSEvent.removeMonitor(mover) } }
        move()

        let active = root.appendingPathComponent("active.json")
        let signal = folder.appendingPathComponent("stop")
        if options.microphone { narration.beginWriting() }
        try await stream.startCapture()
        videoStart = queue.sync(execute: { videoStarted }) ?? hostSeconds()
        bar.started = Date()
        defer { try? files.removeItem(at: active) }
        var followed = Date()
        do {
            try JSONEncoder().encode(entry).write(to: active, options: .atomic)
            while !stop && !files.fileExists(atPath: signal.path) && !(managed && getppid() == 1) {
                if queue.sync(execute: { failure != nil || videoDone }) { break }
                // The first frame's own time, once the encoder reports it.
                if let started = queue.sync(execute: { videoStarted }) { videoStart = started }
                // A recorded window can move; the recording follows it.
                if case .window(_, _, let chosen) = target, Date().timeIntervalSince(followed) > 0.25 {
                    followed = Date()
                    if let moved = Self.windowFrame(chosen.windowID)?.intersection(screen.frame), !moved.isEmpty,
                       moved.integral != area.integral {
                        let delta = CGPoint(x: moved.minX - area.minX, y: moved.minY - area.minY)
                        area = moved.integral
                        frame(for: area)
                        try? await stream.updateConfiguration(config)
                        bar.showBorder(around: area)
                        pointer.move(to: area)
                        camera.bounds = area
                        if let panel = camera.panel { panel.setFrameOrigin(NSPoint(x: panel.frame.minX + delta.x, y: panel.frame.minY + delta.y)) }
                    }
                }
                try await Task.sleep(for: .milliseconds(100))
            }
        } catch {
            try? await stream.stopCapture()
            throw error
        }
        // Stop showing live controls and release inputs before waiting for
        // ScreenCaptureKit to flush the movie or the editor to export it.
        let stoppedAt = videoTime()
        bar.close()
        status.isVisible = false
        pointer.hide()
        let voice = narration.finish()
        if end != .restart {
            camera.hide()
            narration.stop()
        }
        if end == .saved && managed && ProcessInfo.processInfo.environment["BRAINZ_VIDEO_PROGRESS"] == "1" {
            try? emit(["status": "saving"])
        }
        try await stream.stopCapture()
        for _ in 0..<150 {
            if queue.sync(execute: { videoDone || failure != nil }) { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        if let since = pausedSince { take.pauses.append(VideoSpan(start: since, end: stoppedAt)) }
        if let since = mutedSince { mutes.append(VideoSpan(start: since, end: stoppedAt)) }
        if let error = queue.sync(execute: { failure }), end == .saved { throw error }
        guard end == .saved else { return (end, take) }
        guard queue.sync(execute: { videoDone }) else { throw CaptureError.recordingFailed }
        if let voice, let start = videoStart {
            take.narration = VideoNarration(url: voice.url, offset: voice.start - start, gain: voice.gain, mutes: mutes)
        }
        let cuts = take.pauses
        take.clicks = take.clicks.compactMap { click in
            VideoSpan.shifted(click.time, removing: cuts).map { VideoClick(time: $0, x: click.x, y: click.y) }
        }
        if options.smoothCursor {
            let shifted = moves.compactMap { move in
                VideoSpan.shifted(move.time, removing: cuts).map { VideoClick(time: $0, x: move.x, y: move.y) }
            }
            // The arrow at about 1.6× its usual size, so it reads in a video.
            let points = NSCursor.arrow.image.size.height * 1.6
            take.pointer = VideoPointer(moves: shifted.isEmpty ? [VideoClick(time: 0, x: -1, y: -1)] : shifted,
                                        height: Double(points / max(1, area.height)))
        }
        return (end, take)
    }

    /// A window's current frame in AppKit global points.
    static func windowFrame(_ id: CGWindowID) -> CGRect? {
        guard let info = (CGWindowListCopyWindowInfo([.optionIncludingWindow], id) as? [[String: Any]])?.first,
              let bounds = info[kCGWindowBounds as String] as? NSDictionary,
              let rect = CGRect(dictionaryRepresentation: bounds) else { return nil }
        return flipped(rect)
    }

    /// Native pixels, kept within what the H.264 hardware encoder accepts.
    nonisolated static func pixelSize(points: CGSize, scale: CGFloat) -> CGSize {
        let width = points.width * scale, height = points.height * scale
        let (long, short) = width >= height ? (3840.0, 2160.0) : (2160.0, 3840.0)
        let fit = min(1, long / width, short / height)
        return CGSize(width: max(2, (width * fit / 2).rounded(.down) * 2), height: max(2, (height * fit / 2).rounded(.down) * 2))
    }
}

#if CAPTURE_TEST
/// Off-screen renders of the recording chrome, for checking the design.
@MainActor
enum VideoChromeImages {
    static func write(to folder: URL) {
        let suite = "BrainzChrome-\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suite) else { return }
        defer { defaults.removePersistentDomain(forName: suite) }
        let options = VideoOptions(defaults: defaults)
        options.microphone = true
        let live = VideoLive()
        live.level = 0.3
        let setup = VideoSetup(options: options, live: live, camera: CameraBubble(), narration: Narration(url: folder.appendingPathComponent("n.caf")))
        let bar = RecordingBar(live: live)
        bar.started = Date().addingTimeInterval(-83)
        bar.camera = true
        bar.microphone = true
        let paused = RecordingBar(live: live)
        paused.started = Date().addingTimeInterval(-200)
        paused.pausedAt = Date().addingTimeInterval(-20)
        let views: [(String, AnyView)] = [
            ("toolbar-first", AnyView(SetupToolbar(options: options, live: live, setup: setup))),
            ("toolbar", AnyView(SetupToolbar(options: options, live: live, setup: setup))),
            ("bar", AnyView(RecordingBarView(bar: bar, live: live))),
            ("bar-paused", AnyView(RecordingBarView(bar: paused, live: live))),
            ("countdown", AnyView(CountdownView(model: CountdownModel()))),
        ]
        for (name, view) in views {
            if name == "toolbar" {
                options.camera = true
                options.backdrop = .ocean
            }
            // ImageRenderer draws placeholders for native menus and color wells.
            let host = NSHostingView(rootView: view.padding(20).background(LinearGradient(colors: [.blue, .purple], startPoint: .top, endPoint: .bottom)))
            host.setFrameSize(host.fittingSize)
            host.layoutSubtreeIfNeeded()
            guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { continue }
            host.cacheDisplay(in: host.bounds, to: bitmap)
            if let data = bitmap.representation(using: .png, properties: [:]) {
                try? data.write(to: folder.appendingPathComponent("\(name).png"))
            }
        }
    }
}
#endif

#if CAPTURE_TEST
/// A real two-second capture of the main screen (or the frontmost window),
/// stopped by the same signal file the app uses. Checks only the file's
/// shape; the frames are never looked at, and the folder is deleted.
@available(macOS 15.0, *)
@MainActor
enum VideoLiveCheck {
    static func run(_ mode: String, in root: URL) async throws {
        let folder = root.appendingPathComponent(UUID().uuidString)
        try privateFolder(folder)
        defer { try? files.removeItem(at: folder) }
        let recorder = Recorder(folder: folder)
        let options = VideoOptions()
        options.microphone = false
        options.camera = false
        options.clicks = true
        guard let screen = NSScreen.main else { throw CaptureError.noDisplay }
        var target = VideoTarget.screen(screen)
        if mode == "window" {
            guard let choice = await VideoSetup.windowChoices().first(where: { screen.frame.intersects($0.frame) }) else {
                throw CaptureError.noDisplay
            }
            target = .window(screen, choice.frame.intersection(screen.frame).integral, choice.window)
        }
        let entry = Entry(id: UUID(), kind: .video, captured: formatter.string(from: Date()))
        Task {
            do {
                try await Task.sleep(for: .seconds(2.5))
                try Data().write(to: folder.appendingPathComponent("stop"))
            } catch {
                FileHandle.standardError.write(Data("Couldn't stop the live check: \(error)\n".utf8))
            }
        }
        let (end, take) = try await recorder.recordTake(target, entry: entry, root: root, options: options, live: VideoLive(),
                                                        camera: CameraBubble(), narration: Narration(url: folder.appendingPathComponent("Microphone.caf")),
                                                        managed: false)
        precondition(end == .saved)
        let output = folder.appendingPathComponent("Screen.mp4")
        try await VideoFinish.finish(capture: folder.appendingPathComponent("Capture.mov"), narration: take.narration,
                                     pauses: take.pauses, style: options.style(pointer: take.pointer), clicks: take.clicks, to: output)
        let asset = AVURLAsset(url: output)
        let tracks = try await asset.loadTracks(withMediaType: .video)
        let length = try await asset.load(.duration).seconds
        guard let track = tracks.first else { throw CaptureError.recordingFailed }
        let size = try await track.load(.naturalSize)
        let rate = try await track.load(.nominalFrameRate)
        let expected = Recorder.pixelSize(points: target.frame.size, scale: screen.backingScaleFactor)
        print("live \(mode): \(Int(size.width))×\(Int(size.height)) (expected \(Int(expected.width))×\(Int(expected.height))), \(String(format: "%.2f", length)) s, \(rate) fps")
        precondition(tracks.count == 1 && length > 1.5 && length < 4 && size == expected, "live \(mode)")
    }
}
#endif
