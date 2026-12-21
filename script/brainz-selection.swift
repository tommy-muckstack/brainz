// Adapted from My Man's CaptureEngine, DisplayLayout and SelectionOverlay (fe85389).
// Copyright 2026 MuckStack, LLC. Apache-2.0, see third_party/myman.
// Brainz changes include async selection, window picking and display change handling.
import AppKit
import CoreImage
import CoreText
import ScreenCaptureKit

/// A composite screenshot of all displays plus the exact geometry used to
/// build it. Consumers that crop the composite MUST use this geometry instead
/// of recomputing it from NSScreen — the display sets can disagree during
/// clamshell/hotplug transitions, which shifts every crop.
struct CompositeCapture {
    let image: NSImage
    /// Bounding rect of all captured displays, points, bottom-left origin.
    let combinedFrame: CGRect
    /// The scale factor the composite was rendered at (max of all displays).
    let scaleFactor: CGFloat

    /// Crop a region (virtual-desktop points, bottom-left origin) out of the
    /// composite. Clamps to the image bounds so edge-of-screen selections
    /// survive float rounding; nil only if the region misses entirely.
    func crop(to rect: CGRect) -> NSImage? {
        guard let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            return nil
        }
        let relativeX = rect.origin.x - combinedFrame.origin.x
        // Flip Y: bottom-left virtual desktop → top-left image coords
        let distanceFromTop = (combinedFrame.origin.y + combinedFrame.height) - (rect.origin.y + rect.height)
        let pixelRect = CGRect(
            x: relativeX * scaleFactor,
            y: distanceFromTop * scaleFactor,
            width: rect.width * scaleFactor,
            height: rect.height * scaleFactor
        )
        let bounds = CGRect(x: 0, y: 0, width: cgImage.width, height: cgImage.height)
        let clamped = pixelRect.intersection(bounds)
        guard !clamped.isEmpty, let cropped = cgImage.cropping(to: clamped) else { return nil }
        return NSImage(
            cgImage: cropped,
            size: CGSize(width: clamped.width / scaleFactor, height: clamped.height / scaleFactor)
        )
    }

    /// One display's pixels plus the desktop frame they cover.
    struct Layer {
        let image: CGImage
        /// Points, bottom-left origin (NSScreen.frame).
        let frame: CGRect
        let scaleFactor: CGFloat
    }

    /// Paste per-display captures into one canvas covering `combinedFrame`.
    /// Kept free of ScreenCaptureKit so the placement math is unit-testable.
    static func compose(_ layers: [Layer], combinedFrame: CGRect, scaleFactor maxScale: CGFloat) -> CompositeCapture? {
        let pixelWidth = Int(combinedFrame.width * maxScale)
        let pixelHeight = Int(combinedFrame.height * maxScale)
        guard pixelWidth > 0, pixelHeight > 0, let context = CGContext(
            data: nil, width: pixelWidth, height: pixelHeight,
            bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
        ) else { return nil }

        // Transparent base handles gaps between monitors.
        context.clear(CGRect(x: 0, y: 0, width: pixelWidth, height: pixelHeight))

        for layer in layers {
            // CGContext shares the virtual desktop's bottom-left origin, so
            // no y-flip here; only crop(to:) flips, because it reads the
            // finished (top-left origin) image. Flipping on both sides
            // mirrors any display that doesn't touch both the top and bottom
            // of the combined frame, e.g. a laptop beside a taller monitor.
            let relativeX = (layer.frame.origin.x - combinedFrame.origin.x) * maxScale
            let relativeY = (layer.frame.origin.y - combinedFrame.origin.y) * maxScale
            // Each display captures at its own scale; normalize into the composite's.
            let ratio = maxScale / layer.scaleFactor
            context.draw(layer.image, in: CGRect(
                x: relativeX, y: relativeY,
                width: CGFloat(layer.image.width) * ratio,
                height: CGFloat(layer.image.height) * ratio
            ))
        }

        guard let composite = context.makeImage() else { return nil }
        return CompositeCapture(
            image: NSImage(cgImage: composite, size: combinedFrame.size),
            combinedFrame: combinedFrame,
            scaleFactor: maxScale
        )
    }
}


