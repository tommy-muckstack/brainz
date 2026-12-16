import AppKit
import AVFoundation
import CoreImage
import CoreImage.CIFilterBuiltins
import ScreenCaptureKit
import SwiftUI

// Screen recording: pick an area (or click for the whole screen), a short
// countdown, then native-resolution 60 fps capture with the camera, the
// microphone, click ripples and drag trails drawn into the video. The saved
// file is one H.264 track and one AAC track, which plays everywhere it is
// pasted, optionally framed on a background color.

private let honey = Color(red: 0.99, green: 0.84, blue: 0.46)

enum VideoBackdrop: String, CaseIterable, Identifiable {
    case none, honey, ocean, sunset, mint, graphite, custom
    var id: String { rawValue }

    /// Gradient stops, top-left to bottom-right. Custom uses the chosen color.
    var colors: [NSColor]? {
        switch self {
        case .none, .custom: return nil
        case .honey: return [NSColor(red: 1.0, green: 0.88, blue: 0.55, alpha: 1), NSColor(red: 0.96, green: 0.62, blue: 0.30, alpha: 1)]
        case .ocean: return [NSColor(red: 0.36, green: 0.62, blue: 0.98, alpha: 1), NSColor(red: 0.29, green: 0.25, blue: 0.80, alpha: 1)]
        case .sunset: return [NSColor(red: 1.0, green: 0.55, blue: 0.53, alpha: 1), NSColor(red: 0.69, green: 0.36, blue: 0.88, alpha: 1)]
        case .mint: return [NSColor(red: 0.62, green: 0.93, blue: 0.78, alpha: 1), NSColor(red: 0.20, green: 0.66, blue: 0.62, alpha: 1)]
        case .graphite: return [NSColor(white: 0.24, alpha: 1), NSColor(white: 0.09, alpha: 1)]
        }
    }
}

/// Choices carry over between recordings.
@MainActor
final class VideoOptions: ObservableObject {
    private let defaults = UserDefaults.standard
    @Published var camera: Bool { didSet { defaults.set(camera, forKey: "BrainzVideo.camera") } }
    @Published var microphone: Bool { didSet { defaults.set(microphone, forKey: "BrainzVideo.microphone") } }
    @Published var clicks: Bool { didSet { defaults.set(clicks, forKey: "BrainzVideo.clicks") } }
    @Published var zoom: Bool { didSet { defaults.set(zoom, forKey: "BrainzVideo.zoom") } }
    @Published var backdrop: VideoBackdrop { didSet { defaults.set(backdrop.rawValue, forKey: "BrainzVideo.backdrop") } }
    @Published var custom: Color {
        didSet {
            if let color = NSColor(custom).usingColorSpace(.sRGB) {
                defaults.set([color.redComponent, color.greenComponent, color.blueComponent], forKey: "BrainzVideo.customColor")
            }
        }
    }

    init() {
        camera = defaults.object(forKey: "BrainzVideo.camera") as? Bool ?? true
        microphone = defaults.object(forKey: "BrainzVideo.microphone") as? Bool ?? true
        clicks = defaults.object(forKey: "BrainzVideo.clicks") as? Bool ?? true
        zoom = defaults.object(forKey: "BrainzVideo.zoom") as? Bool ?? false
        backdrop = VideoBackdrop(rawValue: defaults.string(forKey: "BrainzVideo.backdrop") ?? "") ?? .none
        let stored = defaults.array(forKey: "BrainzVideo.customColor") as? [Double] ?? [0.98, 0.95, 0.89]
        custom = stored.count == 3 ? Color(red: stored[0], green: stored[1], blue: stored[2]) : Color(red: 0.98, green: 0.95, blue: 0.89)
    }

    var style: VideoStyle {
        VideoStyle(backdrop: backdrop, custom: NSColor(custom), zoom: zoom)
    }
}

struct VideoStyle {
    var backdrop: VideoBackdrop
    var custom: NSColor
    var zoom: Bool
    var restyles: Bool { backdrop != .none || zoom }
}

// MARK: - Picking the area

/// Full-screen overlays on every display. Drag for an area, click for that
/// whole screen, Esc to cancel. Returns the area in AppKit global points.
@MainActor
final class AreaPicker {
    private var windows: [NSWindow] = []
    private var toolbar: NSPanel?
    private var continuation: CheckedContinuation<(NSScreen, CGRect)?, Never>?

