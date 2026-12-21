// The screenshot editor: markup, crop, hide, text and backdrops.
// Ported from the standalone capture app it was first built for.

import AppKit
import CoreImage
import CoreImage.CIFilterBuiltins
import SwiftUI
import Translation
@preconcurrency import Vision
import VisionKit

// MARK: - Stand-ins for the editor's original app

/// The editor's design tokens, on Brainz's UI font.
enum MM {
    enum Colors {
        private static func dynamic(_ name: String, light: NSColor, dark: NSColor) -> Color {
            Color(nsColor: NSColor(name: NSColor.Name(name)) { appearance in
                appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
            })
        }
        static let background = dynamic("brainz.editor.background",
            light: NSColor(white: 1.0, alpha: 1.0), dark: NSColor(white: 0.08, alpha: 1.0))
        static let surface = dynamic("brainz.editor.surface",
            light: NSColor(white: 0.975, alpha: 1.0), dark: NSColor(white: 0.12, alpha: 1.0))
        static let textPrimary = dynamic("brainz.editor.textPrimary",
            light: NSColor(red: 0.12, green: 0.12, blue: 0.15, alpha: 1), dark: NSColor(white: 0.96, alpha: 1))
        static let textSecondary = dynamic("brainz.editor.textSecondary",
            light: NSColor(red: 0.45, green: 0.45, blue: 0.50, alpha: 1), dark: NSColor(white: 1, alpha: 0.7))
        static let textTertiary = dynamic("brainz.editor.textTertiary",
            light: NSColor(white: 0.44, alpha: 1), dark: NSColor(white: 1, alpha: 0.65))
        static let border = dynamic("brainz.editor.border",
            light: NSColor(red: 0.90, green: 0.90, blue: 0.92, alpha: 1), dark: NSColor(white: 1, alpha: 0.12))
    }

    enum Fonts {
        enum GellixWeight: String {
            case light = "Light", regular = "Regular", medium = "Medium"
            case semiBold = "SemiBold", bold = "Bold"
            var swiftUI: Font.Weight {
                switch self {
                case .light: return .light
                case .regular: return .regular
                case .medium: return .medium
                case .semiBold, .bold: return .semibold
                }
            }
            var appKit: NSFont.Weight {
                switch self {
                case .light: return .light
                case .regular: return .regular
                case .medium: return .medium
                case .semiBold, .bold: return .semibold
                }
            }
        }
        static func gellix(_ size: CGFloat, _ weight: GellixWeight = .regular) -> Font {
            BrainzFont.font(size, weight.swiftUI)
        }
        static func native(_ size: CGFloat, _ weight: GellixWeight = .regular, italic: Bool = false) -> NSFont {
            if let family = BrainzFont.family,
               let font = NSFontManager.shared.font(withFamily: family,
                                                    traits: italic ? .italicFontMask : [],
                                                    weight: weight == .semiBold || weight == .bold ? 8 : 5,
                                                    size: size) {
                return font
            }
            return NSFont.systemFont(ofSize: size, weight: weight.appKit)
        }
        static var title: Font { gellix(20, .medium) }
        static var body: Font { gellix(15) }
        static var secondary: Font { gellix(13) }
        static var metadata: Font { gellix(11.5) }
        static var hint: Font { gellix(11) }
    }

    enum Layout {
        static let padding: CGFloat = 16
        static let paddingLarge: CGFloat = 20
        static let radius: CGFloat = 14
        static let radiusSmall: CGFloat = 8
        static let spacing: CGFloat = 12
    }

    enum Motion {
        static let gentle = Animation.easeInOut(duration: 0.25)
    }
}

enum MMIcon {
    case pointer, trash, copy, close, write

    var symbol: String {
        switch self {
        case .pointer: return "cursorarrow"
        case .trash: return "trash"
        case .copy: return "doc.on.doc"
        case .close: return "xmark"
        case .write: return "pencil"
        }
    }
}

struct IconView: View {
    let icon: MMIcon
    let size: CGFloat
    let color: Color
    var body: some View {
        Image(systemName: icon.symbol).font(.system(size: size - 1, weight: .medium)).foregroundStyle(color)
    }
}

extension View {
    /// A comfortable hit area with the pointing-hand cursor.
    func clickable(minSize: CGFloat = 24, enabled: Bool = true) -> some View {
        frame(minWidth: minSize, minHeight: minSize)
            .contentShape(Rectangle())
            .onHover { inside in
                guard enabled else { return }
                if inside { NSCursor.pointingHand.push() } else { NSCursor.pop() }
            }
    }
}

/// Copies the text picked out of the image.
struct SelectedTextToolbar: View {
    var text: () -> String?

    var body: some View {
        Button {
            if let selected = text() {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(selected, forType: .string)
            }
        } label: {
            Image(systemName: "doc.on.doc").font(MM.Fonts.secondary)
                .frame(width: 30, height: 28).clickable()
        }
        .buttonStyle(.plain).accessibilityLabel("Copy text")
        .padding(4).foregroundStyle(MM.Colors.textPrimary)
        .background(MM.Colors.surface, in: RoundedRectangle(cornerRadius: MM.Layout.radiusSmall))
        .overlay(RoundedRectangle(cornerRadius: MM.Layout.radiusSmall).strokeBorder(MM.Colors.border, lineWidth: 1))
    }
}

/// Brainz keeps no product analytics in the helper.
enum Analytics {
    static func track(_ name: String, _ properties: [String: Any] = [:]) {}
}

/// Problems surface as a short alert; successes need no notice here.
@MainActor
enum Toast {
    static func show(_ message: String, systemImage: String = "") {
        let alert = NSAlert()
        alert.messageText = message
        alert.runModal()
    }
}

enum OCRStore {
    static func isCapture(_ file: URL) -> Bool {
        let folder = file.deletingLastPathComponent()
        let root = folder.deletingLastPathComponent()
        guard file.lastPathComponent == Kind.screenshot.file,
              root.deletingLastPathComponent().standardizedFileURL.path == library.standardizedFileURL.path,
              (try? root.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink) == false,
              let id = UUID(uuidString: folder.lastPathComponent), folder.lastPathComponent == id.uuidString,
              let entry = try? load(root, id) else { return false }
        return entry.kind == .screenshot
    }

    static func schedule(_ file: URL) {
        TranscriptJob.spawn(["ocr-shot", file.path])
    }

    // The editor can save while a separate Vision process is still reading the original.
    // Serialize only the commit, never the expensive recognition pass.
    static func withLock(_ file: URL, _ action: (URL) throws -> Void) throws {
        let folder = file.deletingLastPathComponent()
        let descriptor = open(folder.appendingPathComponent("capture.json").path, O_RDONLY | O_NOFOLLOW)
        guard descriptor >= 0 else { throw CaptureError.missingCapture }
        defer { close(descriptor) }
        guard flock(descriptor, LOCK_EX) == 0 else { throw CaptureError.recordingBusy }
        try action(folder.appendingPathComponent("Text.md"))
    }

    static func replace(_ file: URL, with image: Data) throws {
        try withLock(file) { text in
            if files.fileExists(atPath: text.path) { try files.removeItem(at: text) }
            try image.write(to: file, options: .atomic)
        }
    }

    static func recognize(_ file: URL, image: Data, registered: Bool) throws {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .accurate
        do { try VNImageRequestHandler(data: image).perform([request]) } catch { return }
        let text = request.results?.compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n") ?? ""
        guard !text.isEmpty else { return }
        if registered {
            try commit(text, for: file, image: image)
        } else {
            try Data(text.utf8).write(to: file.deletingLastPathComponent().appendingPathComponent("Text.md"), options: .atomic)
        }
    }

    static func commit(_ text: String, for file: URL, image: Data) throws {
        try withLock(file) { destination in
            guard regular(file), try Data(contentsOf: file) == image else { return }
            try Data(text.utf8).write(to: destination, options: .atomic)
        }
    }
}

// MARK: - EditorModel.swift

// All annotation geometry lives in IMAGE coordinates (points, top-left origin)
// so the on-screen preview and the full-resolution export can never disagree.

enum Annotation: Identifiable, Equatable {
    case arrow(id: UUID, from: CGPoint, to: CGPoint)
    case box(id: UUID, rect: CGRect)
    case highlight(id: UUID, rect: CGRect)
    case text(id: UUID, string: String, origin: CGPoint)
    case pixelate(id: UUID, rect: CGRect)
    /// Overlaid photo; the NSImage lives in EditorModel.overlayImages[id].
    case image(id: UUID, rect: CGRect)
    case filledBox(id: UUID, rect: CGRect)
    case ellipse(id: UUID, rect: CGRect)
    case line(id: UUID, from: CGPoint, to: CGPoint)
    /// A numbered badge: 1, 2, 3… in the order they were placed.
    case counter(id: UUID, center: CGPoint, number: Int)
    /// Freehand stroke through the points, in image coordinates.
    case pen(id: UUID, points: [CGPoint])

    var id: UUID {
        switch self {
        case .arrow(let id, _, _), .box(let id, _), .highlight(let id, _),
             .text(let id, _, _), .pixelate(let id, _), .image(let id, _),
             .filledBox(let id, _), .ellipse(let id, _), .line(let id, _, _),
             .counter(let id, _, _), .pen(let id, _):
            return id
        }
    }

    var supportsColor: Bool {
        switch self {
        case .pixelate, .image: return false
        default: return true
        }
    }

    /// Rectangle-shaped annotations share their geometry handling.
    var rect: CGRect? {
        switch self {
        case .box(_, let r), .highlight(_, let r), .pixelate(_, let r), .image(_, let r), .filledBox(_, let r), .ellipse(_, let r): return r
        default: return nil
        }
    }

    func withRect(_ r: CGRect) -> Annotation {
        switch self {
        case .box(let id, _): return .box(id: id, rect: r)
        case .highlight(let id, _): return .highlight(id: id, rect: r)
        case .pixelate(let id, _): return .pixelate(id: id, rect: r)
        case .image(let id, _): return .image(id: id, rect: r)
        case .filledBox(let id, _): return .filledBox(id: id, rect: r)
        case .ellipse(let id, _): return .ellipse(id: id, rect: r)
        default: return self
        }
    }
}

enum BackdropStyle: String, CaseIterable, Identifiable {
    case none = "None"
    case dusk = "Dusk"
    case ocean = "Ocean"
    case meadow = "Meadow"
    case slate = "Slate"
    case custom = "Custom"

    var id: String { rawValue }

    var colors: [NSColor]? {
        switch self {
        case .none, .custom: return nil
        case .dusk: return [NSColor(red: 0.98, green: 0.62, blue: 0.42, alpha: 1),
                            NSColor(red: 0.58, green: 0.32, blue: 0.62, alpha: 1)]
        case .ocean: return [NSColor(red: 0.30, green: 0.62, blue: 0.94, alpha: 1),
                             NSColor(red: 0.12, green: 0.24, blue: 0.48, alpha: 1)]
        case .meadow: return [NSColor(red: 0.55, green: 0.85, blue: 0.60, alpha: 1),
                              NSColor(red: 0.13, green: 0.42, blue: 0.34, alpha: 1)]
        case .slate: return [NSColor(white: 0.28, alpha: 1), NSColor(white: 0.10, alpha: 1)]
        }
    }
}

@MainActor
final class EditorModel: ObservableObject {
    @Published var image: NSImage
    @Published var annotationColors: [UUID: NSColor] = [:]
    @Published var annotationFontSizes: [UUID: CGFloat] = [:]
    @Published private var preferredTextSize: CGFloat?
    @Published var annotations: [Annotation] = []
    @Published var backdrop: BackdropStyle = .none
    @Published var customBackdropColor: NSColor {
        didSet {
            guard persistPreferences, let color = customBackdropColor.usingColorSpace(.sRGB) else { return }
            preferences.set([Double(color.redComponent), Double(color.greenComponent), Double(color.blueComponent)], forKey: "screenshotCustomBackdropRGB")
        }
    }
    private let preferences: UserDefaults
    private let persistPreferences: Bool
    var backdropColors: [NSColor]? {
        backdrop == .custom ? [customBackdropColor, customBackdropColor] : backdrop.colors
    }
    @Published var isRemovingBackground = false
    @Published var backgroundRemoved = false
    @Published var backgroundRemovalError: String?
    private var backgroundRemovalUndo: (image: NSImage, backdrop: BackdropStyle)?
    /// Rounded-corner radius applied to the image itself (0 = square).
    @Published var cornerRadius: CGFloat = 0
    @Published var didCopyText = false
    /// OCR text lines with geometry — loaded on first use of the text tool.
    @Published var textObservations: [ImageAnalysis.TextObservation]?
    @Published var isLoadingText = false

    /// Lens-style in-place translation layer. Toggleable; baked into
    /// renders while shown. Cleared by crop/background removal (geometry
    /// no longer matches).
    @Published var translationPatches: [TranslationPatch] = []
    @Published var showTranslation = true

    /// Cached previews of pixelated regions, keyed by annotation id.
    @Published var pixelatePreviews: [UUID: NSImage] = [:]
    /// Backing images for .image annotations.
    @Published var overlayImages: [UUID: NSImage] = [:]

    static let highlightColor = NSColor(red: 1.0, green: 0.86, blue: 0.20, alpha: 0.4)

    let fileURL: URL
    private var imageHistory: [NSImage] = []

    /// Defaults for new annotations; existing annotations keep their own colors.
    @Published var annotationColor = NSColor(red: 1.0, green: 0.22, blue: 0.36, alpha: 1)
    @Published var highlightAnnotationColor = EditorModel.highlightColor
    /// Line weight for new strokes (arrow, line, box, ellipse, pen), image points.
    @Published var strokeWidth: CGFloat = 3
    var annotationStrokeWidths: [UUID: CGFloat] = [:]
    static let strokeWidths: [CGFloat] = [2, 3, 5, 8]
    func strokeWidth(for id: UUID) -> CGFloat { annotationStrokeWidths[id] ?? 3 }
    /// The badge radius, in image points; counters read at any zoom.
    var counterRadius: CGFloat { max(11, annotationFontSize * 0.8) }
    var nextCounterNumber: Int {
        annotations.compactMap { if case .counter(_, _, let n) = $0 { n } else { nil } }.max().map { $0 + 1 } ?? 1
    }

    /// Corner rounding on the image: the user's choice, or a minimum of 12
    /// whenever a backdrop is on (a hard-corner shot on a gradient looks wrong).
    var effectiveCornerRadius: CGFloat {
        backdrop == .none ? cornerRadius : max(cornerRadius, 12)
    }