/// One display, with the SCDisplay ↔ NSScreen pairing needed for capture.
struct DisplayInfo: Identifiable {
    let id: CGDirectDisplayID
    let scDisplay: SCDisplay
    let frame: CGRect
    let scaleFactor: CGFloat

    var pixelWidth: Int { Int(CGFloat(scDisplay.width) * scaleFactor) }
    var pixelHeight: Int { Int(CGFloat(scDisplay.height) * scaleFactor) }
}

@MainActor
enum DisplayLayout {
    /// Pair each SCDisplay with its NSScreen by CGDirectDisplayID. Displays
    /// with no NSScreen match (mirroring/hotplug transitions) are skipped.
    static func allDisplays(from content: SCShareableContent) -> [DisplayInfo] {
        var screensByID: [CGDirectDisplayID: NSScreen] = [:]
        for screen in NSScreen.screens {
            if let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID {
                screensByID[id] = screen
            }
        }
        return content.displays.compactMap { scDisplay in
            screensByID[scDisplay.displayID].map {
                DisplayInfo(id: scDisplay.displayID, scDisplay: scDisplay, frame: $0.frame, scaleFactor: $0.backingScaleFactor)
            }
        }
        .sorted { $0.frame.origin.x < $1.frame.origin.x }
    }

    static func combinedFrame(of displays: [DisplayInfo]) -> CGRect {
        guard let first = displays.first else { return .zero }
        return displays.dropFirst().reduce(first.frame) { $0.union($1.frame) }
    }
}

// Ventura predates SCScreenshotManager. Collect one complete frame from
// ScreenCaptureKit and stop the stream before showing any selection UI.
private final class FirstFrame: NSObject, SCStreamOutput, SCStreamDelegate {
    let frames = AsyncThrowingStream<CGImage, Error>.makeStream(bufferingPolicy: .bufferingOldest(1))

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen,
              let info = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]],
              let status = info.first?[.status] as? Int, status == SCFrameStatus.complete.rawValue,
              let buffer = sample.imageBuffer else { return }
        let image = CIImage(cvPixelBuffer: buffer)
        if let frame = CIContext().createCGImage(image, from: image.extent) {
            frames.continuation.yield(frame)
            frames.continuation.finish()
        } else {
            frames.continuation.finish(throwing: CaptureError.interrupted)
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        frames.continuation.finish(throwing: error)
    }
}

@MainActor
enum FrozenScreenshot {
    static func select() async throws -> Data? {
        let capture = try await captureAllDisplaysComposite()
        let overlay = SelectionOverlayCoordinator(frozenCapture: capture)
        guard let rect = await overlay.select() else { return nil }
        guard let image = capture.crop(to: rect)?.cgImage(forProposedRect: nil, context: nil, hints: nil),
              let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
        else { throw CaptureError.interrupted }
        return png
    }

    private static func snapshot(_ display: DisplayInfo) async throws -> CGImage {
        let filter = SCContentFilter(display: display.scDisplay, excludingWindows: [])
        let config = SCStreamConfiguration()
        config.width = display.pixelWidth
        config.height = display.pixelHeight
        config.showsCursor = false
        if #available(macOS 14.0, *) {
            return try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        }
        let output = FirstFrame()
        let stream = SCStream(filter: filter, configuration: config, delegate: output)
        try stream.addStreamOutput(output, type: .screen, sampleHandlerQueue: DispatchQueue(label: "brainz.snapshot"))
        try await stream.startCapture()
        let timeout = Task {
            try await Task.sleep(nanoseconds: 3_000_000_000)
            output.frames.continuation.finish(throwing: CaptureError.interrupted)
        }
        defer { timeout.cancel() }
        var iterator = output.frames.stream.makeAsyncIterator()
        let image: CGImage?
        do { image = try await iterator.next() }
        catch {
            try? await stream.stopCapture()
            throw error
        }
        try await stream.stopCapture()
        guard let image else { throw CaptureError.interrupted }
        return image
    }

    private static func captureAllDisplaysComposite() async throws -> CompositeCapture {
        // Like My Man, try the actual capture API before prompting. Reuse
        // the authorized result so normal shortcuts need only one query.
        let content: SCShareableContent
        do {
            content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        } catch {
            guard CGRequestScreenCaptureAccess() else { throw CaptureError.permissionDenied }
            content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        }
        let displays = DisplayLayout.allDisplays(from: content)
        guard !displays.isEmpty, displays.count == NSScreen.screens.count else { throw CaptureError.noDisplay }

        let combinedFrame = DisplayLayout.combinedFrame(of: displays)
        // Use the max scale factor of ALL displays — must match the scale the
        // crop math assumes, or selections on lower-DPI displays land wrong.
        let maxScale = displays.map(\.scaleFactor).max() ?? 2.0

        var layers: [CompositeCapture.Layer] = []
        for display in displays {
            let image = try await snapshot(display)
            layers.append(.init(image: image, frame: display.frame, scaleFactor: display.scaleFactor))
        }

        let current = DisplayLayout.allDisplays(from: content)
        guard displays.count == NSScreen.screens.count, current.count == displays.count,
              zip(displays, current).allSatisfy({ $0.id == $1.id && $0.frame == $1.frame && $0.scaleFactor == $1.scaleFactor }),
              let composite = CompositeCapture.compose(layers, combinedFrame: combinedFrame, scaleFactor: maxScale) else {
            throw CaptureError.interrupted
        }
        return composite
    }
}