    func pick(_ options: VideoOptions) async -> (NSScreen, CGRect)? {
        NSApp.activate(ignoringOtherApps: true)
        for screen in NSScreen.screens {
            let window = KeyWindow(contentRect: screen.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.level = .screenSaver
            window.isOpaque = false
            window.backgroundColor = .clear
            window.ignoresMouseEvents = false
            window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            window.setFrame(screen.frame, display: false)
            let view = AreaView(frame: NSRect(origin: .zero, size: screen.frame.size))
            view.finish = { [weak self, weak window] rect in
                guard let self, let window else { return }
                self.done(rect.map { (screen, $0.offsetBy(dx: window.frame.minX, dy: window.frame.minY)) })
            }
            window.contentView = view
            window.makeKeyAndOrderFront(nil)
            window.invalidateCursorRects(for: view)
            windows.append(window)
        }
        windows.first { $0.frame.contains(NSEvent.mouseLocation) }?.makeKey()
        let screen = NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) } ?? NSScreen.main
        if let screen {
            let size = NSSize(width: 640, height: 58)
            let panel = NSPanel(contentRect: NSRect(origin: .zero, size: size),
                                styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            panel.level = NSWindow.Level(rawValue: NSWindow.Level.screenSaver.rawValue + 1)
            panel.isOpaque = false
            panel.backgroundColor = .clear
            panel.hasShadow = true
            panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            panel.contentView = NSHostingView(rootView: VideoToolbar(options: options,
                                                                     whole: { [weak self] in self?.done((screen, screen.frame)) },
                                                                     cancel: { [weak self] in self?.done(nil) }))
            panel.setFrameOrigin(NSPoint(x: screen.frame.midX - size.width / 2, y: screen.visibleFrame.maxY - size.height - 28))
            panel.orderFrontRegardless()
            toolbar = panel
            // The color panel has to sit above the overlay to be usable.
            NSColorPanel.shared.level = NSWindow.Level(rawValue: NSWindow.Level.screenSaver.rawValue + 2)
        }
        return await withCheckedContinuation { self.continuation = $0 }
    }

    private func done(_ result: (NSScreen, CGRect)?) {
        for window in windows { window.orderOut(nil) }
        windows = []
        toolbar?.orderOut(nil)
        toolbar = nil
        NSColorPanel.shared.orderOut(nil)
        continuation?.resume(returning: result)
        continuation = nil
    }
}

private final class KeyWindow: NSWindow {
    override var canBecomeKey: Bool { true }
}

private final class AreaView: NSView {
    var finish: ((CGRect?) -> Void)?
    private var anchor: NSPoint?
    private var current: NSRect?

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func resetCursorRects() { addCursorRect(bounds, cursor: .crosshair) }
    override func viewDidMoveToWindow() { window?.makeFirstResponder(self) }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { finish?(nil) } else if event.keyCode == 36 { finish?(bounds) }
    }

    override func mouseDown(with event: NSEvent) {
        anchor = convert(event.locationInWindow, from: nil)
        current = nil
    }

    override func mouseDragged(with event: NSEvent) {
        guard let anchor else { return }
        let point = convert(event.locationInWindow, from: nil)
        current = NSRect(x: min(anchor.x, point.x), y: min(anchor.y, point.y),
                         width: abs(point.x - anchor.x), height: abs(point.y - anchor.y)).intersection(bounds)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        // A click, not a drag, records the whole screen.
        guard let current, current.width >= 24, current.height >= 24 else { return finish?(bounds) ?? () }
        finish?(current.integral)
    }

    override func draw(_ dirtyRect: NSRect) {
        NSColor.black.withAlphaComponent(0.28).setFill()
        bounds.fill()
        guard let current else { return }
        NSColor.clear.setFill()
        current.fill(using: .copy)
        let border = NSBezierPath(rect: current.insetBy(dx: -1, dy: -1))
        border.lineWidth = 2
        NSColor(honey).setStroke()
        border.stroke()
        let label = "\(Int(current.width)) × \(Int(current.height))" as NSString
        let attributes: [NSAttributedString.Key: Any] = [.font: NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .medium),
                                                         .foregroundColor: NSColor.white]
        let size = label.size(withAttributes: attributes)
        let box = NSRect(x: current.minX, y: max(4, current.minY - size.height - 10), width: size.width + 12, height: size.height + 6)
        NSColor.black.withAlphaComponent(0.7).setFill()
        NSBezierPath(roundedRect: box, xRadius: 5, yRadius: 5).fill()
        label.draw(at: NSPoint(x: box.minX + 6, y: box.minY + 3), withAttributes: attributes)
    }
}