    init(image: NSImage, fileURL: URL, preferences: UserDefaults = .standard, persistPreferences: Bool = true) {
        self.image = image
        self.fileURL = fileURL
        self.preferences = preferences
        self.persistPreferences = persistPreferences
        if let rgb = preferences.array(forKey: "screenshotCustomBackdropRGB") as? [Double], rgb.count == 3,
           rgb.allSatisfy({ $0.isFinite && (0...1).contains($0) }) {
            customBackdropColor = NSColor(srgbRed: rgb[0], green: rgb[1], blue: rgb[2], alpha: 1)
        } else { customBackdropColor = BackdropStyle.ocean.colors![0] }
    }

    var imageSize: CGSize { image.size }

    // MARK: Annotations

    /// Automatic starting size, in image points. Each text keeps its own size.
    var annotationFontSize: CGFloat { max(14, imageSize.width / 40) }

    static let textSizes: [CGFloat] = [12, 14, 18, 24, 32, 48, 64, 96, 128]

    func textSize(for id: UUID? = nil) -> CGFloat {
        if let id { return annotationFontSizes[id] ?? annotationFontSize }
        return preferredTextSize ?? annotationFontSize
    }

    func setTextSize(_ size: CGFloat, selected id: UUID?) {
        guard size.isFinite else { return }
        let size = min(256, max(8, size))
        preferredTextSize = size
        guard let annotation = annotations.first(where: { $0.id == id }),
              case .text = annotation else { return }
        annotationFontSizes[annotation.id] = size
    }

    func add(_ annotation: Annotation) {
        if case .text = annotation, annotationFontSizes[annotation.id] == nil {
            annotationFontSizes[annotation.id] = textSize()
        }
        if annotation.supportsColor, annotationColors[annotation.id] == nil {
            annotationColors[annotation.id] = color(for: annotation)
        }
        annotations.append(annotation)
        annotationStrokeWidths[annotation.id] = strokeWidth
        if case .pixelate(let id, let rect) = annotation {
            pixelatePreviews[id] = Self.pixelated(image, in: rect)
        }
    }

    func color(for annotation: Annotation) -> NSColor {
        if let color = annotationColors[annotation.id] { return color }
        if case .highlight = annotation { return highlightAnnotationColor }
        return annotationColor
    }

    func setAnnotationColor(_ color: NSColor, selected id: UUID?) {
        annotationColor = color
        highlightAnnotationColor = color.withAlphaComponent(Self.highlightColor.alphaComponent)
        guard let annotation = annotations.first(where: { $0.id == id }), annotation.supportsColor else { return }
        if case .highlight = annotation {
            annotationColors[annotation.id] = highlightAnnotationColor
        } else {
            annotationColors[annotation.id] = color
        }
    }

    func remove(_ id: UUID) {
        annotations.removeAll { $0.id == id }
        annotationColors[id] = nil
        annotationFontSizes[id] = nil
        annotationStrokeWidths[id] = nil
        pixelatePreviews[id] = nil
        overlayImages[id] = nil
    }

    /// Insert a photo as a movable overlay, centered, at ≤40% of image width.
    func addOverlayImage(_ overlay: NSImage) {
        let id = UUID()
        let maxWidth = imageSize.width * 0.4
        let scale = min(1, maxWidth / max(overlay.size.width, 1))
        let size = CGSize(width: overlay.size.width * scale, height: overlay.size.height * scale)
        let rect = CGRect(
            x: (imageSize.width - size.width) / 2,
            y: (imageSize.height - size.height) / 2,
            width: size.width, height: size.height
        )
        overlayImages[id] = overlay
        annotations.append(.image(id: id, rect: rect))
    }

    /// Crop the working image to `rect` (image coords, top-left origin).
    /// Annotations translate with the crop; ones left fully outside are dropped.
    func applyCrop(_ rect: CGRect) {
        translationPatches = []
        let target = rect.intersection(CGRect(origin: .zero, size: imageSize))
        guard target.width > 10, target.height > 10,
              let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil)
        else { return }
        let pixelScale = CGFloat(cgImage.width) / imageSize.width
        let pixelRect = CGRect(
            x: target.origin.x * pixelScale, y: target.origin.y * pixelScale,
            width: target.width * pixelScale, height: target.height * pixelScale
        ).intersection(CGRect(x: 0, y: 0, width: cgImage.width, height: cgImage.height))
        guard let cropped = cgImage.cropping(to: pixelRect) else { return }

        imageHistory.append(image)
        image = NSImage(cgImage: cropped, size: target.size)