@MainActor
final class SelectionOverlayCoordinator {
    private var childWindows: [SelectionOverlayWindow] = []
    private var completion: CheckedContinuation<CGRect?, Never>?
    private var screenObserver: NSObjectProtocol?
    private var windowMode = false
    private var frames: [CGRect] = []

    func select() async -> CGRect? {
        // Retain the panels through suspension. Their event handlers hold weak references.
        defer { hideAll() }
        return await withCheckedContinuation { callback in
            completion = callback
            showAll()
        }
    }

    private func finish(_ rect: CGRect?) {
        guard let callback = completion else { return }
        completion = nil
        hideAll()
        callback.resume(returning: rect)
    }

    // Front to back, in AppKit coordinates. Space uses only visible pixels
    // in the highlighted bounds and never initiates another capture.
    private static func windowFrames() -> [CGRect] {
        guard let top = NSScreen.screens.first?.frame.maxY,
              let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                       kCGNullWindowID) as? [[String: Any]] else { return [] }
        return windows.compactMap { info in
            guard info[kCGWindowLayer as String] as? Int == 0,
                  (info[kCGWindowAlpha as String] as? Double ?? 1) > 0,
                  let bounds = info[kCGWindowBounds as String] as? NSDictionary,
                  let rect = CGRect(dictionaryRepresentation: bounds), !rect.isEmpty else { return nil }
            return CGRect(x: rect.minX, y: top - rect.maxY, width: rect.width, height: rect.height)
        }
    }

    func handleMove(at point: CGPoint) {
        guard selectionStart == nil else { return }
        restartIdleTimer()
        guard windowMode else { return }
        if let rect = frames.first(where: { $0.contains(point) }) {
            for window in childWindows {
                window.updateSelection(start: rect.origin, current: CGPoint(x: rect.maxX, y: rect.maxY))
            }
        } else {
            for window in childWindows { window.clearSelection() }
        }
    }


    private var selectionStart: CGPoint?

    /// Guards hideAll() so the crosshair-cursor pop can never run twice — an
    /// unbalanced NSCursor.pop() corrupts the cursor stack.
    private(set) var isShowing = false
    /// Esc must work even when no overlay panel managed to become key (a
    /// menu-bar app's non-activating panels sometimes don't), so it is
    /// watched with event monitors rather than only in keyDown.
    private var keyMonitors: [Any] = []
    /// Nothing picked within this long and the overlay leaves on its own,
    /// so a forgotten or stuck selection never traps the screen.
    let idleTimeout: TimeInterval
    private var idleTimer: Timer?

    init(frozenCapture: CompositeCapture, idleTimeout: TimeInterval = 10) {
        self.idleTimeout = idleTimeout
        for screen in NSScreen.screens {
            childWindows.append(
                SelectionOverlayWindow(screen: screen, coordinator: self, frozenCapture: frozenCapture)
            )
        }
    }

    private func showAll() {
        frames = Self.windowFrames()
        screenObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.handleCancel() }
        }
        selectionStart = nil
        for window in childWindows {
            window.clearSelection()
            window.orderFrontRegardless()
            window.makeFirstResponder(window.contentView)
        }
        // Start keyboard focus on the display where selection will begin.
        // Other displays still accept the first press through acceptsFirstMouse.
        let pointerWindow = childWindows.first { $0.frame.contains(NSEvent.mouseLocation) }
        (pointerWindow ?? childWindows.first)?.makeKey()
        isShowing = true
        NSCursor.crosshair.push()
        installEscapeMonitors()
        restartIdleTimer()
    }

    func hideAll() {
        guard isShowing else { return }
        isShowing = false
        if let screenObserver { NotificationCenter.default.removeObserver(screenObserver) }
        screenObserver = nil
        idleTimer?.invalidate(); idleTimer = nil
        for monitor in keyMonitors { NSEvent.removeMonitor(monitor) }
        keyMonitors = []
        for window in childWindows {
            window.ignoresMouseEvents = true
            window.disableCursorRects()
            window.orderOut(nil)
        }
        NSCursor.pop()
        NSCursor.arrow.set()
    }

    private func installEscapeMonitors() {
        let isEscape: (NSEvent) -> Bool = { $0.type == .keyDown && $0.keyCode == 53 }
        if let local = NSEvent.addLocalMonitorForEvents(matching: .keyDown, handler: { [weak self] event in
            guard let self, self.isShowing else { return event }
            if event.keyCode == 49, self.selectionStart == nil {
                if !event.isARepeat {
                    self.windowMode.toggle()
                    for window in self.childWindows { window.clearSelection() }
                    self.handleMove(at: NSEvent.mouseLocation)
                }
                return nil
            }
            guard isEscape(event) else { return event }
            self.handleCancel()
            return nil
        }) { keyMonitors.append(local) }
        if let global = NSEvent.addGlobalMonitorForEvents(matching: .keyDown, handler: { [weak self] event in
            guard let self, self.isShowing, isEscape(event) else { return }
            self.handleCancel()
        }) { keyMonitors.append(global) }
    }

    private func restartIdleTimer() {
        idleTimer?.invalidate()
        guard idleTimeout > 0 else { return }
        idleTimer = Timer.scheduledTimer(withTimeInterval: idleTimeout, repeats: false) { [weak self] _ in
            Task { @MainActor in
                guard let self, self.isShowing, self.selectionStart == nil else { return }
                self.handleCancel()
            }
        }
    }

    func handleSelectionStart(at point: CGPoint) {
        guard !windowMode else { handleMove(at: point); return }
        selectionStart = point
        idleTimer?.invalidate()
        // A release delivered to another app or display can bypass mouseUp.
        // Do not leave a frozen desktop with the idle timeout suspended.
        let monitor = Timer(timeInterval: 0.1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.isShowing, self.selectionStart != nil,
                      NSEvent.pressedMouseButtons & 1 == 0 else { return }
                self.handleSelectionEnd(at: NSEvent.mouseLocation)
            }
        }
        idleTimer = monitor
        RunLoop.main.add(monitor, forMode: .common)
        updateAll(current: point)
    }

    func handleSelectionDrag(to point: CGPoint) {
        if windowMode { handleMove(at: point); return }
        updateAll(current: point)
    }

    func handleSelectionEnd(at point: CGPoint) {
        if windowMode {
            finish(frames.first(where: { $0.contains(point) }))
            return
        }
        guard let start = selectionStart else {
            finish(nil)
            return
        }
        selectionStart = nil
        finish(Self.region(from: start, to: point))
    }

    static func region(from start: CGPoint, to point: CGPoint) -> CGRect? {
        let rect = CGRect(
            x: min(start.x, point.x), y: min(start.y, point.y),
            width: abs(point.x - start.x), height: abs(point.y - start.y)
        )
        return rect.width > 10 && rect.height > 10 ? rect : nil
    }

    func handleCancel() {
        selectionStart = nil
        finish(nil)
    }

    private func updateAll(current: CGPoint) {
        guard let start = selectionStart else { return }
        for window in childWindows {
            window.updateSelection(start: start, current: current)
        }
    }
}