private struct VideoToolbar: View {
    @ObservedObject var options: VideoOptions
    let whole: () -> Void
    let cancel: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            toggle("video.fill", "video.slash.fill", "Camera", $options.camera)
            toggle("mic.fill", "mic.slash.fill", "Mic", $options.microphone)
            toggle("cursorarrow.click.2", "cursorarrow", "Clicks", $options.clicks)
            toggle("plus.magnifyingglass", "plus.magnifyingglass", "Zoom", $options.zoom)
            Divider().frame(height: 22).padding(.horizontal, 2)
            HStack(spacing: 5) {
                ForEach(VideoBackdrop.allCases.filter { $0 != .custom }) { backdrop in
                    Button { options.backdrop = backdrop } label: { swatch(backdrop) }
                        .buttonStyle(.plain)
                        .accessibilityLabel(backdrop == .none ? "No background" : "\(backdrop.rawValue) background")
                }
                ColorPicker("", selection: Binding(get: { options.custom },
                                                   set: { options.custom = $0; options.backdrop = .custom }),
                            supportsOpacity: false)
                    .labelsHidden()
                    .frame(width: 26)
                    .overlay(Circle().strokeBorder(options.backdrop == .custom ? honey : .clear, lineWidth: 2).allowsHitTesting(false))
                    .accessibilityLabel("Custom background color")
            }
            Spacer(minLength: 6)
            Button(action: whole) {
                Text("Whole screen").font(BrainzFont.font(12, .semibold))
                    .padding(.horizontal, 12).padding(.vertical, 7)
                    .background(honey, in: Capsule()).foregroundStyle(.black)
            }.buttonStyle(.plain)
            Button(action: cancel) {
                Image(systemName: "xmark").font(.system(size: 11, weight: .bold)).frame(width: 26, height: 26)
                    .background(.white.opacity(0.08), in: Circle())
            }.buttonStyle(.plain).accessibilityLabel("Cancel")
        }
        .padding(.horizontal, 12)
        .frame(width: 640, height: 58)
        .background(RoundedRectangle(cornerRadius: 16).fill(Color(white: 0.11)))
        .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(.white.opacity(0.1)))
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
    }

    private func toggle(_ on: String, _ off: String, _ label: String, _ value: Binding<Bool>) -> some View {
        Button { withAnimation(.spring(response: 0.25, dampingFraction: 0.7)) { value.wrappedValue.toggle() } } label: {
            VStack(spacing: 2) {
                Image(systemName: value.wrappedValue ? on : off).font(.system(size: 13, weight: .semibold))
                Text(label).font(BrainzFont.font(10, .medium))
            }
            .frame(width: 48, height: 42)
            .foregroundStyle(value.wrappedValue ? honey : .white.opacity(0.45))
            .background(value.wrappedValue ? honey.opacity(0.13) : .clear, in: RoundedRectangle(cornerRadius: 9))
            .scaleEffect(value.wrappedValue ? 1 : 0.96)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityValue(value.wrappedValue ? "On" : "Off")
    }

    private func swatch(_ backdrop: VideoBackdrop) -> some View {
        let selected = options.backdrop == backdrop
        return ZStack {
            if let colors = backdrop.colors {
                Circle().fill(LinearGradient(colors: colors.map(Color.init), startPoint: .topLeading, endPoint: .bottomTrailing))
            } else {
                Circle().strokeBorder(.white.opacity(0.35), style: StrokeStyle(lineWidth: 1.2, dash: [2, 2]))
                Image(systemName: "nosign").font(.system(size: 9)).foregroundStyle(.white.opacity(0.5))
            }
        }
        .frame(width: 20, height: 20)
        .padding(2)
        .overlay(Circle().strokeBorder(selected ? honey : .clear, lineWidth: 2))
        .scaleEffect(selected ? 1.08 : 1)
        .animation(.spring(response: 0.25, dampingFraction: 0.7), value: selected)
    }
}

// MARK: - While recording

/// Click ripples and the drag path, drawn on a click-through panel that IS
/// the recorded area, so they land in the video and never outside it.
@MainActor
final class PointerEffects {
    private var panel: NSPanel?
    private let model = PointerModel()
    private var monitors: [Any] = []
    private var timer: Timer?