        let delta = CGVector(dx: -target.origin.x, dy: -target.origin.y)
        let visible = CGRect(origin: .zero, size: target.size)
        for annotation in annotations {
            move(annotation.id, by: delta)
        }
        annotations.removeAll { !bounds(of: $0).intersects(visible) }
        for annotation in annotations {
            refreshPixelateIfNeeded(annotation.id)
        }
    }

    /// OCR the current image and put the recognized text on the clipboard.
    func copyRecognizedText() {
        let snapshot = image
        Task { @MainActor in
            let analysis = await ImageAnalysis.analyze(snapshot)
            guard !analysis.text.isEmpty else { return }
            let pasteboard = NSPasteboard.general
            pasteboard.clearContents()
            pasteboard.setString(analysis.text, forType: .string)
            didCopyText = true
            Analytics.track("editor_text_copied", ["chars": analysis.text.count])
            try? await Task.sleep(for: .seconds(2))
            didCopyText = false
        }
    }

    func undo() {
        if let last = annotations.last {
            remove(last.id)
        } else if let previous = imageHistory.popLast() {
            image = previous
            if let removal = backgroundRemovalUndo, removal.image === previous { backdrop = removal.backdrop; backgroundRemovalUndo = nil }
            backgroundRemoved = backgroundRemovalUndo != nil
        }
    }

    func loadTextObservations() {
        guard textObservations == nil, !isLoadingText else { return }
        isLoadingText = true
        let snapshot = image
        Task { @MainActor in
            textObservations = await ImageAnalysis.textObservations(snapshot)
            isLoadingText = false
        }
    }

    /// Copy the text of every observation intersecting `rect` (image coords).
    /// Returns how many lines were copied.
    @discardableResult
    func copyText(in rect: CGRect) -> Int {
        let hits = (textObservations ?? [])
            .filter { $0.rect(in: imageSize).intersects(rect) }
        guard !hits.isEmpty else { return 0 }
        let text = hits.map(\.text).joined(separator: "\n")
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
        Analytics.track("editor_text_copied", ["chars": text.count])
        didCopyText = true
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(2))
            didCopyText = false
        }
        return hits.count
    }

    // MARK: Hit-testing & moving (image coords)

    func bounds(of annotation: Annotation) -> CGRect {
        switch annotation {
        case .arrow(_, let from, let to):
            return CGRect(x: min(from.x, to.x), y: min(from.y, to.y),
                          width: abs(to.x - from.x), height: abs(to.y - from.y))
        case .box(_, let rect), .highlight(_, let rect), .pixelate(_, let rect), .image(_, let rect),
             .filledBox(_, let rect), .ellipse(_, let rect):
            return rect
        case .line(_, let from, let to):
            return CGRect(x: min(from.x, to.x), y: min(from.y, to.y),
                          width: abs(to.x - from.x), height: abs(to.y - from.y))
        case .counter(_, let center, _):
            return CGRect(x: center.x - counterRadius, y: center.y - counterRadius, width: counterRadius * 2, height: counterRadius * 2)
        case .pen(_, let points):
            guard let first = points.first else { return .zero }
            var r = CGRect(origin: first, size: .zero)
            for p in points { r = r.union(CGRect(origin: p, size: .zero)) }
            return r
        case .text(let id, let string, let origin):
            // Measured with AppKit metrics but DRAWN by SwiftUI — the two can
            // disagree, so the grab box is padded generously: full line height
            // plus width headroom. A text you can see is a text you can grab.
            let size = textSize(for: id)
            let font = MM.Fonts.native(size, .semiBold)
            let measured = (string as NSString).size(withAttributes: [.font: font])
            return CGRect(
                x: origin.x - 4,
                y: origin.y - 4,
                width: max(measured.width * 1.25, size * 2) + 8,
                height: max(measured.height, size * 1.4) + 8
            )
        }
    }

    /// Topmost annotation under the point, or nil. `tolerance` is in image
    /// points — callers derive it from VIEW pixels (÷ display scale) so grab
    /// targets feel the same size regardless of zoom. Rects (box, text,
    /// pixelate) hit anywhere inside their expanded bounds; arrows hit along
    /// the line. To draw INSIDE an existing box, start the drag outside it.
    func hitTest(_ point: CGPoint, tolerance: CGFloat, selected: UUID? = nil) -> UUID? {
        for annotation in annotations.reversed() {
            switch annotation {
            case .arrow(_, let from, let to), .line(_, let from, let to):
                if distance(from: point, toSegment: (from, to)) <= tolerance {
                    return annotation.id
                }
            case .pen(_, let points):
                if zip(points, points.dropFirst()).contains(where: { distance(from: point, toSegment: $0) <= tolerance }) {
                    return annotation.id
                }
            case .box, .highlight, .text, .pixelate, .image, .filledBox, .ellipse, .counter:
                if bounds(of: annotation).insetBy(dx: -tolerance, dy: -tolerance)
                    .contains(point) {
                    return annotation.id
                }
            }
        }
        return nil
    }

    /// Grab points on a selected annotation: eight around a rectangle, the
    /// two ends of an arrow. Text resizes through its font size, not handles.
    enum ResizeHandle: CaseIterable, Sendable {
        case topLeft, top, topRight, right, bottomRight, bottom, bottomLeft, left, arrowStart, arrowEnd
        var isCorner: Bool { [.topLeft, .topRight, .bottomRight, .bottomLeft].contains(self) }
        var isVertical: Bool { self == .top || self == .bottom }
        var isHorizontal: Bool { self == .left || self == .right }
    }

    func handles(for annotation: Annotation) -> [(handle: ResizeHandle, point: CGPoint)] {
        switch annotation {
        case .arrow(_, let from, let to), .line(_, let from, let to):
            return [(.arrowStart, from), (.arrowEnd, to)]
        case .box(_, let r), .highlight(_, let r), .pixelate(_, let r), .image(_, let r), .filledBox(_, let r), .ellipse(_, let r):
            return [(.topLeft, CGPoint(x: r.minX, y: r.minY)), (.top, CGPoint(x: r.midX, y: r.minY)),
                    (.topRight, CGPoint(x: r.maxX, y: r.minY)), (.right, CGPoint(x: r.maxX, y: r.midY)),
                    (.bottomRight, CGPoint(x: r.maxX, y: r.maxY)), (.bottom, CGPoint(x: r.midX, y: r.maxY)),
                    (.bottomLeft, CGPoint(x: r.minX, y: r.maxY)), (.left, CGPoint(x: r.minX, y: r.midY))]
        case .text, .counter, .pen:
            return []
        }
    }

    /// The handle under the point, if the point is within `tolerance`
    /// (image points) of one. Handles win over the body so a corner grab
    /// resizes instead of moving.
    func handle(at point: CGPoint, for id: UUID, tolerance: CGFloat) -> ResizeHandle? {
        guard let annotation = annotations.first(where: { $0.id == id }) else { return nil }
        return handles(for: annotation)
            .map { ($0.handle, hypot($0.point.x - point.x, $0.point.y - point.y)) }
            .filter { $0.1 <= tolerance }
            .min { $0.1 < $1.1 }?.0
    }

    /// Drag a handle to `point`. Rectangles keep at least 4 points a side and
    /// never flip inside out; arrows simply move that end.
    func resize(_ id: UUID, handle: ResizeHandle, to point: CGPoint) {
        guard let index = annotations.firstIndex(where: { $0.id == id }) else { return }
        func resized(_ r: CGRect) -> CGRect {
            var minX = r.minX, minY = r.minY, maxX = r.maxX, maxY = r.maxY
            let minSide: CGFloat = 4
            switch handle {
            case .topLeft: minX = min(point.x, maxX - minSide); minY = min(point.y, maxY - minSide)
            case .top: minY = min(point.y, maxY - minSide)
            case .topRight: maxX = max(point.x, minX + minSide); minY = min(point.y, maxY - minSide)
            case .right: maxX = max(point.x, minX + minSide)
            case .bottomRight: maxX = max(point.x, minX + minSide); maxY = max(point.y, minY + minSide)
            case .bottom: maxY = max(point.y, minY + minSide)
            case .bottomLeft: minX = min(point.x, maxX - minSide); maxY = max(point.y, minY + minSide)
            case .left: minX = min(point.x, maxX - minSide)
            case .arrowStart, .arrowEnd: break
            }
            return CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY)
        }
        switch annotations[index] {
        case .arrow(let id, let from, let to):
            if handle == .arrowStart { annotations[index] = .arrow(id: id, from: point, to: to) }
            if handle == .arrowEnd { annotations[index] = .arrow(id: id, from: from, to: point) }
        case .line(let id, let from, let to):
            if handle == .arrowStart { annotations[index] = .line(id: id, from: point, to: to) }
            if handle == .arrowEnd { annotations[index] = .line(id: id, from: from, to: point) }
        case .text, .counter, .pen: break
        default:
            if let r = annotations[index].rect { annotations[index] = annotations[index].withRect(resized(r)) }
        }
    }

    func move(_ id: UUID, by delta: CGVector) {
        guard let index = annotations.firstIndex(where: { $0.id == id }) else { return }
        switch annotations[index] {
        case .arrow(let id, let from, let to):
            annotations[index] = .arrow(
                id: id,
                from: CGPoint(x: from.x + delta.dx, y: from.y + delta.dy),
                to: CGPoint(x: to.x + delta.dx, y: to.y + delta.dy)
            )
        case .box(let id, let rect):
            annotations[index] = .box(id: id, rect: rect.offsetBy(dx: delta.dx, dy: delta.dy))
        case .highlight(let id, let rect):
            annotations[index] = .highlight(id: id, rect: rect.offsetBy(dx: delta.dx, dy: delta.dy))
        case .pixelate(let id, let rect):
            annotations[index] = .pixelate(id: id, rect: rect.offsetBy(dx: delta.dx, dy: delta.dy))
        case .image(let id, let rect):
            annotations[index] = .image(id: id, rect: rect.offsetBy(dx: delta.dx, dy: delta.dy))
        case .text(let id, let string, let origin):
            annotations[index] = .text(
                id: id, string: string,
                origin: CGPoint(x: origin.x + delta.dx, y: origin.y + delta.dy)
            )
        case .filledBox(let id, let rect):
            annotations[index] = .filledBox(id: id, rect: rect.offsetBy(dx: delta.dx, dy: delta.dy))
        case .ellipse(let id, let rect):
            annotations[index] = .ellipse(id: id, rect: rect.offsetBy(dx: delta.dx, dy: delta.dy))
        case .line(let id, let from, let to):
            annotations[index] = .line(id: id, from: CGPoint(x: from.x + delta.dx, y: from.y + delta.dy),
                                       to: CGPoint(x: to.x + delta.dx, y: to.y + delta.dy))
        case .counter(let id, let center, let number):
            annotations[index] = .counter(id: id, center: CGPoint(x: center.x + delta.dx, y: center.y + delta.dy), number: number)
        case .pen(let id, let points):
            annotations[index] = .pen(id: id, points: points.map { CGPoint(x: $0.x + delta.dx, y: $0.y + delta.dy) })
        }
    }

    /// Pixelation shows the pixels UNDER the region, so a moved region must
    /// re-sample. Called once on drag end, not per drag tick.
    func refreshPixelateIfNeeded(_ id: UUID) {
        guard case .pixelate(_, let rect)? = annotations.first(where: { $0.id == id }) else { return }
        pixelatePreviews[id] = Self.pixelated(image, in: rect)
    }

    private func distance(from p: CGPoint, toSegment segment: (CGPoint, CGPoint)) -> CGFloat {
        let (a, b) = segment
        let abX = b.x - a.x, abY = b.y - a.y
        let lengthSquared = abX * abX + abY * abY
        guard lengthSquared > 0 else { return hypot(p.x - a.x, p.y - a.y) }
        let t = max(0, min(1, ((p.x - a.x) * abX + (p.y - a.y) * abY) / lengthSquared))
        return hypot(p.x - (a.x + t * abX), p.y - (a.y + t * abY))
    }

    // MARK: Background removal (Vision subject mask → transparent background)

    func removeBackground() {
        guard !isRemovingBackground, !backgroundRemoved,
              let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return }
        isRemovingBackground = true; backgroundRemovalError = nil
        let original = image, size = image.size
        Task.detached(priority: .userInitiated) {
            let masked = BackgroundRemoval.remove(cgImage)
            await MainActor.run {
                self.isRemovingBackground = false
                guard self.image === original else { return }
                guard let masked else {
                    self.backgroundRemovalError = "Couldn't separate a background in this image. Try cropping around the subject or use an image with a clearer surrounding background."
                    return
                }
                self.backgroundRemovalUndo = (self.image, self.backdrop)
                self.imageHistory.append(self.image)
                self.translationPatches = []
                self.image = NSImage(cgImage: masked, size: size)
                self.backgroundRemoved = true
                self.backdrop = .none
                Analytics.track("editor_background_removed")
            }
        }
    }

    /// Bounding box of non-transparent pixels (scanned on a ≤256px alpha-only
    /// downsample, scaled back up), with a small margin.
    nonisolated private static func cropToOpaqueBounds(_ image: CGImage) -> CGImage? {
        let thumbWidth = min(256, image.width)
        let ratio = CGFloat(thumbWidth) / CGFloat(image.width)
        let thumbHeight = max(1, Int(CGFloat(image.height) * ratio))
        guard let context = CGContext(
            data: nil, width: thumbWidth, height: thumbHeight,
            bitsPerComponent: 8, bytesPerRow: thumbWidth,
            space: CGColorSpaceCreateDeviceGray(),
            bitmapInfo: CGImageAlphaInfo.alphaOnly.rawValue
        ) else { return image }
        context.draw(image, in: CGRect(x: 0, y: 0, width: thumbWidth, height: thumbHeight))
        guard let data = context.data else { return image }
        let bytes = data.bindMemory(to: UInt8.self, capacity: thumbWidth * thumbHeight)

        var minX = thumbWidth, minY = thumbHeight, maxX = -1, maxY = -1
        for y in 0..<thumbHeight {
            for x in 0..<thumbWidth where bytes[y * thumbWidth + x] > 16 {
                if x < minX { minX = x }
                if x > maxX { maxX = x }
                if y < minY { minY = y }
                if y > maxY { maxY = y }
            }
        }
        guard maxX >= minX, maxY >= minY else { return image }

        // Back to full-resolution pixels, with ~3% breathing room.
        let inv = 1 / ratio
        let margin = CGFloat(max(image.width, image.height)) * 0.03
        // Alpha-only context rows are top-down like CGImage — no flip needed.
        var rect = CGRect(
            x: CGFloat(minX) * inv - margin,
            y: CGFloat(minY) * inv - margin,
            width: CGFloat(maxX - minX + 1) * inv + margin * 2,
            height: CGFloat(maxY - minY + 1) * inv + margin * 2
        )
        rect = rect.intersection(CGRect(x: 0, y: 0, width: image.width, height: image.height))
        return image.cropping(to: rect) ?? image
    }

    // MARK: Pixelation

    nonisolated static func pixelated(_ image: NSImage, in rect: CGRect) -> NSImage? {
        guard let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return nil }
        let scale = CGFloat(cgImage.width) / image.size.width
        let pixelRect = CGRect(
            x: rect.origin.x * scale,
            y: rect.origin.y * scale,
            width: rect.width * scale,
            height: rect.height * scale
        ).intersection(CGRect(x: 0, y: 0, width: cgImage.width, height: cgImage.height))
        guard !pixelRect.isEmpty, let crop = cgImage.cropping(to: pixelRect) else { return nil }

        let input = CIImage(cgImage: crop)
        let filter = CIFilter.pixellate()
        filter.inputImage = input
        filter.scale = Float(max(8, pixelRect.width / 24))
        filter.center = CGPoint(x: input.extent.midX, y: input.extent.midY)
        guard let output = filter.outputImage?.cropped(to: input.extent),
              let cgOut = CIContext().createCGImage(output, from: output.extent)
        else { return nil }
        return NSImage(cgImage: cgOut, size: rect.size)
    }

    // MARK: Export — full-resolution render of image + annotations + backdrop

    func renderFinal() -> NSImage {
        guard let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else { return image }
        let pixelScale = CGFloat(cgImage.width) / image.size.width
        let contentSize = image.size

        // Backdrop adds breathing room: 6% padding, rounded image corners.
        let pad = backdrop == .none ? 0 : max(32, contentSize.width * 0.06)
        let canvasSize = CGSize(width: contentSize.width + pad * 2, height: contentSize.height + pad * 2)

        // A defined export color space keeps picked sRGB colors stable across
        // displays. Preserve the capture's pixel density rather than lockFocus's
        // current-screen backing scale.
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let ctx = CGContext(data: nil, width: Int(ceil(canvasSize.width * pixelScale)),
                                  height: Int(ceil(canvasSize.height * pixelScale)), bitsPerComponent: 8,
                                  bytesPerRow: 0, space: space,
                                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return image }
        ctx.scaleBy(x: pixelScale, y: pixelScale)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: false)
        defer { NSGraphicsContext.restoreGraphicsState() }

        if backdrop == .custom {
            customBackdropColor.setFill()
            NSRect(origin: .zero, size: canvasSize).fill()
        } else if let colors = backdropColors {
            let gradient = NSGradient(colors: colors)
            gradient?.draw(in: NSRect(origin: .zero, size: canvasSize), angle: -60)
        } else if effectiveCornerRadius > 0, !backgroundRemoved {
            // Rounded corners on a plain screenshot: black behind, not
            // transparency.
            NSColor.black.setFill()
            NSRect(origin: .zero, size: canvasSize).fill()
        }

        let imageRect = CGRect(x: pad, y: pad, width: contentSize.width, height: contentSize.height)
        let radius = effectiveCornerRadius
        if backdrop != .none || radius > 0 {
            ctx.saveGState()
            if backdrop != .none {
                ctx.setShadow(offset: CGSize(width: 0, height: -6), blur: 24,
                              color: NSColor.black.withAlphaComponent(0.35).cgColor)
            }
            let path = NSBezierPath(roundedRect: imageRect, xRadius: radius, yRadius: radius)
            path.addClip()
            image.draw(in: imageRect)
            ctx.restoreGState()
        } else {
            image.draw(in: imageRect)
        }

        if showTranslation {
            for patch in translationPatches {
                InPlaceTranslation.draw(patch, imageRect: imageRect,
                                        imageHeight: contentSize.height)
            }
        }

        // Annotations (image coords are top-left origin; this context is bottom-left).
        func flip(_ p: CGPoint) -> CGPoint {
            CGPoint(x: pad + p.x, y: pad + contentSize.height - p.y)
        }
        func flip(_ r: CGRect) -> CGRect {
            CGRect(x: pad + r.origin.x, y: pad + contentSize.height - r.maxY,
                   width: r.width, height: r.height)
        }

        for annotation in annotations {
            let color = color(for: annotation)
            let fontSize = textSize(for: annotation.id)
            switch annotation {
            case .pixelate(let id, let rect):
                pixelatePreviews[id]?.draw(in: flip(rect))

            case .highlight(_, let rect):
                ctx.saveGState()
                ctx.setBlendMode(.multiply)
                ctx.setFillColor(color.cgColor)
                ctx.fill(flip(rect))
                ctx.restoreGState()

            case .image(let id, let rect):
                overlayImages[id]?.draw(in: flip(rect))

            case .box(_, let rect):
                let width = strokeWidth(for: annotation.id)
                let path = NSBezierPath(roundedRect: flip(rect), xRadius: 3, yRadius: 3)
                path.lineWidth = width
                color.setStroke()
                path.stroke()

            case .filledBox(_, let rect):
                color.setFill()
                NSBezierPath(roundedRect: flip(rect), xRadius: 3, yRadius: 3).fill()

            case .ellipse(_, let rect):
                let path = NSBezierPath(ovalIn: flip(rect))
                path.lineWidth = strokeWidth(for: annotation.id)
                color.setStroke()
                path.stroke()

            case .line(_, let from, let to):
                let path = NSBezierPath()
                path.move(to: flip(from)); path.line(to: flip(to))
                path.lineWidth = strokeWidth(for: annotation.id); path.lineCapStyle = .round
                color.setStroke()
                path.stroke()

            case .pen(_, let points):
                guard let first = points.first else { break }
                let path = NSBezierPath()
                path.move(to: flip(first))
                for p in points.dropFirst() { path.line(to: flip(p)) }
                path.lineWidth = strokeWidth(for: annotation.id); path.lineCapStyle = .round; path.lineJoinStyle = .round
                color.setStroke()
                path.stroke()

            case .counter(_, let center, let number):
                let radius = counterRadius
                let c = flip(center)
                color.setFill()
                NSBezierPath(ovalIn: CGRect(x: c.x - radius, y: c.y - radius, width: radius * 2, height: radius * 2)).fill()
                let label = "\(number)" as NSString
                let attributes: [NSAttributedString.Key: Any] = [
                    .font: NSFont(name: "Gellix-SemiBold", size: radius * 1.2) ?? NSFont.boldSystemFont(ofSize: radius * 1.2),
                    .foregroundColor: NSColor.white,
                ]
                let size = label.size(withAttributes: attributes)
                label.draw(at: CGPoint(x: c.x - size.width / 2, y: c.y - size.height / 2), withAttributes: attributes)

            case .arrow(_, let from, let to):
                drawArrow(from: flip(from), to: flip(to), in: ctx, color: color, width: strokeWidth(for: annotation.id))

            case .text(_, let string, let origin):
                let attributes: [NSAttributedString.Key: Any] = [
                    .font: NSFont(name: "Gellix-SemiBold", size: fontSize)
                        ?? NSFont.boldSystemFont(ofSize: fontSize),
                    .foregroundColor: color,
                ]
                let flipped = flip(origin)
                (string as NSString).draw(
                    at: CGPoint(x: flipped.x, y: flipped.y - fontSize * 1.2),
                    withAttributes: attributes
                )
            }
        }

        guard let output = ctx.makeImage() else { return image }
        return NSImage(cgImage: output, size: canvasSize)
    }

    private func drawArrow(from: CGPoint, to: CGPoint, in ctx: CGContext, color: NSColor, width: CGFloat = 3) {
        ctx.saveGState()
        ctx.setStrokeColor(color.cgColor)
        ctx.setFillColor(color.cgColor)
        ctx.setLineWidth(width)
        ctx.setLineCap(.round)

        let angle = atan2(to.y - from.y, to.x - from.x)
        let headLength: CGFloat = 14 * max(1, width / 3)
        let lineEnd = CGPoint(
            x: to.x - cos(angle) * headLength * 0.6,
            y: to.y - sin(angle) * headLength * 0.6
        )
        ctx.move(to: from)
        ctx.addLine(to: lineEnd)
        ctx.strokePath()

        let tip = to
        let left = CGPoint(
            x: to.x - headLength * cos(angle - .pi / 7),
            y: to.y - headLength * sin(angle - .pi / 7)
        )
        let right = CGPoint(
            x: to.x - headLength * cos(angle + .pi / 7),
            y: to.y - headLength * sin(angle + .pi / 7)
        )
        ctx.move(to: tip)
        ctx.addLine(to: left)
        ctx.addLine(to: right)
        ctx.closePath()
        ctx.fillPath()
        ctx.restoreGState()
    }

    // MARK: Output

    func copyToClipboard() {
        let final = renderFinal()
        guard let tiff = final.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff),
              let png = rep.representation(using: .png, properties: [:]) else { return }
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setData(png, forType: .png)
    }

    /// Overwrites the original capture file with the edited render.
    @discardableResult
    func save() -> NSImage? {
        Analytics.track("editor_saved", [
            "annotations": annotations.count,
            "backdrop": backdrop.rawValue,
            "cutout": backgroundRemoved,
            "corner_radius": Int(cornerRadius),
        ])
        let final = renderFinal()
        guard let tiff = final.tiffRepresentation,
              let rep = NSBitmapImageRep(data: tiff),
              let png = rep.representation(using: .png, properties: [:]) else { return nil }
        do {
            if OCRStore.isCapture(fileURL) {
                try OCRStore.replace(fileURL, with: png)
                OCRStore.schedule(fileURL)
            } else {
                try png.write(to: fileURL, options: .atomic)
            }
        } catch {
            Toast.show("Couldn’t save your changes. Please retry saving.")
            return nil
        }
        copyToClipboard()
        return final
    }
}