@MainActor
final class SelectionOverlayWindow: NSPanel {
    private weak var coordinator: SelectionOverlayCoordinator?
    private var overlayView: SelectionOverlayView!

    init(screen: NSScreen, coordinator: SelectionOverlayCoordinator, frozenCapture: CompositeCapture) {
        self.coordinator = coordinator
        super.init(
            contentRect: screen.frame,
            styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered,
            defer: false
        )
        setFrame(screen.frame, display: false)
        level = NSWindow.Level(rawValue: Int(CGWindowLevelForKey(.overlayWindow)))
        backgroundColor = .black
        isOpaque = true
        hasShadow = false
        ignoresMouseEvents = false
        collectionBehavior = [.canJoinAllSpaces, .stationary, .fullScreenAuxiliary]
        // NSPanel with these flags receives mouse events immediately without
        // consuming the first click for app activation.
        worksWhenModal = true
        becomesKeyOnlyIfNeeded = false
        hidesOnDeactivate = false
        alphaValue = 1
        acceptsMouseMovedEvents = true
        animationBehavior = .none

        overlayView = SelectionOverlayView(
            screenFrame: screen.frame, coordinator: coordinator, frozenCapture: frozenCapture
        )
        contentView = overlayView
    }

    func updateSelection(start: CGPoint, current: CGPoint) {
        overlayView.updateSelection(start: start, current: current)
    }