    func show(_ area: CGRect) {
        let panel = NSPanel(contentRect: area, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.ignoresMouseEvents = true
        panel.level = .statusBar
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        panel.contentView = NSHostingView(rootView: PointerView(model: model, area: area))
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
    let area: CGRect

    var body: some View {
        TimelineView(.animation) { context in
            Canvas { canvas, _ in
                let now = context.date
                func path(_ marks: [PointerModel.Mark]) -> Path {
                    var path = Path()
                    for (index, mark) in marks.enumerated() {
                        let point = local(mark.point)
                        if index == 0 { path.move(to: point) } else { path.addLine(to: point) }
                    }
                    return path
                }
                let stroke = StrokeStyle(lineWidth: 5, lineCap: .round, lineJoin: .round)
                if model.drag.count > 1 {
                    canvas.stroke(path(model.drag), with: .color(honey.opacity(0.75)), style: stroke)
                }
                for marks in model.fading {
                    let age = marks.first.map { now.timeIntervalSince($0.time) } ?? 1
                    canvas.stroke(path(marks), with: .color(honey.opacity(0.75 * max(0, 1 - age / PointerModel.dragLife))), style: stroke)
                }
                for ripple in model.ripples {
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

    private func local(_ point: CGPoint) -> CGPoint {
        CGPoint(x: point.x - area.minX, y: area.maxY - point.y)
    }
}

/// The camera in a soft square inside the recorded area. Drag it anywhere.
@MainActor
final class CameraBubble {
    private var panel: NSPanel?
    private var session: AVCaptureSession?
    private let sessionQueue = DispatchQueue(label: "app.brainz.capture.camera")
    private var lastFrame: NSRect?
    private(set) var isOn = false

    func show(in area: CGRect) async {
        guard !isOn else { return }
        let allowed: Bool
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: allowed = true
        case .notDetermined: allowed = await AVCaptureDevice.requestAccess(for: .video)
        default: allowed = false
        }
        guard allowed, let device = AVCaptureDevice.default(for: .video),
              let input = try? AVCaptureDeviceInput(device: device) else { return }
        let session = AVCaptureSession()
        // Filmed off the screen at Retina scale, so the feed needs real pixels.
        for preset in [AVCaptureSession.Preset.hd1920x1080, .hd1280x720, .high] where session.canSetSessionPreset(preset) {
            session.sessionPreset = preset
            break
        }
        guard session.canAddInput(input) else { return }
        session.addInput(input)
        let side = max(110, min(240, min(area.width, area.height) * 0.32))
        let view = CameraView(side: side, session: session)
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: side, height: side),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = .popUpMenu
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.isMovableByWindowBackground = true
        panel.contentView = view
        panel.setFrame(lastFrame ?? NSRect(x: area.minX + 20, y: area.minY + 20, width: side, height: side), display: true)
        panel.orderFrontRegardless()
        view.bloom()
        self.panel = panel
        self.session = session
        isOn = true
        sessionQueue.async { session.startRunning() }
    }

    func hide() {
        guard isOn else { return }
        isOn = false
        lastFrame = panel?.frame
        panel?.orderOut(nil)
        panel = nil
        if let session { sessionQueue.async { session.stopRunning() } }
        session = nil
    }
}

private final class CameraView: NSView {
    private let preview: AVCaptureVideoPreviewLayer

    init(side: CGFloat, session: AVCaptureSession) {
        preview = AVCaptureVideoPreviewLayer(session: session)
        super.init(frame: NSRect(x: 0, y: 0, width: side, height: side))
        wantsLayer = true
        guard let layer else { return }
        let radius = side * 0.27
        layer.cornerRadius = radius
        layer.masksToBounds = true
        layer.backgroundColor = NSColor.black.cgColor
        layer.borderWidth = 2.5
        layer.borderColor = NSColor.white.withAlphaComponent(0.9).cgColor
        preview.videoGravity = .resizeAspectFill
        preview.frame = bounds.insetBy(dx: 3, dy: 3)
        preview.cornerRadius = max(0, radius - 3)
        preview.masksToBounds = true
        layer.addSublayer(preview)
    }

    required init?(coder: NSCoder) { nil }

    // Added sublayers don't follow the backing scale; without this the
    // camera is drawn at 1× and filmed soft.
    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        let scale = window?.backingScaleFactor ?? 2
        layer?.contentsScale = scale
        preview.contentsScale = scale
    }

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

@MainActor
final class RecordingBar: ObservableObject {
    @Published var started: Date?
    @Published var saving = false
    @Published var camera = false
    @Published var cameraAvailable = true
    var onStop: () -> Void = {}
    var onDiscard: () -> Void = {}
    var onCamera: () -> Void = {}
    private(set) var panel: NSPanel?
    private var border: NSPanel?

    func show(on screen: NSScreen, area: CGRect) {
        let size = NSSize(width: 268, height: 46)
        let panel = NSPanel(contentRect: NSRect(origin: .zero, size: size),
                            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        panel.level = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue + 1)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.isMovableByWindowBackground = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.contentView = NSHostingView(rootView: RecordingBarView(bar: self))
        // Below the area when there's room, else along the bottom of the screen.
        let visible = screen.visibleFrame
        let below = area.minY - size.height - 14
        let y = below >= visible.minY + 8 ? below : visible.minY + 22
        let x = min(max(visible.minX + 8, area.midX - size.width / 2), visible.maxX - size.width - 8)
        panel.setFrameOrigin(NSPoint(x: x, y: y))
        panel.orderFrontRegardless()
        self.panel = panel
        if area != screen.frame {
            let frame = area.insetBy(dx: -4, dy: -4)
            let border = NSPanel(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            border.level = .statusBar
            border.isOpaque = false
            border.backgroundColor = .clear
            border.hasShadow = false
            border.ignoresMouseEvents = true
            border.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            border.contentView = AreaBorder(frame: NSRect(origin: .zero, size: frame.size))
            border.setFrame(frame, display: true)
            border.orderFrontRegardless()
            self.border = border
        }
    }

    /// Windows that must never appear in the video.
    var privateWindows: [NSWindow] { [panel, border].compactMap { $0 } }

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
        NSColor(honey).withAlphaComponent(0.9).setStroke()
        path.stroke()
    }
}

private struct RecordingBarView: View {
    @ObservedObject var bar: RecordingBar

    var body: some View {
        HStack(spacing: 8) {
            if bar.saving {
                ProgressView().controlSize(.small)
                Text("Saving video…").font(BrainzFont.font(13, .medium))
                Spacer()
            } else {
                Circle().fill(Color.red).frame(width: 9, height: 9)
                    .shadow(color: .red.opacity(0.6), radius: 4)
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    Text(elapsed(context.date)).font(BrainzFont.font(13, .semibold)).monospacedDigit()
                }
                .frame(width: 44, alignment: .leading)
                Spacer(minLength: 0)
                if bar.cameraAvailable {
                    icon(bar.camera ? "video.fill" : "video.slash.fill", bar.camera ? "Hide camera" : "Show camera", action: bar.onCamera)
                }
                icon("trash", "Discard recording", action: bar.onDiscard)
                Button(action: bar.onStop) {
                    HStack(spacing: 5) {
                        RoundedRectangle(cornerRadius: 2).frame(width: 9, height: 9)
                        Text("Stop").font(BrainzFont.font(13, .semibold))
                    }
                    .padding(.horizontal, 12).padding(.vertical, 7)
                    .background(honey, in: Capsule()).foregroundStyle(.black)
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Stop and save")
            }
        }
        .padding(.horizontal, 12)
        .frame(width: 268, height: 46)
        .background(Capsule().fill(Color(white: 0.11)))
        .overlay(Capsule().strokeBorder(.white.opacity(0.1)))
        .foregroundStyle(.white)
        .environment(\.colorScheme, .dark)
    }

    private func icon(_ name: String, _ label: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: name).font(.system(size: 13, weight: .semibold)).frame(width: 30, height: 30)
                .background(.white.opacity(0.08), in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }

    private func elapsed(_ now: Date) -> String {
        let seconds = max(0, Int(now.timeIntervalSince(bar.started ?? now)))
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }
}

/// 3, 2, 1 in the middle of the chosen area. Esc or ✕ cancels.
@MainActor
func countdown(in area: CGRect) async -> Bool {
    let size = NSSize(width: 120, height: 120)
    let panel = NSPanel(contentRect: NSRect(origin: .zero, size: size),
                        styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    panel.level = .screenSaver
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
    for next in [3, 2, 1] {
        withAnimation(.spring(response: 0.3, dampingFraction: 0.6)) { model.count = next }
        for _ in 0..<7 {
            try? await Task.sleep(for: .milliseconds(100))
            if cancelled { return false }
        }
    }
    return !cancelled
}

@MainActor
private final class CountdownModel: ObservableObject {
    @Published var count = 3
}

private struct CountdownView: View {
    @ObservedObject var model: CountdownModel

    var body: some View {
        Text("\(model.count)")
            .font(BrainzFont.font(56, .bold))
            .contentTransition(.numericText(countsDown: true))
            .foregroundStyle(.white)
            .frame(width: 120, height: 120)
            .background(Circle().fill(Color(white: 0.08).opacity(0.85)))
            .overlay(Circle().strokeBorder(honey.opacity(0.8), lineWidth: 3))
            .environment(\.colorScheme, .dark)
    }
}

/// Clicks inside the area, as fractions (top-left origin) and seconds.
struct VideoClick: Equatable {
    var time: Double
    var x: Double
    var y: Double
}

// MARK: - Recording

@available(macOS 15.0, *)
extension Recorder {
    @MainActor func recordVideo(_ entry: Entry, root: URL, managed: Bool) async throws -> Bool {
        let options = VideoOptions()
        guard let (screen, area) = await AreaPicker().pick(options) else { return false }
        if options.microphone, !(await AVCaptureDevice.requestAccess(for: .audio)) { options.microphone = false }
        guard await countdown(in: area) else { return false }

        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        let screenID = (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value
        guard let display = content.displays.first(where: { $0.displayID == screenID }) else { throw CaptureError.noDisplay }

        let bar = RecordingBar()
        let camera = CameraBubble()
        let pointer = PointerEffects()
        var discarded = false
        bar.onStop = { [weak self] in self?.stopRecording() }
        bar.onDiscard = { [weak self] in discarded = true; self?.stopRecording() }
        bar.onCamera = {
            Task { @MainActor in
                if camera.isOn { camera.hide() } else { await camera.show(in: area) }
                bar.camera = camera.isOn
                options.camera = camera.isOn
            }
        }
        bar.show(on: screen, area: area)
        if options.camera { await camera.show(in: area) }
        bar.camera = camera.isOn
        if options.clicks { pointer.show(area) }
        defer {
            pointer.hide()
            camera.hide()
            bar.close()
        }

        // The controls stay out of the video; the camera and pointer stay in.
        let windows = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true).windows
        let hidden = Set(bar.privateWindows.map { CGWindowID($0.windowNumber) })
        let filter = SCContentFilter(display: display, excludingWindows: windows.filter { hidden.contains($0.windowID) })
        let config = SCStreamConfiguration()
        let whole = area == screen.frame
        let local = CGRect(x: area.minX - screen.frame.minX, y: screen.frame.maxY - area.maxY, width: area.width, height: area.height)
        if !whole { config.sourceRect = local }
        let pixels = Self.pixelSize(points: area.size, scale: screen.backingScaleFactor)
        config.width = Int(pixels.width)
        config.height = Int(pixels.height)
        config.captureResolution = .best
        config.minimumFrameInterval = CMTime(value: 1, timescale: 60)
        config.queueDepth = 8
        config.showsCursor = true
        config.capturesAudio = true
        config.captureMicrophone = options.microphone
        config.excludesCurrentProcessAudio = true
        let stream = SCStream(filter: filter, configuration: config, delegate: self)
        let capture = folder.appendingPathComponent("Capture.mov")
        let settings = SCRecordingOutputConfiguration()
        settings.outputURL = capture
        settings.outputFileType = .mov
        settings.videoCodecType = .h264
        let recording = SCRecordingOutput(configuration: settings, delegate: self)
        video = recording
        try stream.addRecordingOutput(recording)
        if options.microphone { try stream.addStreamOutput(self, type: .microphone, sampleHandlerQueue: queue) }

        let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        status.button?.title = "● Brainz · Stop"
        status.button?.target = self
        status.button?.action = #selector(stopRecording)
        defer { NSStatusBar.system.removeStatusItem(status) }

        var clicks = [VideoClick]()
        let began = Date()
        let watcher = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown]) { _ in
            let point = NSEvent.mouseLocation
            guard area.contains(point) else { return }
            clicks.append(VideoClick(time: Date().timeIntervalSince(began),
                                     x: (point.x - area.minX) / area.width, y: 1 - (point.y - area.minY) / area.height))
        }
        defer { if let watcher { NSEvent.removeMonitor(watcher) } }

        let live = root.appendingPathComponent("active.json")
        let signal = folder.appendingPathComponent("stop")
        try await stream.startCapture()
        let startedUptime = ProcessInfo.processInfo.systemUptime
        bar.started = Date()
        defer { try? files.removeItem(at: live) }
        do {
            try JSONEncoder().encode(entry).write(to: live, options: .atomic)
            while !stop && !files.fileExists(atPath: signal.path) && !(managed && getppid() == 1) {
                if queue.sync(execute: { failure != nil || videoDone }) { break }
                try await Task.sleep(for: .milliseconds(200))
            }
        } catch {
            try? await stream.stopCapture()
            throw error
        }
        bar.saving = true
        pointer.hide()
        try await stream.stopCapture()
        camera.hide()
        for _ in 0..<150 {
            if queue.sync(execute: { videoDone || failure != nil }) { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        queue.sync { microphone.close() }
        if let error = queue.sync(execute: { failure }) { throw error }
        guard queue.sync(execute: { videoDone }) else { throw CaptureError.recordingFailed }
        if discarded { return false }

        let output = folder.appendingPathComponent(entry.kind.file)
        let narration = microphone.start.map { (url: microphone.url, offset: max(0, $0 - startedUptime)) }
        try await VideoFinish.finish(capture: capture, narration: narration, style: options.style,
                                     clicks: clicks, to: output)
        for leftover in [capture, microphone.url] { try? files.removeItem(at: leftover) }
        VideoFinish.poster(for: output, to: folder.appendingPathComponent("Poster.png"))
        let item = NSPasteboardItem()
        item.setString(output.absoluteString, forType: .fileURL)
        item.setString(output.path, forType: .string)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.writeObjects([item])
        return true
    }

    /// Native pixels, kept within what the H.264 hardware encoder accepts.
    nonisolated static func pixelSize(points: CGSize, scale: CGFloat) -> CGSize {
        let width = points.width * scale, height = points.height * scale
        let (long, short) = width >= height ? (3840.0, 2160.0) : (2160.0, 3840.0)
        let fit = min(1, long / width, short / height)
        return CGSize(width: max(2, (width * fit / 2).rounded(.down) * 2), height: max(2, (height * fit / 2).rounded(.down) * 2))
    }
}

// MARK: - Finishing the file

enum VideoFinish {
    /// Capture.mov (+ microphone when the capture lacks it) → one H.264 and
    /// one AAC track; then, if styled, framed on the background with zooms.
    static func finish(capture: URL, narration: (url: URL, offset: Double)?, style: VideoStyle,
                       clicks: [VideoClick], to output: URL) async throws {
        let folder = output.deletingLastPathComponent()
        let shared = style.restyles ? folder.appendingPathComponent(".shared-\(UUID().uuidString).mp4") : output
        defer { if shared != output { try? files.removeItem(at: shared) } }
        try await shareReady(capture, narration: narration, to: shared)
        if style.restyles { try await restyle(shared, style: style, clicks: clicks, to: output) }
    }

    static func shareReady(_ movieURL: URL, narration: (url: URL, offset: Double)?, to output: URL) async throws {
        let movie = AVURLAsset(url: movieURL)
        let duration = try await movie.load(.duration)
        guard duration.seconds.isFinite, duration.seconds > 0,
              let video = try await movie.loadTracks(withMediaType: .video).first else { throw CaptureError.recordingFailed }
        let folder = output.deletingLastPathComponent()
        let audioTracks = try await movie.loadTracks(withMediaType: .audio)
        // ScreenCaptureKit writes the microphone into the movie on its own
        // track; only fall back to the separate file when it didn't.
        let extra = audioTracks.count >= 2 ? nil : narration.flatMap { regular($0.url) ? $0 : nil }
        var mixed: URL?
        defer { if let mixed { try? files.removeItem(at: mixed) } }
        if !audioTracks.isEmpty || extra != nil {
            let url = folder.appendingPathComponent(".mix-\(UUID().uuidString).m4a")
            try await mixAudio(movie, duration: duration, extra: extra, to: url)
            mixed = url
        }
        let composition = AVMutableComposition()
        guard let videoTarget = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { throw CaptureError.recordingFailed }
        let range = try await video.load(.timeRange)
        try videoTarget.insertTimeRange(CMTimeRangeGetIntersection(range, otherRange: CMTimeRange(start: .zero, duration: duration)),
                                        of: video, at: range.start)
        videoTarget.preferredTransform = try await video.load(.preferredTransform)
        let audio = mixed.map { AVURLAsset(url: $0) }
        if let audio, let source = try await audio.loadTracks(withMediaType: .audio).first,
           let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
            let length = CMTimeMinimum(try await audio.load(.duration), duration)
            try target.insertTimeRange(CMTimeRange(start: .zero, duration: length), of: source, at: .zero)
        }
        guard let export = AVAssetExportSession(asset: composition, presetName: AVAssetExportPresetPassthrough) else {
            throw CaptureError.recordingFailed
        }
        try? files.removeItem(at: output)
        export.shouldOptimizeForNetworkUse = true
        try await export.export(to: output, as: .mp4)
        // The composition's audio track references this asset weakly.
        withExtendedLifetime(audio) {}
    }

    /// Every audio source summed into stereo 48 kHz AAC.
    private static func mixAudio(_ movie: AVURLAsset, duration: CMTime, extra: (url: URL, offset: Double)?, to url: URL) async throws {
        let composition = AVMutableComposition()
        var parameters = [AVMutableAudioMixInputParameters]()
        for track in try await movie.loadTracks(withMediaType: .audio) {
            let range = CMTimeRangeGetIntersection(try await track.load(.timeRange), otherRange: CMTimeRange(start: .zero, duration: duration))
            guard range.duration.seconds > 0,
                  let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) else { continue }
            try target.insertTimeRange(range, of: track, at: range.start)
            parameters.append(AVMutableAudioMixInputParameters(track: target))
        }
        // A track holds its asset weakly; keep the file's asset alive until the insert is done.
        let extraAsset = extra.map { AVURLAsset(url: $0.url) }
        if let extra, let extraAsset, let source = try await extraAsset.loadTracks(withMediaType: .audio).first,
           let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
            let start = CMTime(seconds: extra.offset, preferredTimescale: 600)
            let available = CMTimeSubtract(duration, start)
            if available.seconds > 0 {
                let length = CMTimeMinimum(try await extraAsset.load(.duration), available)
                try target.insertTimeRange(CMTimeRange(start: .zero, duration: length), of: source, at: start)
                parameters.append(AVMutableAudioMixInputParameters(track: target))
            }
        }
        guard !parameters.isEmpty else { throw CaptureError.noAudio }
        let mix = AVMutableAudioMix()
        mix.inputParameters = parameters
        let tracks = try await composition.loadTracks(withMediaType: .audio)
        let reader = try AVAssetReader(asset: composition)
        let readerOutput = AVAssetReaderAudioMixOutput(audioTracks: tracks, audioSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: 2,
            AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true, AVLinearPCMIsNonInterleaved: false,
        ])
        readerOutput.audioMix = mix
        guard reader.canAdd(readerOutput) else { throw CaptureError.badAudio }
        reader.add(readerOutput)
        try? files.removeItem(at: url)
        let writer = try AVAssetWriter(url: url, fileType: .m4a)
        let input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: 2, AVEncoderBitRateKey: 192_000,
        ])
        input.expectsMediaDataInRealTime = false
        guard writer.canAdd(input) else { throw CaptureError.badAudio }
        writer.add(input)
        guard reader.startReading(), writer.startWriting() else { throw CaptureError.badAudio }
        writer.startSession(atSourceTime: .zero)
        let pump = DispatchQueue(label: "app.brainz.capture.mix")
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            input.requestMediaDataWhenReady(on: pump) {
                while input.isReadyForMoreMediaData {
                    if let sample = readerOutput.copyNextSampleBuffer() {
                        input.append(sample)
                    } else {
                        input.markAsFinished()
                        continuation.resume()
                        return
                    }
                }
            }
        }
        await writer.finishWriting()
        withExtendedLifetime(extraAsset) {}
        guard reader.status != .failed, writer.status == .completed else { throw CaptureError.badAudio }
    }

    /// Re-renders the video on the background with rounded corners and a
    /// soft shadow, zooming toward clicks when asked. Same pixel size out.
    static func restyle(_ source: URL, style: VideoStyle, clicks: [VideoClick], to output: URL) async throws {
        let asset = AVURLAsset(url: source)
        guard let track = try await asset.loadTracks(withMediaType: .video).first else { throw CaptureError.recordingFailed }
        let natural = try await track.load(.naturalSize)
        let styler = VideoStyler(size: natural, style: style, clicks: clicks)
        let composition = AVMutableVideoComposition(asset: asset) { request in
            request.finish(with: styler.render(request.sourceImage, at: request.compositionTime.seconds), context: nil)
        }
        composition.renderSize = natural
        composition.frameDuration = CMTime(value: 1, timescale: 60)
        guard let export = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHighestQuality) else {
            throw CaptureError.recordingFailed
        }
        export.videoComposition = composition
        export.shouldOptimizeForNetworkUse = true
        try? files.removeItem(at: output)
        try await export.export(to: output, as: .mp4)
    }

    static func poster(for movie: URL, to url: URL) {
        let generator = AVAssetImageGenerator(asset: AVURLAsset(url: movie))
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 720, height: 720)
        let semaphore = DispatchSemaphore(value: 0)
        generator.generateCGImageAsynchronously(for: CMTime(seconds: 0.5, preferredTimescale: 600)) { image, _, _ in
            if let image, let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
                try? data.write(to: url, options: .atomic)
            }
            semaphore.signal()
        }
        _ = semaphore.wait(timeout: .now() + 10)
    }
}