// MARK: - EditorView.swift

struct CustomBackdropPicker: View {
    @ObservedObject var model: EditorModel
    var body: some View {
        VStack(alignment: .leading, spacing: MM.Layout.spacing) {
            ColorPicker("Background color", selection: Binding(
                get: { Color(nsColor: model.customBackdropColor) },
                set: { model.customBackdropColor = NSColor($0); model.backdrop = .custom }
            ), supportsOpacity: false).font(MM.Fonts.body).clickable()
            Text("Your color is saved for future screenshots.")
                .font(MM.Fonts.metadata).foregroundStyle(MM.Colors.textSecondary)
        }
    }
}

enum EditorTool: String, CaseIterable, Identifiable {
    case select, box, filledBox, ellipse, line, arrow, text, pixelate, highlight, counter, pen, crop, ocr
    var id: String { rawValue }

    /// SF Symbol name, or nil when the tool uses an MMIcon instead.
    var symbol: String? {
        switch self {
        case .select: return nil
        case .arrow: return "arrow.up.right"
        case .box: return "rectangle"
        case .filledBox: return "rectangle.fill"
        case .ellipse: return "circle"
        case .line: return "line.diagonal"
        case .highlight: return "highlighter"
        case .text: return "textformat"
        case .pixelate: return "eye.slash"
        case .counter: return "1.circle.fill"
        case .pen: return "scribble.variable"
        case .crop: return "crop"
        case .ocr: return "text.viewfinder"
        }
    }

    var mmIcon: MMIcon? {
        self == .select ? .pointer : nil
    }

    var help: String {
        switch self {
        case .select: return "Select — click and drag existing annotations"
        case .arrow: return "Arrow — drag to point at something"
        case .box: return "Rectangle — drag to frame something"
        case .filledBox: return "Filled rectangle — drag to cover something"
        case .ellipse: return "Ellipse — drag to circle something"
        case .line: return "Line — drag to draw a straight line"
        case .counter: return "Counter — click to drop a numbered badge"
        case .pen: return "Pen — draw freehand"
        case .highlight: return "Highlight — drag to mark something"
        case .text: return "Text — click to type"
        case .pixelate: return "Hide — drag to pixelate sensitive info"
        case .crop: return "Crop — drag to keep just that region"
        case .ocr: return "Select text — drag across the text in the image to copy it"
        }
    }
}

/// Keep every tool visible as the window narrows. The final item contains
/// the editing actions and stays together at the trailing edge of its row.
private struct EditorToolbarLayout: Layout {
    private let spacing = MM.Layout.spacing / 2

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let naturalWidth = sizes.reduce(0) { $0 + $1.width } + spacing * CGFloat(max(0, sizes.count - 1))
        let proposedWidth = proposal.width.flatMap { $0.isFinite ? $0 : nil } ?? naturalWidth
        let width = max(proposedWidth, sizes.map(\.width).max() ?? 0)
        let rows = rows(for: sizes, width: width)
        let height = rows.reduce(CGFloat.zero) { total, row in
            total + (row.map { sizes[$0].height }.max() ?? 0)
        } + spacing * CGFloat(max(0, rows.count - 1))
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        var y = bounds.minY
        for row in rows(for: sizes, width: bounds.width) {
            let height = row.map { sizes[$0].height }.max() ?? 0
            var x = bounds.minX
            for index in row {
                let size = sizes[index]
                if index == subviews.count - 1 { x = max(x, bounds.maxX - size.width) }
                subviews[index].place(at: CGPoint(x: x, y: y + (height - size.height) / 2),
                                      anchor: .topLeading, proposal: ProposedViewSize(size))
                x += size.width + spacing
            }
            y += height + spacing
        }
    }

    private func rows(for sizes: [CGSize], width: CGFloat) -> [[Int]] {
        var rows: [[Int]] = []
        var row: [Int] = []
        var used: CGFloat = 0
        for index in sizes.indices {
            let next = sizes[index].width + (row.isEmpty ? 0 : spacing)
            if !row.isEmpty, used + next > width {
                rows.append(row)
                row = []
                used = 0
            }
            used += sizes[index].width + (row.isEmpty ? 0 : spacing)
            row.append(index)
        }
        if !row.isEmpty { rows.append(row) }
        return rows
    }
}

struct EditorView: View {
    @ObservedObject var model: EditorModel
    @CaptureState private var tool: EditorTool = .box
    @CaptureState private var dragStart: CGPoint?
    @CaptureState private var dragCurrent: CGPoint?
    @CaptureState private var pendingText: (origin: CGPoint, id: UUID)?
    @CaptureState private var textDraft = ""
    @FocusState private var textFocused: Bool

    @CaptureState private var scanning = false
    @CaptureState private var showTranslate = false
    @CaptureState private var ocrForTranslate = ""
    private enum DragMode { case undecided, drawing, moving(UUID, last: CGPoint), resizing(UUID, EditorModel.ResizeHandle) }
    @CaptureState private var dragMode: DragMode = .undecided
    @CaptureState private var selectedAnnotation: UUID?

    /// Toolbar clusters that collapse to a single chip showing the current
    /// choice, and animate open into the full row when clicked. One state
    /// value — opening a group closes whichever other one was open.
    private enum ToolbarGroup { case draw, backdrop, color }
    @CaptureState private var expandedGroup: ToolbarGroup?
    @CaptureState private var showCustomBackdrop = false
    /// What the collapsed draw chip shows while a non-draw tool is active.
    @CaptureState private var lastDrawTool: EditorTool = .arrow
    private static let drawTools: [EditorTool] = [.box, .filledBox, .ellipse, .line, .arrow, .text, .highlight, .counter, .pen]
    @CaptureState private var penPoints: [CGPoint] = []

    var onDone: () -> Void = {}
    var onSaved: (NSImage, URL) -> Void = { _, _ in }

    var body: some View {
        VStack(spacing: 0) {
            toolbar
                .fixedSize(horizontal: false, vertical: true)
            canvas
                .contextMenu {
                    Button("Copy") { model.copyToClipboard() }
                }
                .padding(MM.Layout.paddingLarge)
                .overlay(alignment: .topTrailing) { translationPanel }
        }
        .background(MM.Colors.background)
        .onKeyPress(.escape) {
            if pendingText != nil { cancelText(); return .handled }
            return .ignored
        }
    }