    func clearSelection() {
        overlayView.clearSelection()
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { // Esc
            coordinator?.handleCancel()
        } else {
            super.keyDown(with: event)
        }
    }
}

@MainActor
final class SelectionOverlayView: NSView {
    private weak var coordinator: SelectionOverlayCoordinator?
    private let screenFrame: CGRect
    private var selectionStart: CGPoint?
    private var selectionCurrent: CGPoint?
    private var mousePosition: CGPoint?
    private let croppedScreenshot: NSImage?

    init(screenFrame: CGRect, coordinator: SelectionOverlayCoordinator, frozenCapture: CompositeCapture) {
        self.screenFrame = screenFrame
        self.coordinator = coordinator
        // Crop this screen's slice using the composite's OWN geometry —
        // recomputing from NSScreen.screens could disagree with the captured
        // display set during clamshell/hotplug transitions.
        self.croppedScreenshot = frozenCapture.crop(to: screenFrame)
        super.init(frame: CGRect(origin: .zero, size: screenFrame.size))
    }

    required init?(coder: NSCoder) {
        return nil
    }

    override func resetCursorRects() {
        super.resetCursorRects()
        addCursorRect(bounds, cursor: .crosshair)
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        trackingAreas.forEach(removeTrackingArea)
        addTrackingArea(NSTrackingArea(
            rect: bounds,
            options: [.activeAlways, .mouseMoved, .cursorUpdate],
            owner: self, userInfo: nil
        ))
    }

    override func cursorUpdate(with event: NSEvent) {
        guard coordinator?.isShowing == true else { return }
        NSCursor.crosshair.set()
    }

    private func toDesktopCoords(_ p: CGPoint) -> CGPoint {
        CGPoint(x: p.x + screenFrame.origin.x, y: p.y + screenFrame.origin.y)
    }

    private func toViewCoords(_ p: CGPoint) -> CGPoint {
        CGPoint(x: p.x - screenFrame.origin.x, y: p.y - screenFrame.origin.y)
    }

    override func mouseDown(with event: NSEvent) {
        let viewPoint = convert(event.locationInWindow, from: nil)
        mousePosition = viewPoint
        coordinator?.handleSelectionStart(at: toDesktopCoords(viewPoint))
    }

    override func mouseDragged(with event: NSEvent) {
        let viewPoint = convert(event.locationInWindow, from: nil)
        mousePosition = viewPoint
        coordinator?.handleSelectionDrag(to: toDesktopCoords(viewPoint))
    }

    override func rightMouseDown(with event: NSEvent) {
        coordinator?.handleCancel()
    }

    override func mouseMoved(with event: NSEvent) {
        coordinator?.handleMove(at: toDesktopCoords(convert(event.locationInWindow, from: nil)))
        mousePosition = convert(event.locationInWindow, from: nil)
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        let viewPoint = convert(event.locationInWindow, from: nil)
        coordinator?.handleSelectionEnd(at: toDesktopCoords(viewPoint))
    }

    func updateSelection(start: CGPoint, current: CGPoint) {
        selectionStart = toViewCoords(start)
        selectionCurrent = toViewCoords(current)
        needsDisplay = true
    }