/// Zoom windows from clicks: clicks close together share one window.
enum VideoZoom {
    struct Window: Equatable { var start: Double; var end: Double; var x: Double; var y: Double }

    static func windows(_ clicks: [VideoClick], hold: Double = 1.8, gap: Double = 1.2, lead: Double = 0.35) -> [Window] {
        var result = [Window]()
        var cluster = [VideoClick]()
        func flush() {
            guard let first = cluster.first, let last = cluster.last else { return }
            result.append(Window(start: max(0, first.time - lead), end: last.time + hold,
                                 x: cluster.map(\.x).reduce(0, +) / Double(cluster.count),
                                 y: cluster.map(\.y).reduce(0, +) / Double(cluster.count)))
            cluster = []
        }
        for click in clicks.sorted(by: { $0.time < $1.time }) {
            if let last = cluster.last, click.time - last.time > gap { flush() }
            cluster.append(click)
        }
        flush()
        return result
    }

    /// Scale and centre (top-left fractions) at a moment; 1 means no zoom.
    static func zoom(at time: Double, _ windows: [Window], scale: Double = 1.7, ease: Double = 0.4) -> (Double, Double, Double) {
        func smooth(_ value: Double) -> Double { let clamped = min(1, max(0, value)); return clamped * clamped * (3 - 2 * clamped) }
        var best = (1.0, 0.5, 0.5)
        for window in windows {
            let amount = min(smooth((time - window.start) / ease), smooth((window.end - time) / ease))
            let current = 1 + (scale - 1) * amount
            if amount > 0, current > best.0 { best = (current, window.x, window.y) }
        }
        return best
    }
}