    @ViewBuilder private var translationPanel: some View {
        if showTranslate, #available(macOS 15.0, *) {
            TranslatePanelView(
                sourceText: ocrForTranslate,
                image: model.image,
                provideObservations: { [weak model] in
                    guard let model else { return [] }
                    if let cached = model.textObservations { return cached }
                    return await ImageAnalysis.textObservations(model.image)
                },
                onApplyInPlace: { patches in
                    withAnimation(MM.Motion.gentle) {
                        model.translationPatches = patches
                        model.showTranslation = true
                        showTranslate = false
                    }
                }
            ) {
                withAnimation(MM.Motion.gentle) { showTranslate = false }
            }
            .padding(.top, MM.Layout.spacing / 2)
            .padding(.trailing, MM.Layout.padding)
            .transition(.opacity)
        }
    }

    /// The translated text drawn over the live preview, matching renderFinal.
    private func translationLayer(scale: CGFloat) -> some View {
        Canvas { context, _ in
            for patch in model.translationPatches {
                let rect = CGRect(x: patch.rect.minX * scale, y: patch.rect.minY * scale,
                                  width: patch.rect.width * scale, height: patch.rect.height * scale)
                let pad = rect.insetBy(dx: -3 * scale, dy: -2 * scale)
                context.fill(Path(roundedRect: pad, cornerRadius: 3 * scale),
                             with: .color(Color(nsColor: patch.background)))
                let text = Text(patch.text)
                    .font(.system(size: patch.fontSize * scale,
                                  weight: patch.bold ? .semibold : .regular))
                    .foregroundColor(Color(nsColor: patch.textColor))
                context.draw(context.resolve(text), in: rect)
            }
        }
    }

    // MARK: Toolbar

    private var toolbar: some View {
        EditorToolbarLayout {
            drawingTools
            appearanceTools
            editingActions
        }
        .padding(.horizontal, MM.Layout.padding)
        .padding(.vertical, MM.Layout.spacing / 2)
    }

    private var drawingTools: some View {
        HStack(spacing: MM.Layout.spacing / 2) {
            toolButton(.select)
            drawToolsGroup
            toolButton(.pixelate)
            toolButton(.crop)
            toolButton(.ocr)
            strokeWidthGroup
            textSizeGroup
        }
        .fixedSize()
    }

    private var appearanceTools: some View {
        HStack(spacing: MM.Layout.spacing / 2) {
            backdropGroup

            toolbarDivider

            Button {
                model.removeBackground()
            } label: {
                Group {
                    if model.isRemovingBackground {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: "person.and.background.dotted")
                            .font(.system(size: 13, weight: .medium))
                    }
                }
                .frame(width: 30, height: 26)
                    .clickable(minSize: 30)
            }
            .buttonStyle(.plain)
            .foregroundStyle(model.backgroundRemoved ? MM.Colors.textTertiary : MM.Colors.textSecondary)
            .disabled(model.isRemovingBackground || model.backgroundRemoved)
            .help("Remove background — make the surrounding area transparent")
            .alert("Background unchanged", isPresented: Binding(get: { model.backgroundRemovalError != nil }, set: { if !$0 { model.backgroundRemovalError = nil } })) {
                Button("OK") { model.backgroundRemovalError = nil }.clickable()
            } message: { Text(model.backgroundRemovalError ?? "") }

            Button {
                addPhoto()
            } label: {
                Image(systemName: "photo.badge.plus")
                    .font(.system(size: 13, weight: .medium))
                    .frame(width: 30, height: 26)
                    .clickable(minSize: 30)
            }
            .buttonStyle(.plain)
            .foregroundStyle(MM.Colors.textSecondary)
            .help("Photo — overlay an image from disk")

            if #available(macOS 15.0, *) {
                Button {
                    if showTranslate {
                        showTranslate = false
                    } else {
                        Task { @MainActor in
                            ocrForTranslate = await ImageAnalysis.analyze(model.image).text
                            withAnimation(MM.Motion.gentle) { showTranslate = true }
                        }
                    }
                } label: {
                    Image(systemName: "translate")
                        .font(.system(size: 13, weight: .medium))
                        .frame(width: 30, height: 26)
                        .clickable(minSize: 30)
                }
                .buttonStyle(.plain)
                .foregroundStyle(showTranslate ? MM.Colors.textPrimary : MM.Colors.textSecondary)
                .help("Translate — recognize the image's text and translate it on-device")
            }

            Button {
                withAnimation(MM.Motion.gentle) {
                    model.cornerRadius = model.cornerRadius == 0 ? 12 : (model.cornerRadius == 12 ? 24 : 0)
                }
            } label: {
                Image(systemName: "rectangle.roundedtop")
                    .font(.system(size: 13, weight: .medium))
                    .frame(width: 30, height: 26)
                    .background(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .fill(model.cornerRadius > 0 ? MM.Colors.surface : .clear)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 6, style: .continuous)
                            .strokeBorder(model.cornerRadius > 0 ? MM.Colors.border : .clear, lineWidth: 1)
                    )
                    .overlay(alignment: .bottomTrailing) {
                        if model.cornerRadius > 0 {
                            Text("\(Int(model.cornerRadius))")
                                .font(MM.Fonts.metadata)
                                .foregroundStyle(MM.Colors.textTertiary)
                                .offset(x: -2, y: -1)
                        }
                    }
            }
            .buttonStyle(.plain)
            .foregroundStyle(model.cornerRadius == 0 ? MM.Colors.textSecondary : MM.Colors.textPrimary)
            .help("Corners — round the image corners (cycles 0 / 12 / 24)")

            if !model.translationPatches.isEmpty {
                Button {
                    model.showTranslation.toggle()
                } label: {
                    Text(model.showTranslation ? "Translated" : "Original")
                        .font(MM.Fonts.hint)
                        .foregroundStyle(model.showTranslation
                                         ? MM.Colors.background : MM.Colors.textPrimary)
                        .padding(.horizontal, 10)
                        .frame(height: 22)
                        .background(Capsule().fill(model.showTranslation
                                                   ? MM.Colors.textPrimary : MM.Colors.surface))
                        .overlay(Capsule().strokeBorder(
                            model.showTranslation ? Color.clear : MM.Colors.border, lineWidth: 1))
                        .fixedSize()
                        .clickable(minSize: 22)
                }
                .buttonStyle(.plain)
                .help("Toggle the in-place translation layer")
            }

            colorGroup
        }
        .fixedSize()
    }

    private var editingActions: some View {
        HStack(spacing: MM.Layout.spacing / 2) {
            if model.didCopyText {
                Text("Copied")
                    .font(MM.Fonts.hint)
                    .foregroundStyle(.green)
                    .transition(.opacity)
            }
            if selectedAnnotation != nil {
                Button {
                    if let id = selectedAnnotation {
                        model.remove(id)
                        selectedAnnotation = nil
                    }
                } label: {
                    IconView(icon: .trash, size: 14, color: MM.Colors.textSecondary)
                        .frame(width: 30, height: 26)
                        .clickable(minSize: 30)
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.delete, modifiers: [])
                .help("Delete selected annotation (⌫)")
            }

            Button {
                model.undo()
            } label: {
                Image(systemName: "arrow.uturn.backward")
                    .font(.system(size: 13, weight: .medium))
                    .frame(width: 30, height: 26)
                    .clickable(minSize: 30)
            }
            .buttonStyle(.plain)
            .foregroundStyle(MM.Colors.textSecondary)
            .keyboardShortcut("z", modifiers: .command)
            .help("Undo (⌘Z)")

            Button {
                model.copyToClipboard()
            } label: {
                IconView(icon: .copy, size: 14, color: MM.Colors.textSecondary)
                    .frame(width: 30, height: 26)
                    .clickable(minSize: 30)
            }
            .buttonStyle(.plain)
            .keyboardShortcut("c", modifiers: [.command, .shift])
            .help("Copy image (⇧⌘C)")

            Button {
                if let image = model.save() { onSaved(image, model.fileURL) }
                onDone()
            } label: {
                Text("Save")
                    .font(MM.Fonts.secondary)
                    .foregroundStyle(MM.Colors.background)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 5)
                    .fixedSize()
                    .background(Capsule().fill(MM.Colors.textPrimary))
                    .clickable(minSize: 28)
            }
            .buttonStyle(.plain)
            .keyboardShortcut("s", modifiers: .command)
            .help("Save (⌘S)")
        }
        .fixedSize()
    }

    private var toolbarDivider: some View {
        Rectangle().fill(MM.Colors.border)
            .frame(width: 1, height: 18)
            .padding(.horizontal, MM.Layout.spacing / 2)
    }

    // MARK: Collapsible toolbar groups

    /// Open a group's row (closing any other). A pending text entry commits
    /// first so its caret doesn't keep blinking behind the expanded row.
    private func expand(_ group: ToolbarGroup) {
        commitText()
        withAnimation(MM.Motion.gentle) { expandedGroup = group }
    }

    /// The collapsed face of a group: current choice + a chevron.
    private func groupChip(help: String, isActive: Bool = false,
                           action: @escaping () -> Void,
                           @ViewBuilder label: () -> some View) -> some View {
        Button(action: action) {
            HStack(spacing: 3) {
                label()
                Image(systemName: "chevron.down")
                    .font(.system(size: 7, weight: .bold))
                    .foregroundStyle(MM.Colors.textTertiary)
            }
            .padding(.horizontal, 6)
            .frame(height: 26)
            .background(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .fill(isActive ? MM.Colors.surface : .clear)
            )
            .overlay(
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .strokeBorder(isActive ? MM.Colors.border : .clear, lineWidth: 1)
            )
            .clickable(minSize: 30)
        }
        .buttonStyle(.plain)
        .help(help)
    }

    /// Every drawing tool, always visible: one click to any of them.
    @ViewBuilder private var drawToolsGroup: some View {
        ForEach(Self.drawTools) { t in toolButton(t) }
    }

    /// Line weight for new strokes, as a small menu next to the color.
    private var strokeWidthGroup: some View {
        Menu {
            ForEach(EditorModel.strokeWidths, id: \.self) { width in
                Button {
                    model.strokeWidth = width
                    if let id = selectedAnnotation { model.annotationStrokeWidths[id] = width }
                } label: {
                    Label(Self.strokeName(width), systemImage: model.strokeWidth == width ? "checkmark" : "")
                }
            }
        } label: {
            HStack(spacing: 4) {
                Capsule().fill(MM.Colors.textPrimary).frame(width: 16, height: max(1.5, min(6, model.strokeWidth * 0.8)))
                Image(systemName: "chevron.down").font(.system(size: 7, weight: .bold)).foregroundStyle(MM.Colors.textTertiary)
            }
            .padding(.horizontal, 6).frame(height: 26).clickable(minSize: 30)
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .help("Line width — \(Self.strokeName(model.strokeWidth))")
        .accessibilityLabel("Line width")
    }

    private var selectedTextID: UUID? {
        guard pendingText == nil,
              let annotation = model.annotations.first(where: { $0.id == selectedAnnotation }),
              case .text = annotation else { return nil }
        return annotation.id
    }

    private var textSizeGroup: some View {
        let size = model.textSize(for: selectedTextID)
        return Menu {
            ForEach(EditorModel.textSizes, id: \.self) { value in
                Button {
                    model.setTextSize(value, selected: selectedTextID)
                    if pendingText != nil { textFocused = true }
                } label: {
                    Label("\(Int(value)) pt", systemImage: size == value ? "checkmark" : "")
                }
            }
        } label: {
            Text("\(Int(size.rounded())) pt")
                .font(MM.Fonts.secondary)
                .foregroundStyle(MM.Colors.textPrimary)
                .padding(.horizontal, MM.Layout.spacing / 2)
                .clickable()
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help("Text size — applies to selected text and new text")
        .accessibilityLabel("Text size")
        .accessibilityValue("\(Int(size.rounded())) points")
    }

    private static func strokeName(_ width: CGFloat) -> String {
        switch width { case 2: "Thin"; case 3: "Regular"; case 5: "Bold"; default: "Heavy" }
    }

    /// Backdrop chips collapse to the current backdrop's swatch.
    @ViewBuilder private var backdropGroup: some View {
        if expandedGroup == .backdrop {
            ForEach(BackdropStyle.allCases.filter { $0 != .custom }) { style in
                backdropChip(style)
                    .transition(.scale(scale: 0.5).combined(with: .opacity))
            }
            Button { model.backdrop = .custom; showCustomBackdrop = true } label: {
                backdropSwatch(.custom)
                    .overlay(Image(systemName: "plus").font(MM.Fonts.metadata).foregroundStyle(MM.Colors.textPrimary))
                    .overlay(Circle().strokeBorder(model.backdrop == .custom ? MM.Colors.textPrimary : .clear, lineWidth: 1.5).padding(-3))
                    .clickable(minSize: 24)
            }.buttonStyle(.plain).accessibilityLabel("Custom background color").help("Custom background color — saved for next time")
                .popover(isPresented: $showCustomBackdrop) {
                    CustomBackdropPicker(model: model).padding(MM.Layout.padding)
                }
        } else {
            groupChip(help: "Backdrop — click to choose",
                      action: { expand(.backdrop) }) {
                backdropSwatch(model.backdrop)
            }
        }
    }

    private var activeAnnotationColor: NSColor {
        if let annotation = model.annotations.first(where: { $0.id == selectedAnnotation }), annotation.supportsColor {
            return model.color(for: annotation)
        }
        return tool == .highlight ? model.highlightAnnotationColor : model.annotationColor
    }

    /// Show the selected object's color, or the default for the next drawing.
    @ViewBuilder private var colorGroup: some View {
        if expandedGroup == .color {
            HStack(spacing: 6) {
                ForEach(annotationColors.indices, id: \.self) { index in
                    let color = annotationColors[index]
                    Button {
                        withAnimation(MM.Motion.gentle) {
                            model.setAnnotationColor(color, selected: selectedAnnotation)
                            expandedGroup = nil
                        }
                    } label: {
                        colorSwatch(color)
                            .overlay(Circle().strokeBorder(MM.Colors.textPrimary, lineWidth: 2)
                                .opacity(activeAnnotationColor.withAlphaComponent(1).isEqual(color) ? 1 : 0))
                            .clickable(minSize: 26)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Annotation color: \(["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "White"][index])")
                }
            }
            .transition(.scale(scale: 0.5).combined(with: .opacity))
            .help("Annotation color")
        } else {
            groupChip(help: "Annotation color — click to choose",
                      action: { expand(.color) }) {
                colorSwatch(activeAnnotationColor)
            }
        }
    }

    private func colorSwatch(_ color: NSColor) -> some View {
        Circle()
            .fill(Color(nsColor: color))
            .frame(width: 16, height: 16)
            .overlay(Circle().strokeBorder(.white.opacity(0.8), lineWidth: 1))
    }

    private func toolButton(_ t: EditorTool) -> some View {
        Button {
            // A half-typed text label must not keep its caret blinking under
            // another tool: commit it (or drop it if empty) on any switch.
            commitText()
            withAnimation(MM.Motion.gentle) {
                tool = t
                if Self.drawTools.contains(t) { lastDrawTool = t }
                // Choosing anything closes whichever dropdown row was open.
                expandedGroup = nil
            }
            if t == .ocr {
                scanning = true
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(750))
                    withAnimation(MM.Motion.gentle) { scanning = false }
                }
            }
        } label: {
            Group {
                if let mm = t.mmIcon {
                    IconView(icon: mm, size: 14,
                             color: tool == t ? MM.Colors.textPrimary : MM.Colors.textSecondary)
                } else {
                    Image(systemName: t.symbol ?? "questionmark")
                        .font(.system(size: 13, weight: .medium))
                }
            }
            .frame(width: 30, height: 26)
                .background(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(tool == t ? MM.Colors.surface : .clear)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(tool == t ? MM.Colors.border : .clear, lineWidth: 1)
                )
                .clickable(minSize: 30)
        }
        .buttonStyle(.plain)
        .foregroundStyle(tool == t ? MM.Colors.textPrimary : MM.Colors.textSecondary)
        .help(t.help)
    }

    /// The chip's visual alone — shared by the picker row and the collapsed
    /// group chip.
    private func backdropSwatch(_ style: BackdropStyle) -> some View {
        Group {
            if let colors = style == .custom ? [model.customBackdropColor, model.customBackdropColor] : style.colors {
                Circle().fill(
                    LinearGradient(
                        colors: colors.map { Color(nsColor: $0) },
                        startPoint: .topLeading, endPoint: .bottomTrailing
                    )
                )
            } else {
                Circle()
                    .strokeBorder(MM.Colors.border, lineWidth: 1)
                    .overlay(
                        Rectangle()
                            .fill(MM.Colors.textTertiary)
                            .frame(width: 12, height: 1)
                            .rotationEffect(.degrees(-45))
                    )
            }
        }
        .frame(width: 16, height: 16)
    }

    private func backdropChip(_ style: BackdropStyle) -> some View {
        Button {
            withAnimation(MM.Motion.gentle) {
                model.backdrop = style
                expandedGroup = nil
            }
        } label: {
            backdropSwatch(style)
            .overlay(
                Circle().strokeBorder(
                    model.backdrop == style ? MM.Colors.textPrimary : .clear, lineWidth: 1.5
                )
                .padding(-3)
            )
            // The None chip is a hollow ring — without an explicit hit shape
            // its transparent center ignores clicks entirely.
            .clickable(minSize: 24)
        }
        .buttonStyle(.plain)
        .help(style == .none ? "No backdrop" : "\(style.rawValue) backdrop")
    }

    // MARK: Canvas

    private var canvas: some View {
        GeometryReader { geo in
            let scale = fitScale(in: geo.size)
            let displaySize = CGSize(
                width: model.imageSize.width * scale,
                height: model.imageSize.height * scale
            )

            ZStack(alignment: .topLeading) {
                // Sized to the image (+ padding) — a bare shape is greedy and
                // would swallow the whole window, stranding small cutouts in
                // the top-left corner.
                backdropPreview
                    .frame(
                        width: displaySize.width + (model.backdrop == .none ? 0 : 48),
                        height: displaySize.height + (model.backdrop == .none ? 0 : 48)
                    )

                // Transparency indicator: a cut-out with no backdrop shows
                // the classic checkerboard, so "cleared" is visibly cleared.
                if model.backdrop == .none, model.backgroundRemoved {
                    Checkerboard()
                        .frame(width: displaySize.width, height: displaySize.height)
                        .opacity(0.5)
                } else if model.backdrop == .none, model.cornerRadius > 0 {
                    Color.black
                        .frame(width: displaySize.width, height: displaySize.height)
                }

                Image(nsImage: model.image)
                    .resizable()
                    .interpolation(.high)
                    .frame(width: displaySize.width, height: displaySize.height)
                    .clipShape(RoundedRectangle(
                        cornerRadius: model.effectiveCornerRadius * scale, style: .continuous))
                    .shadow(color: model.backdrop == .none ? .clear : .black.opacity(0.3),
                            radius: 12, y: 4)
                    .padding(model.backdrop == .none ? 0 : 24)

                if model.showTranslation, !model.translationPatches.isEmpty {
                    translationLayer(scale: scale)
                        .frame(width: displaySize.width, height: displaySize.height)
                        .allowsHitTesting(false)
                        .padding(model.backdrop == .none ? 0 : 24)
                }

                annotationLayer(scale: scale)
                    .padding(model.backdrop == .none ? 0 : 24)

                Color.clear
                    .frame(width: displaySize.width, height: displaySize.height)
                    .contentShape(Rectangle())
                    .gesture(canvasGesture(scale: scale),
                             including: tool == .ocr ? .subviews : .all)
                    .onContinuousHover { phase in
                        switch phase {
                        case .active(let location):
                            let point = CGPoint(x: location.x / scale, y: location.y / scale)
                            if let selected = selectedAnnotation,
                               let handle = model.handle(at: point, for: selected, tolerance: 8 / scale) {
                                Self.resizeCursor(for: handle).set()
                            } else if tool == .select || model.hitTest(
                                point, tolerance: 10 / scale, selected: selectedAnnotation) != nil {
                                if model.hitTest(point, tolerance: 10 / scale,
                                                 selected: selectedAnnotation) != nil {
                                    NSCursor.openHand.set()
                                } else {
                                    NSCursor.arrow.set()
                                }
                            } else {
                                NSCursor.crosshair.set()
                            }
                        case .ended:
                            NSCursor.arrow.set()
                        }
                    }
                    .padding(model.backdrop == .none ? 0 : 24)

                if tool == .ocr {
                    LiveTextView(image: model.image)
                        .frame(width: displaySize.width, height: displaySize.height)
                        .clipShape(RoundedRectangle(
                            cornerRadius: model.backdrop == .none ? 0 : 8, style: .continuous))
                        .padding(model.backdrop == .none ? 0 : 24)
                        .overlay {
                            if scanning {
                                ScanSweep()
                                    .frame(width: displaySize.width, height: displaySize.height)
                                    .padding(model.backdrop == .none ? 0 : 24)
                                    .allowsHitTesting(false)
                            }
                        }
                        .transition(.opacity)
                }

                if let pending = pendingText {
                    TextField("", text: $textDraft)
                        .textFieldStyle(.plain)
                        .font(MM.Fonts.gellix(model.textSize() * scale, .semiBold))
                        .foregroundStyle(Color(nsColor: model.annotationColor))
                        .focused($textFocused)
                        .frame(width: 240)
                        .offset(
                            x: pending.origin.x * scale + (model.backdrop == .none ? 0 : 24),
                            y: pending.origin.y * scale + (model.backdrop == .none ? 0 : 24)
                        )
                        .onSubmit(commitText)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
        }
        // The window already has a minimum size. Let the canvas use the
        // remaining height instead of pushing wrapped controls out of view.
    }

    private var backdropPreview: some View {
        Group {
            if let colors = model.backdropColors {
                RoundedRectangle(cornerRadius: MM.Layout.radiusSmall, style: .continuous)
                    .fill(LinearGradient(
                        colors: colors.map { Color(nsColor: $0) },
                        startPoint: .topLeading, endPoint: .bottomTrailing
                    ))
            }
        }
    }

    private func annotationLayer(scale: CGFloat) -> some View {
        Canvas { context, _ in
            for annotation in model.annotations {
                draw(annotation, in: &context, scale: scale, color: Color(nsColor: model.color(for: annotation)))
            }
            // Selection halo — a quiet dashed outline you can grab — and the
            // handles that resize it. The body still drags; the handles win
            // only where they sit.
            if let selected = model.annotations.first(where: { $0.id == selectedAnnotation }) {
                let b = model.bounds(of: selected)
                let scaled = CGRect(x: b.origin.x * scale - 5, y: b.origin.y * scale - 5,
                                    width: b.width * scale + 10, height: b.height * scale + 10)
                context.stroke(
                    Path(roundedRect: scaled, cornerRadius: 4),
                    with: .color(.gray.opacity(0.7)),
                    style: .init(lineWidth: 1, dash: [4, 3])
                )
                for handle in model.handles(for: selected) {
                    let center = CGPoint(x: handle.point.x * scale, y: handle.point.y * scale)
                    let knob = Path(ellipseIn: CGRect(x: center.x - 4.5, y: center.y - 4.5, width: 9, height: 9))
                    context.fill(knob, with: .color(.white))
                    context.stroke(knob, with: .color(.gray.opacity(0.9)), style: .init(lineWidth: 1))
                }
            }
            // Live preview of the in-flight drag
            if case .drawing = dragMode, let start = dragStart, let current = dragCurrent {
                if tool == .crop {
                    // Dashed keep-region with everything else dimmed.
                    let r = rect(from: start, to: current)
                    let scaled = CGRect(x: r.origin.x * scale, y: r.origin.y * scale,
                                        width: r.width * scale, height: r.height * scale)
                    var dim = Path(CGRect(origin: .zero, size: CGSize(
                        width: model.imageSize.width * scale,
                        height: model.imageSize.height * scale)))
                    dim.addRect(scaled)
                    context.fill(dim, with: .color(.black.opacity(0.35)), style: .init(eoFill: true))
                    context.stroke(Path(scaled), with: .color(.white),
                                   style: .init(lineWidth: 1.5, dash: [6, 4]))
                } else if tool != .select && tool != .ocr && tool != .text {
                    let preview = previewAnnotation(from: start, to: current)
                    draw(preview, in: &context, scale: scale, color: Color(nsColor: model.color(for: preview)).opacity(0.85))
                }
            }
        }
        .allowsHitTesting(false)
        .frame(
            width: model.imageSize.width * scale,
            height: model.imageSize.height * scale
        )
    }

    private var annotationColors: [NSColor] {
        [
            NSColor(red: 1.0, green: 0.22, blue: 0.36, alpha: 1),
            .systemOrange, .systemYellow, .systemGreen, .systemBlue, .systemPurple, .white,
        ]
    }

    private func draw(_ annotation: Annotation, in context: inout GraphicsContext,
                      scale: CGFloat, color: Color) {
        switch annotation {
        case .arrow(_, let from, let to):
            let f = CGPoint(x: from.x * scale, y: from.y * scale)
            let t = CGPoint(x: to.x * scale, y: to.y * scale)
            var line = Path()
            let angle = atan2(t.y - f.y, t.x - f.x)
            let head: CGFloat = 12
            line.move(to: f)
            line.addLine(to: CGPoint(x: t.x - cos(angle) * head * 0.6,
                                     y: t.y - sin(angle) * head * 0.6))
            context.stroke(line, with: .color(color), style: .init(lineWidth: 3, lineCap: .round))
            var headPath = Path()
            headPath.move(to: t)
            headPath.addLine(to: CGPoint(x: t.x - head * cos(angle - .pi / 7),
                                         y: t.y - head * sin(angle - .pi / 7)))
            headPath.addLine(to: CGPoint(x: t.x - head * cos(angle + .pi / 7),
                                         y: t.y - head * sin(angle + .pi / 7)))
            headPath.closeSubpath()
            context.fill(headPath, with: .color(color))

        case .box(_, let rect):
            let scaled = CGRect(x: rect.origin.x * scale, y: rect.origin.y * scale,
                                width: rect.width * scale, height: rect.height * scale)
            context.stroke(
                Path(roundedRect: scaled, cornerRadius: 3),
                with: .color(color), style: .init(lineWidth: model.strokeWidth(for: annotation.id) * scale)
            )

        case .filledBox(_, let rect):
            let scaled = CGRect(x: rect.origin.x * scale, y: rect.origin.y * scale,
                                width: rect.width * scale, height: rect.height * scale)
            context.fill(Path(roundedRect: scaled, cornerRadius: 3), with: .color(color))

        case .ellipse(_, let rect):
            let scaled = CGRect(x: rect.origin.x * scale, y: rect.origin.y * scale,
                                width: rect.width * scale, height: rect.height * scale)
            context.stroke(Path(ellipseIn: scaled), with: .color(color),
                           style: .init(lineWidth: model.strokeWidth(for: annotation.id) * scale))

        case .line(_, let from, let to):
            var path = Path()
            path.move(to: CGPoint(x: from.x * scale, y: from.y * scale))
            path.addLine(to: CGPoint(x: to.x * scale, y: to.y * scale))
            context.stroke(path, with: .color(color),
                           style: .init(lineWidth: model.strokeWidth(for: annotation.id) * scale, lineCap: .round))

        case .pen(_, let points):
            guard let first = points.first else { break }
            var path = Path()
            path.move(to: CGPoint(x: first.x * scale, y: first.y * scale))
            for p in points.dropFirst() { path.addLine(to: CGPoint(x: p.x * scale, y: p.y * scale)) }
            context.stroke(path, with: .color(color),
                           style: .init(lineWidth: model.strokeWidth(for: annotation.id) * scale, lineCap: .round, lineJoin: .round))

        case .counter(_, let center, let number):
            let radius = model.counterRadius * scale
            let c = CGPoint(x: center.x * scale, y: center.y * scale)
            context.fill(Path(ellipseIn: CGRect(x: c.x - radius, y: c.y - radius, width: radius * 2, height: radius * 2)), with: .color(color))
            context.draw(Text("\(number)").font(MM.Fonts.gellix(radius * 1.2, .semiBold)).foregroundColor(.white), at: c, anchor: .center)

        case .text(let id, let string, let origin):
            if pendingText?.id == id { break }
            // Same image-space size the export uses, scaled for display.
            context.draw(
                Text(string)
                    .font(MM.Fonts.gellix(model.textSize(for: id) * scale, .semiBold))
                    .foregroundColor(color),
                at: CGPoint(x: origin.x * scale, y: origin.y * scale),
                anchor: .topLeading
            )

        case .pixelate(let id, let rect):
            let scaled = CGRect(x: rect.origin.x * scale, y: rect.origin.y * scale,
                                width: rect.width * scale, height: rect.height * scale)
            if let preview = model.pixelatePreviews[id] {
                context.draw(Image(nsImage: preview), in: scaled)
            } else {
                context.fill(Path(scaled), with: .color(.gray.opacity(0.6)))
            }

        case .highlight(_, let rect):
            let scaled = CGRect(x: rect.origin.x * scale, y: rect.origin.y * scale,
                                width: rect.width * scale, height: rect.height * scale)
            context.drawLayer { layer in
                layer.blendMode = .multiply
                layer.fill(Path(scaled), with: .color(color))
            }

        case .image(let id, let rect):
            let scaled = CGRect(x: rect.origin.x * scale, y: rect.origin.y * scale,
                                width: rect.width * scale, height: rect.height * scale)
            if let overlay = model.overlayImages[id] {
                context.draw(Image(nsImage: overlay), in: scaled)
            }
        }
    }

    private func addPhoto() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.image]
        panel.allowsMultipleSelection = false
        guard panel.runModal() == .OK, let url = panel.url,
              let overlay = NSImage(contentsOf: url) else { return }
        model.addOverlayImage(overlay)
        tool = .select
    }

    // MARK: Gestures

    private func canvasGesture(scale: CGFloat) -> some Gesture {
        DragGesture(minimumDistance: 0)
            .onChanged { value in
                // The gesture lives on a layer that IS the image — divide by
                // scale and you have image coordinates. No offset math.
                let point = clampToImage(CGPoint(
                    x: value.location.x / scale,
                    y: value.location.y / scale
                ))
                let start = CGPoint(
                    x: value.startLocation.x / scale,
                    y: value.startLocation.y / scale
                )

                // Decide once, on the first tick: pressing an existing
                // annotation moves it; pressing empty canvas draws.
                if case .undecided = dragMode {
                    if tool != .ocr, let selected = selectedAnnotation,
                       let handle = model.handle(at: start, for: selected, tolerance: 8 / scale) {
                        dragMode = .resizing(selected, handle)
                    } else if tool != .ocr,
                       let hit = model.hitTest(start, tolerance: 10 / scale, selected: selectedAnnotation) {
                        dragMode = .moving(hit, last: start)
                        selectedAnnotation = hit
                    } else {
                        dragMode = .drawing
                        selectedAnnotation = nil
                        dragStart = start
                    }
                }

                switch dragMode {
                case .moving(let id, let last):
                    NSCursor.closedHand.set()
                    model.move(id, by: CGVector(dx: point.x - last.x, dy: point.y - last.y))
                    dragMode = .moving(id, last: point)
                case .resizing(let id, let handle):
                    Self.resizeCursor(for: handle).set()
                    model.resize(id, handle: handle, to: point)
                case .drawing:
                    dragCurrent = point
                    if tool == .pen {
                        if penPoints.isEmpty { penPoints = [start] }
                        if let last = penPoints.last, hypot(point.x - last.x, point.y - last.y) >= 1.5 / scale { penPoints.append(point) }
                    }
                case .undecided:
                    break
                }
            }
            .onEnded { _ in
                defer { dragMode = .undecided; dragStart = nil; dragCurrent = nil; penPoints = [] }

                switch dragMode {
                case .moving(let id, _), .resizing(let id, _):
                    model.refreshPixelateIfNeeded(id)

                case .drawing:
                    guard let start = dragStart, let end = dragCurrent else { return }
                    switch tool {
                    case .select:
                        return
                    case .text:
                        beginText(at: start)
                        return
                    case .crop:
                        let region = rect(from: start, to: end)
                        guard region.width > 10, region.height > 10 else { return }
                        model.applyCrop(region)
                        selectedAnnotation = nil
                        tool = .select
                        return
                    case .ocr:
                        return // Live Text owns selection in this mode
                    case .counter:
                        // A click, not a drag: drop the next number here.
                        let badge = previewAnnotation(from: start, to: end)
                        model.add(badge)
                        selectedAnnotation = badge.id
                        return
                    default:
                        break
                    }
                    let distance = hypot(end.x - start.x, end.y - start.y)
                    guard distance > 6 else { return }
                    let annotation = previewAnnotation(from: start, to: end)
                    model.add(annotation)
                    selectedAnnotation = annotation.id

                case .undecided:
                    break
                }
            }
    }

    private func previewAnnotation(from start: CGPoint, to end: CGPoint) -> Annotation {
        switch tool {
        case .arrow, .text, .select, .crop, .ocr:
            return .arrow(id: UUID(), from: start, to: end)
        case .box:
            return .box(id: UUID(), rect: rect(from: start, to: end))
        case .filledBox:
            return .filledBox(id: UUID(), rect: rect(from: start, to: end))
        case .ellipse:
            return .ellipse(id: UUID(), rect: rect(from: start, to: end))
        case .line:
            return .line(id: UUID(), from: start, to: end)
        case .counter:
            return .counter(id: UUID(), center: start, number: model.nextCounterNumber)
        case .pen:
            return .pen(id: UUID(), points: penPoints.isEmpty ? [start, end] : penPoints)
        case .highlight:
            return .highlight(id: UUID(), rect: rect(from: start, to: end))
        case .pixelate:
            return .pixelate(id: UUID(), rect: rect(from: start, to: end))
        }
    }

    private static func resizeCursor(for handle: EditorModel.ResizeHandle) -> NSCursor {
        if handle.isHorizontal { return .resizeLeftRight }
        if handle.isVertical { return .resizeUpDown }
        return .crosshair
    }

    private func rect(from a: CGPoint, to b: CGPoint) -> CGRect {
        CGRect(x: min(a.x, b.x), y: min(a.y, b.y),
               width: abs(b.x - a.x), height: abs(b.y - a.y))
    }

    private func clampToImage(_ p: CGPoint) -> CGPoint {
        CGPoint(x: min(max(0, p.x), model.imageSize.width),
                y: min(max(0, p.y), model.imageSize.height))
    }

    private func fitScale(in available: CGSize) -> CGFloat {
        let inset: CGFloat = model.backdrop == .none ? 0 : 48
        let w = (available.width - inset) / model.imageSize.width
        let h = (available.height - inset) / model.imageSize.height
        return max(0.05, min(min(w, h), 1))
    }

    // MARK: Text tool

    private func beginText(at origin: CGPoint) {
        commitText()
        let id = UUID()
        pendingText = (origin, id)
        textDraft = ""
        textFocused = true
    }

    private func commitText() {
        guard let pending = pendingText else { return }
        let trimmed = textDraft.trimmingCharacters(in: .whitespaces)
        if !trimmed.isEmpty {
            let annotation = Annotation.text(id: pending.id, string: trimmed, origin: pending.origin)
            model.add(annotation)
            selectedAnnotation = annotation.id
            // Hand back the pointer so the fresh text can be dragged into place.
            withAnimation(MM.Motion.gentle) { tool = .select }
        }
        pendingText = nil
        textDraft = ""
    }

    private func cancelText() {
        pendingText = nil
        textDraft = ""
    }
}

/// One-shot scan sweep when Live Text activates — the "it's reading the
/// image" moment.
private struct ScanSweep: View {
    @CaptureState private var offset: CGFloat = -0.15

    var body: some View {
        GeometryReader { geo in
            LinearGradient(
                colors: [.clear, Color.accentColor.opacity(0.35), .clear],
                startPoint: .top, endPoint: .bottom
            )
            .frame(height: geo.size.height * 0.22)
            .offset(y: geo.size.height * offset)
            .onAppear {
                withAnimation(.easeInOut(duration: 0.7)) { offset = 1.0 }
            }
        }
        .clipped()
    }
}

private struct Checkerboard: View {
    var body: some View {
        Canvas { context, size in
            let cell: CGFloat = 10
            for row in 0...Int(size.height / cell) {
                for col in 0...Int(size.width / cell) where (row + col).isMultiple(of: 2) {
                    context.fill(
                        Path(CGRect(x: CGFloat(col) * cell, y: CGFloat(row) * cell,
                                    width: cell, height: cell)),
                        with: .color(.gray.opacity(0.25))
                    )
                }
            }
        }
    }
}


// MARK: - EditorWindowController.swift

@MainActor
final class EditorWindowController {
    private var windows: [NSWindow] = []
    private let onSaved: (NSImage, URL) -> Void

    init(onSaved: @escaping (NSImage, URL) -> Void = { _, _ in }) {
        self.onSaved = onSaved
    }

    func open(image: NSImage, fileURL: URL) {
        let model = EditorModel(image: image, fileURL: fileURL)
        let window = NSWindow(
            contentRect: .zero,
            styleMask: [.titled, .closable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.titlebarAppearsTransparent = true
        window.representedURL = fileURL
        window.titleVisibility = .hidden
        // Never movable-by-background here: canvas drags ARE the annotation
        // gestures. The (transparent) title bar region still moves the window.
        window.isMovableByWindowBackground = false
        window.isReleasedWhenClosed = false
        window.backgroundColor = NSColor.windowBackgroundColor

        let view = EditorView(model: model, onDone: { [weak self, weak window] in
            if let window { self?.close(window) }
        }, onSaved: onSaved)
        let host = NSHostingView(rootView: view)
        // The resizable window owns its bounds. Reflowing the toolbar must
        // not turn a narrow fitting-size query into a taller window minimum.
        host.sizingOptions = []
        window.contentView = host

        let target = idealSize(for: image.size)
        window.setContentSize(target)
        // The toolbar wraps at narrower widths; keep room for its action
        // group and a useful canvas without shrinking any hit targets.
        window.contentMinSize = NSSize(width: 640, height: 360)
        window.center()
        windows.append(window)

        Analytics.track("editor_opened")
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    /// Runs when the last editor window goes away.
    var onClosed: () -> Void = {}

    private func close(_ window: NSWindow) {
        window.orderOut(nil)
        windows.removeAll { $0 === window }
        if windows.isEmpty { onClosed() }
    }

    private func idealSize(for imageSize: CGSize) -> CGSize {
        let maxSize = NSScreen.main?.visibleFrame.size ?? CGSize(width: 1440, height: 900)
        let toolbarHeight: CGFloat = 2 * 30 + MM.Layout.spacing / 2 + MM.Layout.spacing
        let chrome: CGFloat = 40
        let scale = min(
            (maxSize.width * 0.8) / imageSize.width,
            (maxSize.height * 0.8 - toolbarHeight) / imageSize.height,
            1
        )
        return CGSize(
            width: max(720, imageSize.width * scale + chrome),
            height: max(480, imageSize.height * scale + toolbarHeight + chrome)
        )
    }
}


// MARK: - BackgroundRemoval.swift

/// Flat screenshots have no photographic subject for Vision to segment. Remove
/// only border-connected pixels of a confidently uniform surround first.
enum BackgroundRemoval {
    static func remove(_ image: CGImage) -> CGImage? {
        if let flat = flatBackground(image) { return flat }
        let request = VNGenerateForegroundInstanceMaskRequest()
        let handler = VNImageRequestHandler(cgImage: image, options: [:])
        guard (try? handler.perform([request])) != nil, let result = request.results?.first, !result.allInstances.isEmpty,
              let buffer = try? result.generateScaledMaskForImage(forInstances: result.allInstances, from: handler) else { return nil }
        let input = CIImage(cgImage: image), filter = CIFilter.blendWithMask()
        filter.inputImage = input; filter.maskImage = CIImage(cvPixelBuffer: buffer)
        filter.backgroundImage = CIImage(color: .clear).cropped(to: input.extent)
        guard let output = filter.outputImage, let cg = CIContext().createCGImage(output, from: output.extent), hasNewTransparency(cg, original: image) else { return nil }
        return cg
    }
    static func flatBackground(_ image: CGImage) -> CGImage? {
        let width = image.width, height = image.height, count = width * height
        guard width >= 8, height >= 8, count <= 32_000_000, let space = CGColorSpace(name: CGColorSpace.sRGB) else { return nil }
        var pixels = [UInt8](repeating: 0, count: count * 4)
        guard let context = CGContext(data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue) else { return nil }
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        var border: [Int] = []
        let strideSize = max(1, (width + height) / 1000)
        for x in stride(from: 0, to: width, by: strideSize) { border += [x, (height - 1) * width + x] }
        for y in stride(from: 1, to: height - 1, by: strideSize) { border += [y * width, y * width + width - 1] }
        let opaque = border.filter { pixels[$0 * 4 + 3] >= 32 }
        guard opaque.count >= border.count * 3 / 4 else { return nil }
        func channel(_ p: Int, _ c: Int) -> Int {
            let alpha = Int(pixels[p * 4 + 3])
            return alpha == 0 ? 0 : min(255, Int(pixels[p * 4 + c]) * 255 / alpha)
        }
        func key(_ p: Int) -> Int { channel(p, 0) / 16 * 256 + channel(p, 1) / 16 * 16 + channel(p, 2) / 16 }
        let histogram = Dictionary(grouping: opaque, by: key)
        guard let group = histogram.values.max(by: { $0.count < $1.count }), group.count >= border.count * 3 / 5 else { return nil }
        let color = (0..<3).map { c in group.map { channel($0, c) }.sorted()[group.count / 2] }
        func similar(_ p: Int) -> Bool {
            let i = p * 4
            return pixels[i + 3] == 0 || ((0..<3).allSatisfy { abs(channel(p, $0) - color[$0]) <= 24 })
        }
        var mask = [UInt8](repeating: 0, count: count), queue: [UInt32] = []
        func visit(_ p: Int) {
            guard mask[p] == 0 else { return }
            if similar(p) { mask[p] = 1; queue.append(UInt32(p)) } else { mask[p] = 2 }
        }
        for x in 0..<width { visit(x); visit((height - 1) * width + x) }
        for y in 0..<height { visit(y * width); visit(y * width + width - 1) }
        var head = 0
        while head < queue.count {
            let p = Int(queue[head]); head += 1
            if p % width > 0 { visit(p - 1) }; if p % width < width - 1 { visit(p + 1) }
            if p >= width { visit(p - width) }; if p < count - width { visit(p + width) }
        }
        guard queue.count >= max(4, count / 200), count - queue.count >= max(4, count / 10000) else { return nil }
        // Decontaminate a one-pixel antialiased edge using a nearby interior
        // color. Enclosed text/white panels never enter this border mask.
        let original = pixels
        for p in 0..<count where mask[p] == 2 && pixels[p * 4 + 3] >= 250 {
            let x = p % width, y = p / width
            var interior = p, best = 0.0
            for yy in max(0, y - 2)...min(height - 1, y + 2) {
                for xx in max(0, x - 2)...min(width - 1, x + 2) {
                    let q = yy * width + xx
                    guard mask[q] != 1 else { continue }
                    let distance = (0..<3).reduce(0.0) { $0 + pow(Double(Int(original[q * 4 + $1]) - color[$1]), 2) }
                    if distance > best { best = distance; interior = q }
                }
            }
            guard best > 4000 else { continue }
            let delta = (0..<3).map { Double(Int(original[interior * 4 + $0]) - color[$0]) }
            let observed = (0..<3).map { Double(Int(original[p * 4 + $0]) - color[$0]) }
            let alpha = zip(delta, observed).reduce(0.0) { $0 + $1.0 * $1.1 } / best
            let residual = (0..<3).map { abs(observed[$0] - alpha * delta[$0]) }.max() ?? 255
            guard alpha > 0, alpha < 0.98, residual < 12 else { continue }
            for channel in 0..<3 { pixels[p * 4 + channel] = UInt8(clamping: Int((Double(original[interior * 4 + channel]) * alpha).rounded())) }
            pixels[p * 4 + 3] = UInt8(clamping: Int((255 * alpha).rounded()))
        }
        for p in queue { let i = Int(p) * 4; pixels[i] = 0; pixels[i + 1] = 0; pixels[i + 2] = 0; pixels[i + 3] = 0 }
        guard let provider = CGDataProvider(data: Data(pixels) as CFData) else { return nil }
        return CGImage(width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4, space: space, bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue), provider: provider, decode: nil, shouldInterpolate: true, intent: .defaultIntent)
    }
    private static func hasNewTransparency(_ image: CGImage, original: CGImage) -> Bool {
        func alpha(_ image: CGImage) -> [UInt8] {
            var bytes = [UInt8](repeating: 0, count: 128 * 128)
            if let ctx = CGContext(data: &bytes, width: 128, height: 128, bitsPerComponent: 8, bytesPerRow: 128, space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.alphaOnly.rawValue) { ctx.draw(image, in: CGRect(x: 0, y: 0, width: 128, height: 128)) }
            return bytes
        }
        let before = alpha(original), after = alpha(image)
        return zip(before, after).filter { Int($0.0) - Int($0.1) > 20 }.count > 80 && after.filter { $0 > 128 }.count > 16
    }
}


// MARK: - InPlaceTranslation.swift

// Lens-style in-place translation: every OCR line gets a patch that erases
// the original (background-sampled fill) and redraws the translated text
// matched on the axes that sell the illusion — position, size, color,
// weight. Font *identity* isn't detectable; those four are, and they're
// what the eye checks.

struct TranslationPatch: Identifiable {
    let id = UUID()
    /// Image coordinates, top-left origin, points.
    let rect: CGRect
    let background: NSColor
    let textColor: NSColor
    let text: String
    let fontSize: CGFloat
    let bold: Bool

    var font: NSFont {
        NSFont.systemFont(ofSize: fontSize, weight: bold ? .semibold : .regular)
    }
}

enum InPlaceTranslation {
    /// Build patches for each (observation, translation) pair.
    static func patches(image: NSImage,
                        observations: [ImageAnalysis.TextObservation],
                        translations: [String]) -> [TranslationPatch] {
        guard let cg = image.cgImage(forProposedRect: nil, context: nil, hints: nil),
              let sampler = PixelSampler(cg) else { return [] }
        let pixelScale = CGFloat(cg.width) / image.size.width
        var patches: [TranslationPatch] = []
        for (observation, translated) in zip(observations, translations) {
            let text = translated.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !text.isEmpty else { continue }
            let rect = observation.rect(in: image.size)
            guard rect.width > 4, rect.height > 4 else { continue }
            let pixelRect = CGRect(x: rect.minX * pixelScale, y: rect.minY * pixelScale,
                                   width: rect.width * pixelScale, height: rect.height * pixelScale)
            let (background, textColor, inkRatio) = sampler.colors(in: pixelRect)
            patches.append(TranslationPatch(
                rect: rect,
                background: background,
                textColor: textColor,
                text: text,
                fontSize: fittedFontSize(for: text, in: rect, bold: inkRatio > 0.30),
                bold: inkRatio > 0.30
            ))
        }
        return patches
    }

    /// Largest size that fills the line height and still fits the width.
    private static func fittedFontSize(for text: String, in rect: CGRect, bold: Bool) -> CGFloat {
        var size = max(7, rect.height * 0.78)
        while size > 6 {
            let font = NSFont.systemFont(ofSize: size, weight: bold ? .semibold : .regular)
            let width = (text as NSString).size(withAttributes: [.font: font]).width
            if width <= rect.width * 1.04 { break }
            size -= 1
        }
        return size
    }

    /// Draw a patch into an AppKit context (bottom-left origin) whose image
    /// content occupies `imageRect` at 1:1 point scale — renderFinal's case.
    static func draw(_ patch: TranslationPatch, imageRect: CGRect, imageHeight: CGFloat) {
        let flippedY = imageRect.minY + (imageHeight - patch.rect.maxY)
        let target = CGRect(x: imageRect.minX + patch.rect.minX, y: flippedY,
                            width: patch.rect.width, height: patch.rect.height)
        let pad = target.insetBy(dx: -3, dy: -2)
        patch.background.setFill()
        NSBezierPath(roundedRect: pad, xRadius: 3, yRadius: 3).fill()
        let attributes: [NSAttributedString.Key: Any] = [
            .font: patch.font,
            .foregroundColor: patch.textColor,
        ]
        let textHeight = (patch.text as NSString).size(withAttributes: attributes).height
        let textRect = CGRect(x: target.minX,
                              y: target.minY + (target.height - textHeight) / 2,
                              width: target.width, height: textHeight)
        (patch.text as NSString).draw(in: textRect, withAttributes: attributes)
    }
}

/// Direct pixel access for background/text color sampling.
private struct PixelSampler {
    let data: [UInt8]
    let width: Int
    let height: Int
    let bytesPerRow: Int

    init?(_ image: CGImage) {
        width = image.width
        height = image.height
        bytesPerRow = width * 4
        var buffer = [UInt8](repeating: 0, count: height * bytesPerRow)
        guard let ctx = CGContext(
            data: &buffer, width: width, height: height, bitsPerComponent: 8,
            bytesPerRow: bytesPerRow, space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return nil }
        ctx.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        data = buffer
    }

    private func pixel(_ x: Int, _ y: Int) -> (Float, Float, Float)? {
        guard x >= 0, x < width, y >= 0, y < height else { return nil }
        let i = y * bytesPerRow + x * 4
        return (Float(data[i]) / 255, Float(data[i + 1]) / 255, Float(data[i + 2]) / 255)
    }

    /// (background, text color, ink ratio) for a text box: the border ring
    /// votes for background; interior pixels far from it vote for the glyph
    /// color; their share of the box estimates stroke weight.
    func colors(in rect: CGRect) -> (NSColor, NSColor, Float) {
        let x0 = max(0, Int(rect.minX)), x1 = min(width - 1, Int(rect.maxX))
        let y0 = max(0, Int(rect.minY)), y1 = min(height - 1, Int(rect.maxY))
        guard x1 > x0, y1 > y0 else { return (.white, .black, 0) }

        var bg: (Float, Float, Float) = (0, 0, 0)
        var bgCount: Float = 0
        let step = max(1, (x1 - x0) / 64)
        for x in stride(from: x0, through: x1, by: step) {
            for y in [max(0, y0 - 2), min(height - 1, y1 + 2)] {
                if let p = pixel(x, y) { bg.0 += p.0; bg.1 += p.1; bg.2 += p.2; bgCount += 1 }
            }
        }
        guard bgCount > 0 else { return (.white, .black, 0) }
        bg = (bg.0 / bgCount, bg.1 / bgCount, bg.2 / bgCount)

        var ink: (Float, Float, Float) = (0, 0, 0)
        var inkCount: Float = 0
        var total: Float = 0
        let stepY = max(1, (y1 - y0) / 24)
        for x in stride(from: x0, through: x1, by: step) {
            for y in stride(from: y0, through: y1, by: stepY) {
                guard let p = pixel(x, y) else { continue }
                total += 1
                let distance = abs(p.0 - bg.0) + abs(p.1 - bg.1) + abs(p.2 - bg.2)
                if distance > 0.45 {
                    ink.0 += p.0; ink.1 += p.1; ink.2 += p.2; inkCount += 1
                }
            }
        }
        let background = NSColor(red: CGFloat(bg.0), green: CGFloat(bg.1),
                                 blue: CGFloat(bg.2), alpha: 1)
        guard inkCount > 0 else {
            // No contrasting pixels — pick whatever contrasts the background.
            let luminance = 0.299 * bg.0 + 0.587 * bg.1 + 0.114 * bg.2
            return (background, luminance > 0.5 ? .black : .white, 0)
        }
        let textColor = NSColor(red: CGFloat(ink.0 / inkCount), green: CGFloat(ink.1 / inkCount),
                                blue: CGFloat(ink.2 / inkCount), alpha: 1)
        return (background, textColor, total > 0 ? inkCount / total : 0)
    }
}


// MARK: - LiveTextView.swift

/// Apple's Live Text, exactly as Photos does it: the image's text becomes
/// real selectable text — drag through characters, ⌘C, context menu, data
/// detectors. A compact action toolbar appears whenever a selection exists.
struct LiveTextView: NSViewRepresentable {
    let image: NSImage

    final class ChipModel: ObservableObject {
        @Published var visible = false
    }

    func makeNSView(context: Context) -> NSView {
        let container = NSView()
        let imageView = NSImageView()
        imageView.image = image
        imageView.imageScaling = .scaleAxesIndependently
        imageView.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(imageView)

        let overlay = ImageAnalysisOverlayView()
        overlay.preferredInteractionTypes = [.textSelection, .dataDetectors]
        overlay.trackingImageView = imageView
        overlay.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(overlay)

        for view in [imageView, overlay] {
            NSLayoutConstraint.activate([
                view.leadingAnchor.constraint(equalTo: container.leadingAnchor),
                view.trailingAnchor.constraint(equalTo: container.trailingAnchor),
                view.topAnchor.constraint(equalTo: container.topAnchor),
                view.bottomAnchor.constraint(equalTo: container.bottomAnchor),
            ])
        }

        let model = context.coordinator.chipModel
        let chip = NSHostingView(rootView: LiveTextActions(model: model) { [weak overlay] in
            guard let overlay, overlay.hasActiveTextSelection else { return nil }
            return overlay.selectedText
        })
        chip.translatesAutoresizingMaskIntoConstraints = false
        container.addSubview(chip)
        NSLayoutConstraint.activate([
            chip.centerXAnchor.constraint(equalTo: container.centerXAnchor),
            chip.topAnchor.constraint(equalTo: container.topAnchor, constant: 10),
        ])

        // VisionKit exposes no selection-changed callback on macOS — poll.
        context.coordinator.pollTimer = Timer.scheduledTimer(
            withTimeInterval: 0.25, repeats: true
        ) { [weak overlay, weak model] _ in
            Task { @MainActor in
                guard let overlay, let model else { return }
                let has = overlay.hasActiveTextSelection
                if model.visible != has { model.visible = has }
            }
        }

        context.coordinator.imageView = imageView
        context.coordinator.overlay = overlay
        context.coordinator.update(image: image)
        return container
    }

    func updateNSView(_ view: NSView, context: Context) { context.coordinator.update(image: image) }

    static func dismantleNSView(_ view: NSView, coordinator: Coordinator) {
        coordinator.analysisTask?.cancel()
        coordinator.pollTimer?.invalidate()
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    @MainActor final class Coordinator {
        let chipModel = ChipModel()
        var pollTimer: Timer?
        weak var imageView: NSImageView?
        weak var overlay: ImageAnalysisOverlayView?
        private var currentImage: NSImage?
        var analysisTask: Task<Void, Never>?

        func update(image: NSImage) {
            guard currentImage !== image else { return }
            currentImage = image
            imageView?.image = image
            analysisTask?.cancel()
            overlay?.analysis = nil
            chipModel.visible = false
            analysisTask = Task { @MainActor [weak self] in
                let analyzer = ImageAnalyzer()
                guard let analysis = try? await analyzer.analyze(
                    image, orientation: .up, configuration: ImageAnalyzer.Configuration([.text])),
                      !Task.isCancelled else { return }
                self?.overlay?.analysis = analysis
            }
        }

        deinit { pollTimer?.invalidate(); analysisTask?.cancel() }
    }
}

private struct LiveTextActions: View {
    @ObservedObject var model: LiveTextView.ChipModel
    var text: () -> String?

    var body: some View {
        SelectedTextToolbar(text: text)
            .opacity(model.visible ? 1 : 0)
            .animation(MM.Motion.gentle, value: model.visible)
            .allowsHitTesting(model.visible)
    }
}


// MARK: - TranslatePanel.swift

// Screenshot translation via Apple's on-device Translation framework
// (macOS 15+, free, no keys; language models download on first use).
// OCR the image, pick a target language, copy the result.

@available(macOS 15.0, *)
struct TranslatePanelView: View {
    let sourceText: String
    var image: NSImage?
    var provideObservations: (() async -> [ImageAnalysis.TextObservation])?
    var onApplyInPlace: (([TranslationPatch]) -> Void)?
    var onDismiss: () -> Void

    @CaptureState private var configuration: TranslationSession.Configuration?
    @CaptureState private var targetID = "en"
    @CaptureState private var output = ""
    @CaptureState private var isWorking = false
    @CaptureState private var copied = false
    @CaptureState private var inPlace = false
    @CaptureState private var pendingObservations: [ImageAnalysis.TextObservation] = []

    private static let targets: [(id: String, label: String)] = [
        ("en", "English"), ("es", "Spanish"), ("fr", "French"),
        ("de", "German"), ("pt", "Portuguese"), ("it", "Italian"),
        ("zh", "Chinese"), ("ja", "Japanese"), ("ko", "Korean"),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Translate")
                    .font(MM.Fonts.title)
                    .foregroundStyle(MM.Colors.textPrimary)
                Spacer()
                Picker("", selection: $targetID) {
                    ForEach(Self.targets, id: \.id) { target in
                        Text(target.label).tag(target.id)
                    }
                }
                .labelsHidden()
                .frame(width: 120)
                IconView(icon: .close, size: 14, color: MM.Colors.textTertiary)
                    .clickable(minSize: 32)
                    .onTapGesture { onDismiss() }
            }

            if isWorking {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Translating…")
                        .font(MM.Fonts.secondary)
                        .foregroundStyle(MM.Colors.textSecondary)
                }
                .frame(maxWidth: .infinity, alignment: .center)
                .padding(.vertical, 12)
            } else if output.isEmpty {
                Text(sourceText.isEmpty
                     ? "No text was found in this image."
                     : "Pick a language — translation runs on-device.")
                    .font(MM.Fonts.secondary)
                    .foregroundStyle(MM.Colors.textTertiary)
                if !sourceText.isEmpty, onApplyInPlace != nil {
                    translateOnImageButton
                }
            } else {
                ScrollView {
                    Text(output)
                        .font(MM.Fonts.body)
                        .foregroundStyle(MM.Colors.textPrimary)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 180)
                Button {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(output, forType: .string)
                    copied = true
                    Task { @MainActor in
                        try? await Task.sleep(for: .seconds(1.5))
                        copied = false
                    }
                } label: {
                    HStack(spacing: 5) {
                        IconView(icon: .copy, size: 12,
                                 color: copied ? .green : MM.Colors.textPrimary)
                        Text(copied ? "Copied" : "Copy translation")
                    }
                    .font(MM.Fonts.secondary)
                    .foregroundStyle(copied ? .green : MM.Colors.textPrimary)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 5)
                    .background(Capsule().fill(MM.Colors.surface))
                    .overlay(Capsule().strokeBorder(MM.Colors.border, lineWidth: 1))
                    .clickable(minSize: 24)
                }
                .buttonStyle(.plain)
                if onApplyInPlace != nil {
                    translateOnImageButton
                }
            }
        }
        .padding(MM.Layout.padding)
        .frame(width: 340)
        .background(
            RoundedRectangle(cornerRadius: MM.Layout.radius, style: .continuous)
                .fill(MM.Colors.background)
                .overlay(RoundedRectangle(cornerRadius: MM.Layout.radius, style: .continuous)
                    .strokeBorder(MM.Colors.border, lineWidth: 1))
                .shadow(color: .black.opacity(0.35), radius: 14, y: 6)
        )
        .onAppear { retranslate() }
        .onChange(of: targetID) { _, _ in retranslate() }
        .translationTask(configuration) { session in
            guard !sourceText.isEmpty else { return }
            if inPlace, let image, !pendingObservations.isEmpty {
                do {
                    let requests = pendingObservations.map {
                        TranslationSession.Request(sourceText: $0.text)
                    }
                    let responses = try await session.translations(from: requests)
                    let patches = InPlaceTranslation.patches(
                        image: image,
                        observations: pendingObservations,
                        translations: responses.map(\.targetText))
                    Analytics.track("screenshot_translated_inplace",
                                    ["target": targetID, "lines": patches.count])
                    onApplyInPlace?(patches)
                    inPlace = false
                    isWorking = false
                    onDismiss()
                } catch {
                    inPlace = false
                    isWorking = false
                    output = "Translation unavailable — the language model may still be downloading. Try again in a moment."
                }
                return
            }
            do {
                let response = try await session.translate(sourceText)
                output = response.targetText
                Analytics.track("screenshot_translated", ["target": targetID])
            } catch {
                output = "Translation unavailable — the language model may still be downloading. Try again in a moment."
            }
            isWorking = false
        }
    }

    private var translateOnImageButton: some View {
        Button {
            isWorking = true
            Task { @MainActor in
                pendingObservations = await provideObservations?() ?? []
                guard !pendingObservations.isEmpty else {
                    isWorking = false
                    output = "No positioned text found in this image."
                    return
                }
                inPlace = true
                if configuration == nil {
                    configuration = TranslationSession.Configuration(
                        source: nil, target: Locale.Language(identifier: targetID))
                } else {
                    configuration?.invalidate() // re-fire the translation task
                }
            }
        } label: {
            HStack(spacing: 5) {
                IconView(icon: .write, size: 12, color: MM.Colors.background)
                Text("Translate on image")
            }
            .font(MM.Fonts.secondary)
            .foregroundStyle(MM.Colors.background)
            .padding(.horizontal, 12)
            .padding(.vertical, 5)
            .background(Capsule().fill(MM.Colors.textPrimary))
            .clickable(minSize: 24)
        }
        .buttonStyle(.plain)
        .help("Redraw the screenshot with translated text in place")
    }

    private func retranslate() {
        guard !sourceText.isEmpty else { return }
        isWorking = true
        output = ""
        configuration = TranslationSession.Configuration(
            source: nil, // auto-detect
            target: Locale.Language(identifier: targetID)
        )
    }
}