    func clearSelection() {
        selectionStart = nil
        selectionCurrent = nil
        mousePosition = nil
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard let context = NSGraphicsContext.current?.cgContext else { return }

        if let frozen = croppedScreenshot {
            frozen.draw(in: bounds, from: NSRect(origin: .zero, size: frozen.size),
                        operation: .copy, fraction: 1.0)
        }

        if let start = selectionStart, let current = selectionCurrent {
            let selection = CGRect(
                x: min(start.x, current.x), y: min(start.y, current.y),
                width: abs(current.x - start.x), height: abs(current.y - start.y)
            ).intersection(bounds)

            // Dim everything OUTSIDE the selection. The frozen screenshot is
            // painted in this same layer, so punching the selection out with
            // a clear blend erased it and the window's transparency showed the
            // LIVE screen inside the rectangle — motion under a "frozen" pick.
            // Dark enough that the pick reads as a spotlight on the frozen frame.
            context.saveGState()
            context.setFillColor(NSColor.black.withAlphaComponent(0.65).cgColor)
            if selection.isEmpty {
                context.fill(bounds)
            } else {
                context.addRect(bounds)
                context.addRect(selection)
                context.clip(using: .evenOdd)
                context.fill(bounds)
            }
            context.restoreGState()

            guard !selection.isEmpty else { return }

            context.setStrokeColor(NSColor.white.cgColor)
            context.setLineWidth(1.5)
            context.stroke(selection.insetBy(dx: -1, dy: -1))

            drawDimensionLabel(for: selection, context: context)
        } else {
            context.setFillColor(NSColor.black.withAlphaComponent(0.15).cgColor)
            context.fill(bounds)

            if let mouse = mousePosition {
                context.saveGState()
                context.setStrokeColor(NSColor.white.withAlphaComponent(0.4).cgColor)
                context.setLineWidth(0.5)
                context.move(to: CGPoint(x: bounds.minX, y: mouse.y))
                context.addLine(to: CGPoint(x: bounds.maxX, y: mouse.y))
                context.strokePath()
                context.move(to: CGPoint(x: mouse.x, y: bounds.minY))
                context.addLine(to: CGPoint(x: mouse.x, y: bounds.maxY))
                context.strokePath()
                context.restoreGState()
            }
        }
    }

    private func drawDimensionLabel(for selection: CGRect, context: CGContext) {
        let text = "\(Int(selection.width)) × \(Int(selection.height))"
        // Avoid NSString's AppKit font substitution path: on macOS 26 it
        // can raise an uncaught nil-attribute exception in TAttributes::ApplyFont.
        // Core Text owns both the concrete font and the drawing attributes.
        let font = CTFontCreateWithName(NSFont.systemFont(ofSize: 12, weight: .medium).fontName as CFString, 12, nil)
        let attributes: [NSAttributedString.Key: Any] = [
            NSAttributedString.Key(kCTFontAttributeName as String): font,
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): CGColor(gray: 1, alpha: 1),
        ]
        let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: attributes))
        var ascent: CGFloat = 0, descent: CGFloat = 0
        let width = CTLineGetTypographicBounds(line, &ascent, &descent, nil)
        let textSize = CGSize(width: ceil(width), height: ceil(ascent + descent))
        let padding: CGFloat = 8
        let labelSize = CGSize(width: textSize.width + padding * 2, height: textSize.height + padding)

        var labelY = selection.minY - labelSize.height - 6
        if labelY < bounds.minY + 4 { labelY = selection.maxY + 6 }
        let labelRect = CGRect(
            x: selection.midX - labelSize.width / 2, y: labelY,
            width: labelSize.width, height: labelSize.height
        )

        NSColor.black.withAlphaComponent(0.75).setFill()
        NSBezierPath(roundedRect: labelRect, xRadius: 4, yRadius: 4).fill()
        context.saveGState()
        context.textMatrix = .identity
        context.textPosition = CGPoint(x: labelRect.minX + padding, y: labelRect.minY + padding / 2 + descent)
        CTLineDraw(line, context)
        context.restoreGState()
    }

    override var acceptsFirstResponder: Bool { true }
    // Nonactivating panels alone do not opt their content into first-click
    // delivery. The initial press must reach mouseDown to begin the drag,
    // including when this display's panel is not the key window.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }
}