final class VideoStyler: @unchecked Sendable {
    let size: CGSize
    private let windows: [VideoZoom.Window]
    private let backdrop: CIImage?
    private let mask: CIImage?
    private let shadow: CIImage?
    private let card: CGRect

    init(size: CGSize, style: VideoStyle, clicks: [VideoClick]) {
        self.size = size
        windows = style.zoom ? VideoZoom.windows(clicks) : []
        let canvas = CGRect(origin: .zero, size: size)
        guard style.backdrop != .none else {
            backdrop = nil; mask = nil; shadow = nil; card = canvas
            return
        }
        let pad = max(24, (min(size.width, size.height) * 0.07).rounded())
        let fit = min((size.width - pad * 2) / size.width, (size.height - pad * 2) / size.height)
        card = CGRect(x: (size.width - size.width * fit) / 2, y: (size.height - size.height * fit) / 2,
                      width: size.width * fit, height: size.height * fit)
        if let colors = style.backdrop.colors {
            let gradient = CIFilter.linearGradient()
            gradient.color0 = CIColor(color: colors[0]) ?? .white
            gradient.color1 = CIColor(color: colors[1]) ?? .black
            gradient.point0 = CGPoint(x: 0, y: size.height)
            gradient.point1 = CGPoint(x: size.width, y: 0)
            backdrop = gradient.outputImage?.cropped(to: canvas)
        } else {
            backdrop = CIImage(color: CIColor(color: style.custom.usingColorSpace(.sRGB) ?? style.custom) ?? .white).cropped(to: canvas)
        }
        let radius = max(10, min(size.width, size.height) * 0.018)
        mask = Self.rounded(card, radius: radius, canvas: canvas)
        shadow = Self.rounded(card.offsetBy(dx: 0, dy: -size.height * 0.006), radius: radius, canvas: canvas)
            .applyingFilter("CIGaussianBlur", parameters: [kCIInputRadiusKey: max(12, size.width * 0.008)])
            .applyingFilter("CIColorMatrix", parameters: [
                "inputRVector": CIVector(x: 0, y: 0, z: 0, w: 0), "inputGVector": CIVector(x: 0, y: 0, z: 0, w: 0),
                "inputBVector": CIVector(x: 0, y: 0, z: 0, w: 0), "inputAVector": CIVector(x: 0, y: 0, z: 0, w: 0.4),
            ])
            .cropped(to: canvas)
    }