// MARK: - ImageAnalysis.swift

/// On-device Vision analysis: OCR text + scene labels, combined into the
/// searchable text that lands in the shared index.
enum ImageAnalysis {
    /// One recognized text line and its Vision-normalized bounding box
    /// (bottom-left origin, 0...1).
    struct TextObservation: Identifiable, Codable {
        var id = UUID()
        let text: String
        let box: CGRect
        var words: [TextObservation]? = nil

        /// Convert to image coordinates (points, top-left origin).
        func rect(in imageSize: CGSize) -> CGRect {
            CGRect(
                x: box.minX * imageSize.width,
                y: (1 - box.maxY) * imageSize.height,
                width: box.width * imageSize.width,
                height: box.height * imageSize.height
            )
        }
    }

    /// Line-level OCR with geometry — powers the editor's text-selection tool.
    static func textObservations(_ image: NSImage) async -> [TextObservation] {
        guard let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            return []
        }
        return await withCheckedContinuation { continuation in
            nonisolated(unsafe) let request = VNRecognizeTextRequest()
            request.recognitionLevel = .accurate
            request.usesLanguageCorrection = true
            let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
            DispatchQueue.global(qos: .userInitiated).async {
                try? handler.perform([request])
                let observations = (request.results ?? []).compactMap { observation -> TextObservation? in
                    guard let recognized = observation.topCandidates(1).first else { return nil }
                    let text = recognized.string
                    var words: [TextObservation] = []
                    // Whitespace-delimited tokens retain prices, email and code
                    // punctuation. Vision supplies geometry, never width guesses.
                    for word in text.split(whereSeparator: { $0.isWhitespace }) {
                        let range = word.startIndex..<word.endIndex
                        if let box = try? recognized.boundingBox(for: range)?.boundingBox {
                            words.append(TextObservation(text: String(text[range]), box: box))
                        }
                    }
                    return TextObservation(text: text, box: observation.boundingBox, words: words)
                }
                continuation.resume(returning: observations)
            }
        }
    }

    struct Result {
        let text: String
        let labels: [String]
        var observations: [TextObservation] = []

        var searchableText: String {
            [text, labels.joined(separator: " ")]
                .filter { !$0.isEmpty }
                .joined(separator: "\n")
        }
    }

    static func analyze(_ image: NSImage) async -> Result {
        guard let cgImage = image.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
            return Result(text: "", labels: [])
        }
        async let observations = textObservations(image)
        async let labels = classify(cgImage)
        let lines = await observations
        return await Result(text: lines.map(\.text).joined(separator: "\n"), labels: labels, observations: lines)
    }

    private static func classify(_ image: CGImage) async -> [String] {
        await withCheckedContinuation { continuation in
            nonisolated(unsafe) let request = VNClassifyImageRequest()
            let handler = VNImageRequestHandler(cgImage: image, options: [:])
            DispatchQueue.global(qos: .utility).async {
                try? handler.perform([request])
                let labels = (request.results ?? [])
                    .filter { $0.confidence > 0.5 }
                    .prefix(10)
                    .map { $0.identifier.lowercased() }
                continuation.resume(returning: Array(labels))
            }
        }
    }
}