    func render(_ image: CIImage, at time: Double) -> CIImage {
        let bounds = CGRect(origin: .zero, size: size)
        var frame = image.transformed(by: CGAffineTransform(translationX: -image.extent.minX, y: -image.extent.minY))
        let (scale, x, y) = VideoZoom.zoom(at: time, windows)
        if scale > 1.001 {
            let width = size.width / scale, height = size.height / scale
            // Fractions are top-left; Core Image is bottom-left.
            let crop = CGRect(x: min(max(0, size.width * x - width / 2), size.width - width),
                              y: min(max(0, size.height * (1 - y) - height / 2), size.height - height),
                              width: width, height: height)
            frame = frame.cropped(to: crop)
                .transformed(by: CGAffineTransform(translationX: -crop.minX, y: -crop.minY))
                .transformed(by: CGAffineTransform(scaleX: scale, y: scale))
                .cropped(to: bounds)
        }
        guard let backdrop, let mask, let shadow else { return frame }
        let placed = frame
            .transformed(by: CGAffineTransform(scaleX: card.width / size.width, y: card.height / size.height))
            .transformed(by: CGAffineTransform(translationX: card.minX, y: card.minY))
            .applyingFilter("CIBlendWithAlphaMask", parameters: [kCIInputBackgroundImageKey: CIImage.empty(), kCIInputMaskImageKey: mask])
        return placed.composited(over: shadow.composited(over: backdrop)).cropped(to: bounds)
    }

    private static func rounded(_ rect: CGRect, radius: CGFloat, canvas: CGRect) -> CIImage {
        let image = NSImage(size: canvas.size, flipped: false) { _ in
            NSColor.white.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        guard let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return CIImage.empty() }
        return CIImage(cgImage: cgImage)
    }
}
