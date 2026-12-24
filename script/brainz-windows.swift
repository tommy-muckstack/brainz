import AppKit
import Carbon.HIToolbox
import SwiftUI

enum WindowLayout: String, CaseIterable {
    case left = "Left half", right = "Right half", top = "Top half", bottom = "Bottom half", fill = "Maximize"
    case northwest = "Top left", northeast = "Top right", southwest = "Bottom left", southeast = "Bottom right", center = "Center"
    case first = "Left third", middle = "Middle third", last = "Right third", leading = "Left two thirds", trailing = "Right two thirds"
    case outerLeft = "Left quarter", middleHalf = "Center half", outerRight = "Right quarter"
    case innerLeft = "Second quarter", innerRight = "Third quarter", bring = "Bring to Center"
    case restore = "Restore", undo = "Undo Layout"

    // Accessibility uses a top-left origin. Round boundaries so adjacent tiles share an edge.
    func frame(in area: CGRect, current: CGRect) -> CGRect {
        let half = (area.width / 2).rounded()
        let mid = (area.height / 2).rounded()
        let one = (area.width / 3).rounded()
        let two = (area.width * 2 / 3).rounded()
        func tile(_ x: CGFloat, _ y: CGFloat, _ right: CGFloat, _ bottom: CGFloat) -> CGRect {
            CGRect(x: area.minX + x, y: area.minY + y, width: right - x, height: bottom - y)
        }
        switch self {
        case .left: return tile(0, 0, half, area.height)
        case .right: return tile(half, 0, area.width, area.height)
        case .top: return tile(0, 0, area.width, mid)
        case .bottom: return tile(0, mid, area.width, area.height)
        case .fill: return area
        case .northwest: return tile(0, 0, half, mid)
        case .northeast: return tile(half, 0, area.width, mid)
        case .southwest: return tile(0, mid, half, area.height)
        case .southeast: return tile(half, mid, area.width, area.height)
        case .first: return tile(0, 0, one, area.height)
        case .middle: return tile(one, 0, two, area.height)
        case .last: return tile(two, 0, area.width, area.height)
        case .leading: return tile(0, 0, two, area.height)
        case .trailing: return tile(one, 0, area.width, area.height)
        case .center:
            return CGRect(x: area.minX + max(0, (area.width - current.width) / 2).rounded(),
                          y: area.minY + max(0, (area.height - current.height) / 2).rounded(),
                          width: current.width, height: current.height)
        case .outerLeft: return tile(0, 0, (area.width / 4).rounded(), area.height)
        case .innerLeft: return tile((area.width / 4).rounded(), 0, half, area.height)
        case .innerRight: return tile(half, 0, (area.width * 0.75).rounded(), area.height)
        case .outerRight: return tile((area.width * 0.75).rounded(), 0, area.width, area.height)
        case .middleHalf, .bring: return tile((area.width / 4).rounded(), 0, (area.width * 0.75).rounded(), area.height)
        case .restore, .undo: return current
        }
    }

    static func edge(at point: CGPoint, in screen: CGRect) -> Self? {
        let left = point.x - screen.minX, right = screen.maxX - point.x
        let top = point.y - screen.minY, bottom = screen.maxY - point.y
        guard (0...8).contains(min(left, right, top, bottom)) else { return nil }
        if top < 64 && left < 64 { return .northwest }
        if top < 64 && right < 64 { return .northeast }
        if bottom < 64 && left < 64 { return .southwest }
        if bottom < 64 && right < 64 { return .southeast }
        if top <= 8 { return .fill }
        if left <= 8 { return .left }
        if right <= 8 { return .right }
        let fraction = left / screen.width
        return fraction < 1 / 3 ? .first : fraction < 2 / 3 ? .middle : .last
    }

    static func flip(_ rect: CGRect, primaryHeight: CGFloat) -> CGRect {
        CGRect(x: rect.minX, y: primaryHeight - rect.maxY, width: rect.width, height: rect.height)
    }

    static func display(for rect: CGRect, in areas: [CGRect], preferred: CGRect? = NSScreen.main.map { LiveWindow.flip($0.visibleFrame) }) -> CGRect? {
        func overlap(_ area: CGRect) -> CGFloat {
            let intersection = area.intersection(rect)
            return intersection.width * intersection.height
        }
        let sorted = areas.sorted { ($0.minX, $0.minY) < ($1.minX, $1.minY) }
        guard let best = sorted.max(by: { overlap($0) < overlap($1) }) else { return nil }
        if let preferred, areas.contains(preferred), overlap(preferred) == overlap(best) { return preferred }
        return best
    }
}

private extension AXUIElement {
    func read(_ attribute: String) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(self, attribute as CFString, &value) == .success else { return nil }
        return value
    }

    func element(_ attribute: String) -> AXUIElement? {
        guard let value = read(attribute), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }

    func unpack<T>(_ attribute: String, _ type: AXValueType, into output: inout T) -> Bool {
        guard let value = read(attribute), CFGetTypeID(value) == AXValueGetTypeID() else { return false }
        return withUnsafeMutablePointer(to: &output) { AXValueGetValue(value as! AXValue, type, $0) }
    }

    var bounds: CGRect? {
        var frame = CGRect.zero
        guard unpack(kAXPositionAttribute, .cgPoint, into: &frame.origin),
              unpack(kAXSizeAttribute, .cgSize, into: &frame.size), !frame.isEmpty else { return nil }
        return frame
    }

    func movable(_ attribute: String) -> Bool {
        var writable = DarwinBoolean(false)
        return AXUIElementIsAttributeSettable(self, attribute as CFString, &writable) == .success && writable.boolValue
    }

    func place(_ destination: CGRect, from current: CGRect) -> Bool {
        let resize = current.size != destination.size
        guard movable(kAXPositionAttribute), !resize || movable(kAXSizeAttribute) else { return false }
        var frame = destination
        // A busy app can take longer than the quick lookup limit to resize. Timing
        // out reports a failure for a window that goes on to move correctly.
        AXUIElementSetMessagingTimeout(self, 0.6)
        guard let position = AXValueCreate(.cgPoint, &frame.origin),
              let size = AXValueCreate(.cgSize, &frame.size) else { return false }
        // macOS can clamp a large window's position or a small window's size at a display edge.
        if resize { AXUIElementSetAttributeValue(self, kAXSizeAttribute as CFString, size) }
        guard AXUIElementSetAttributeValue(self, kAXPositionAttribute as CFString, position) == .success else { return false }
        return !resize || AXUIElementSetAttributeValue(self, kAXSizeAttribute as CFString, size) == .success
    }
}

enum LiveWindow: Equatable {
    case external(AXUIElement)
    case document(NSWindow)

    static func flip(_ rect: CGRect) -> CGRect {
        WindowLayout.flip(rect, primaryHeight: NSScreen.screens.first?.frame.height ?? 0)
    }

    var bounds: CGRect? {
        switch self {
        case .external(let element):
            guard element.read(kAXSubroleAttribute) as? String == kAXStandardWindowSubrole,
                  element.read(kAXMinimizedAttribute) as? Bool == false,
                  element.read(kAXModalAttribute) as? Bool != true,
                  element.read("AXFullScreen") as? Bool != true,
                  element.movable(kAXPositionAttribute), element.movable(kAXSizeAttribute) else { return nil }
            return element.bounds
        case .document(let window):
            guard window.isVisible, window.isOnActiveSpace, !window.isMiniaturized, window.level == .normal,
                  window.styleMask.contains(.resizable), !window.styleMask.contains(.fullScreen),
                  window.attachedSheet == nil, window.sheetParent == nil, !(window is NSPanel),
                  window.identifier?.rawValue != "BrainzTools" else { return nil }
            return Self.flip(window.frame)
        }
    }

    var title: String {
        switch self {
        case .external(let element): return element.read(kAXTitleAttribute) as? String ?? ""
        case .document(let window): return window.title
        }
    }

    func place(_ rect: CGRect, from before: CGRect) -> Bool {
        switch self {
        case .document(let window): window.setFrame(Self.flip(rect), display: true); return true
        case .external(let element): return element.place(rect, from: before)
        }
    }

    func raise() {
        switch self {
        case .external(let element): AXUIElementPerformAction(element, kAXRaiseAction as CFString)
        case .document(let window): window.makeKeyAndOrderFront(nil)
        }
    }
}

struct WindowTarget: Equatable {
    let app: NSRunningApplication
    let window: LiveWindow

    init(app: NSRunningApplication, window: LiveWindow) {
        self.app = app
        self.window = window
    }

    static func root(_ app: NSRunningApplication) -> AXUIElement {
        let root = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(root, 0.08)
        return root
    }

    static func external(_ element: AXUIElement) -> LiveWindow {
        AXUIElementSetMessagingTimeout(element, 0.08)
        return .external(element)
    }

    static func windows(_ app: NSRunningApplication) -> [LiveWindow] {
        guard !app.isTerminated, WindowAccess.allowed([app]) else { return [] }
        let windows: [LiveWindow]
        if app.processIdentifier == getpid() {
            windows = NSApp.orderedWindows.map(LiveWindow.document)
        } else {
            let list = root(app).read(kAXWindowsAttribute) as? [AXUIElement] ?? []
            windows = list.prefix(64).map(external)
        }
        return windows.filter { $0.bounds != nil }
    }

    init?(_ app: NSRunningApplication?) {
        guard let app, !app.isTerminated, WindowAccess.allowed([app]) else { return nil }
        let live: LiveWindow
        if app.processIdentifier == getpid() {
            guard let key = NSApp.keyWindow else { return nil }
            live = .document(key)
        } else {
            guard let element = Self.root(app).element(kAXFocusedWindowAttribute) else { return nil }
            live = Self.external(element)
        }
        guard live.bounds != nil else { return nil }
        self.init(app: app, window: live)
    }

    var bounds: CGRect? {
        guard !app.isTerminated, WindowAccess.allowed([app]) else { return nil }
        return window.bounds
    }

    /// Assistive software can leave this on, which makes Chrome and Electron apps
    /// animate each move and stop partway. Turn it off while arranging.
    static func setEnhanced(_ app: NSRunningApplication, _ on: Bool) {
        AXUIElementSetAttributeValue(root(app), "AXEnhancedUserInterface" as CFString, on as CFBoolean)
    }
    static func calm(_ apps: [NSRunningApplication]) -> [NSRunningApplication] {
        let changed = Set(apps).filter {
            $0.processIdentifier != getpid() && root($0).read("AXEnhancedUserInterface") as? Bool == true
        }
        changed.forEach { setEnhanced($0, false) }
        return Array(changed)
    }

    func activate() {
        window.raise()
        app.activate(options: [])
    }
}

struct Move<Key: Equatable> {
    let target: Key
    let before: CGRect
    let after: CGRect
    func reversed() -> Self { Self(target: target, before: after, after: before) }
}

enum Placement {
    static func close(_ a: CGRect, _ b: CGRect, tolerance: CGFloat = 2) -> Bool {
        [a.minX - b.minX, a.minY - b.minY, a.maxX - b.maxX, a.maxY - b.maxY].allSatisfy { abs($0) <= tolerance }
    }

    static func fit(_ frame: CGRect, in areas: [CGRect]) -> CGRect {
        guard !areas.contains(where: { $0.contains(frame) }) else { return frame }
        func distance(_ area: CGRect) -> CGFloat {
            hypot(max(area.minX - frame.midX, frame.midX - area.maxX, 0),
                  max(area.minY - frame.midY, frame.midY - area.maxY, 0))
        }
        guard let area = areas.min(by: { distance($0) < distance($1) }) else { return frame }
        let width = min(area.width, frame.width), height = min(area.height, frame.height)
        return CGRect(x: min(max(frame.minX, area.minX), area.maxX - width),
                      y: min(max(frame.minY, area.minY), area.maxY - height), width: width, height: height)
    }

    /// Where a window that refuses to shrink into `pane` should sit: on the same
    /// side of the display, fully visible.
    static func anchor(_ size: CGSize, to pane: CGRect, in area: CGRect) -> CGRect {
        func start(_ low: CGFloat, _ high: CGFloat, _ length: CGFloat, _ first: CGFloat, _ last: CGFloat) -> CGFloat {
            let wanted = abs(low - first) <= 2 ? first : abs(high - last) <= 2 ? last - length : (low + high - length) / 2
            return max(first, min(wanted, last - length)).rounded()
        }
        let size = CGSize(width: min(size.width, area.width), height: min(size.height, area.height))
        return CGRect(origin: CGPoint(x: start(pane.minX, pane.maxX, size.width, area.minX, area.maxX),
                                      y: start(pane.minY, pane.maxY, size.height, area.minY, area.maxY)), size: size)
    }

    static func execute<Key>(_ plan: [Move<Key>], atomic: Bool,
                             accept: (CGRect, Move<Key>) -> Bool = { _, _ in false },
                             read: (Key) -> CGRect?, write: (Move<Key>) -> Bool) -> (changes: [Move<Key>], missed: Int) {
        var changes: [Move<Key>] = []
        var missed = 0
        if atomic && !plan.allSatisfy({ read($0.target) == $0.before }) { return ([], plan.count) }
        for move in plan where move.before != move.after {
            if read(move.target) == move.before {
                let success = write(move)
                if let actual = read(move.target) {
                    if actual != move.before { changes.append(Move(target: move.target, before: move.before, after: actual)) }
                    if success && (close(actual, move.after) || accept(actual, move)) { continue }
                }
            }
            missed += 1
            if atomic {
                var residual: [Move<Key>] = []
                for entry in changes.reversed() where read(entry.target) == entry.after {
                    if !write(entry.reversed()) || read(entry.target) != entry.before {
                        if let observed = read(entry.target), observed != entry.before {
                            residual.append(Move(target: entry.target, before: entry.before, after: observed))
                        }
                    }
                }
                return (residual, plan.count)
            }
        }
        return (changes, missed)
    }
}

struct WindowBinding: Codable {
    let code: UInt32
    let modifiers: UInt32
    let label: String
}

struct WindowHistory<Key: Equatable> {
    private var entries: [(key: Key, original: CGRect, placed: CGRect)] = []

    func original(for key: Key) -> CGRect? { entries.first { $0.key == key }?.original }

    mutating func remember(_ key: Key, from before: CGRect, to after: CGRect) {
        let original = entries.first { $0.key == key && $0.placed == before }?.original ?? before
        forget(key)
        if entries.count >= 32 { entries.removeFirst() }
        entries.append((key, original, after))
    }

    mutating func forget(_ key: Key) { entries.removeAll { $0.key == key } }
}

enum Tiling: String, CaseIterable {
    case desk = "Wide center", studio = "Center with stacked sides", quad = "Four columns"
    case split = "Side by side", wide = "Wide left", narrow = "Wide right", columns = "Thirds"
    case rows = "Top and bottom", stack = "Stack right", grid = "Quarters", full = "One window"

    /// The first divider's position, or the center column's share when centered.
    var ratio: CGFloat { self == .wide ? 2 / 3 : self == .narrow ? 1 / 3 : 0.5 }
    var centered: Bool { self == .desk || self == .studio }
    var adjustable: Bool { ![.columns, .quad, .full, .rows].contains(self) }

    /// Pane numbers in each column, top to bottom.
    var columns: [[Int]] {
        switch self {
        case .split, .wide, .narrow: return [[0], [1]]
        case .desk, .columns: return [[0], [1], [2]]
        case .studio: return [[0, 3], [1], [2, 4]]
        case .quad: return [[0], [1], [2], [3]]
        case .rows: return [[0, 1]]
        case .stack: return [[0], [1, 2]]
        case .grid: return [[0, 2], [1, 3]]
        case .full: return [[0]]
        }
    }

    static func ultrawide(_ size: CGSize) -> Bool { size.width > 2.6 * size.height }

    /// The most useful layouts for a display come first.
    static func choices(for size: CGSize) -> [Self] {
        ultrawide(size) ? [.desk, .studio, .quad, .columns, .split, .wide, .narrow, .stack, .grid, .full]
            : size.width < size.height ? [.rows, .full, .split, .stack, .grid, .columns]
            : [.split, .wide, .narrow, .columns, .desk, .stack, .grid, .rows, .full]
    }

    /// Divide a length into `shares`, giving each part at least its minimum. When
    /// the minimums can't all fit, the parts overlap evenly and stay on the display.
    static func divide(_ total: CGFloat, _ shares: [CGFloat], least: [CGFloat]) -> [ClosedRange<CGFloat>] {
        let least = least.map { min($0, total) }
        let needed = least.reduce(0, +)
        if needed > total {
            let last = least.last ?? 0
            let squeeze = needed > last ? (total - last) / (needed - last) : 0
            var used: CGFloat = 0
            return least.map { length in
                defer { used += length }
                let start = max(0, min((used * squeeze).rounded(), total - length))
                return start...(start + length)
            }
        }
        var fixed = Set<Int>()
        var lengths = shares
        while true {
            let room = total - fixed.reduce(0) { $0 + least[$1] }
            let weight = shares.indices.filter { !fixed.contains($0) }.reduce(0) { $0 + shares[$1] }
            for i in shares.indices { lengths[i] = fixed.contains(i) ? least[i] : room * shares[i] / max(weight, 0.0001) }
            let short = shares.indices.filter { !fixed.contains($0) && lengths[$0] < least[$0] }
            if short.isEmpty { break }
            fixed.formUnion(short)
        }
        // Round the boundaries, not the lengths, so neighbors share an edge.
        var edge: CGFloat = 0, sum: CGFloat = 0
        return lengths.enumerated().map { i, length in
            sum += length
            let start = edge
            edge = i == lengths.count - 1 ? total : max(start, sum.rounded())
            return start...edge
        }
    }

    func frames(in area: CGRect, ratio: CGFloat? = nil, least: [CGSize] = []) -> [CGRect] {
        let ratio = ratio ?? self.ratio
        let columns = self.columns
        let shares: [CGFloat] = centered ? [(1 - ratio) / 2, ratio, (1 - ratio) / 2]
            : columns.count == 2 ? [ratio, 1 - ratio] : columns.map { _ in 1 / CGFloat(columns.count) }
        func smallest(_ pane: Int) -> CGSize { least.indices.contains(pane) ? least[pane] : .zero }
        let across = Self.divide(area.width, shares, least: columns.map { $0.map { smallest($0).width }.max() ?? 0 })
        var result = Array(repeating: CGRect.zero, count: columns.joined().count)
        for (column, x) in zip(columns, across) {
            let down = Self.divide(area.height, column.map { _ in 1 / CGFloat(column.count) }, least: column.map { smallest($0).height })
            for (pane, y) in zip(column, down) {
                result[pane] = CGRect(x: area.minX + x.lowerBound, y: area.minY + y.lowerBound,
                                      width: x.upperBound - x.lowerBound, height: y.upperBound - y.lowerBound)
            }
        }
        return result
    }
}

extension NSScreen {
    var number: CGDirectDisplayID {
        deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID ?? 0
    }
}

struct Arrangement<Item: Equatable> {
    var style = Tiling.split
    var ratio: CGFloat = 0.5
    private(set) var panes: [Item?] = [nil, nil]

    mutating func change(_ style: Tiling) {
        self.style = style
        ratio = style.ratio
        let count = style.frames(in: CGRect(x: 0, y: 0, width: 120, height: 60)).count
        if count < panes.count {
            let remaining = panes.compactMap { $0 }.prefix(count)
            panes = remaining.map { Optional($0) }
        }
        panes += Array(repeating: nil, count: count - panes.count)
    }

    mutating func assign(_ item: Item?, to index: Int) {
        guard panes.indices.contains(index) else { return }
        if let item, let source = panes.firstIndex(of: item) {
            panes.swapAt(source, index)
        } else {
            panes[index] = item
        }
    }

    mutating func resize(_ fraction: CGFloat) {
        guard style.adjustable else { return }
        ratio = min(0.75, max(0.25, fraction))
        if abs(ratio - 0.5) < 0.015 { ratio = 0.5 }
    }
}

private struct PaneApp: Equatable {
    let app: NSRunningApplication
    var window: LiveWindow?
    var title: String?
    var name: String { app.localizedName ?? "Application" }
    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.app == rhs.app && lhs.window == rhs.window
    }
}

enum WindowAccess {
    static func settings() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }

    static func allowed(_ applications: [NSRunningApplication], prompt: Bool = false) -> Bool {
        guard !applications.isEmpty else { return false }
        let applications = applications.filter { $0.processIdentifier != getpid() }
        if applications.isEmpty { return true }
        var options: [String: Any] = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: prompt]
        // Older SDKs lack the target key. Never turn a scoped request into an all-apps prompt on a newer Mac.
        if #available(macOS 27.3, *) {
            let identifiers = applications.compactMap(\.bundleIdentifier)
            guard identifiers.count == applications.count else { return false }
            #if compiler(>=6.4.4)
            options[kAXTrustedCheckOptionTargetBundleIdentifier as String] = Array(Set(identifiers))
            #else
            guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "kAXTrustedCheckOptionTargetBundleIdentifier") else { return false }
            let key = symbol.assumingMemoryBound(to: CFString.self).pointee
            options[key as String] = Array(Set(identifiers))
            #endif
        }
        return AXIsProcessTrustedWithOptions(options as CFDictionary)
    }
}

@MainActor
final class WindowManager: NSObject, ObservableObject {
    @Published var projectVisible = false
    @Published var presenting = false
    @Published var presentationVisible = false
    lazy var presentation: PresentationSession = {
        let session = PresentationSession()
        session.manager = self
        return session
    }()
    lazy var projects: ProjectSession = {
        let session = ProjectSession()
        session.manager = self
        return session
    }()
    @Published private(set) var trusted = false
    @Published private(set) var apps: [NSRunningApplication] = []
    @Published private(set) var selected: NSRunningApplication?
    @Published var message = ""
    private var history = WindowHistory<LiveWindow>()
    var target: WindowTarget?
    private var choices: [LiveWindow] = []
    @Published private(set) var titles: [String] = []
    var selectedIndex: Int? { target.flatMap { choices.firstIndex(of: $0.window) } }
    @Published var bindings: [String: WindowBinding] = [:]
    @Published var recordingKey: WindowLayout?
    private var register: (@convention(c) (UInt32, UInt32, UInt32) -> Bool)?
    private var lastWork: NSRunningApplication?
    private var intended: WindowTarget?
    private var recentCenter: WindowTarget?
    private var lastSwap: WindowTarget?
    private var preview: NSPanel?
    private var previousFocus: WindowTarget?
    private var generation = 0
    private var selectionGeneration = 0
    private var screenTask: Task<Void, Never>?
    private var working = false
    private var configured = false
    weak var shelf: Shelf?
    var canRestore: Bool { target.map { history.original(for: $0.window) != nil } ?? false }

    func start(_ registrar: @escaping @convention(c) (UInt32, UInt32, UInt32) -> Bool) {
        guard register == nil else { return }
        register = registrar
        lastWork = NSWorkspace.shared.frontmostApplication
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(activation(_:)),
            name: NSWorkspace.didActivateApplicationNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(documentKey(_:)),
            name: NSWindow.didBecomeKeyNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(screenChanged),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        if let data = UserDefaults.standard.data(forKey: "BrainzLayoutKeys"),
           let saved = try? JSONDecoder().decode([String: WindowBinding].self, from: data) {
            for action in WindowLayout.allCases {
                if let key = saved[action.rawValue] { bind(action, key, save: false) }
            }
        }
    }

    @objc private func activation(_ note: Notification) {
        guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
        if app.processIdentifier != getpid(), app.activationPolicy == .regular {
            lastWork = app
            intended = nil
        } else if app.processIdentifier == getpid(), let previous = lastWork, previous.processIdentifier != getpid() {
            intended = WindowTarget(previous)
        }
    }

    @objc private func documentKey(_ note: Notification) {
        guard let window = note.object as? NSWindow, LiveWindow.document(window).bounds != nil else { return }
        intended = WindowTarget(app: .current, window: .document(window))
        lastWork = .current
    }

    @objc private func screenChanged() {
        presentation.cancel()
        generation += 1
        outline(nil)
        screenTask?.cancel()
        screenTask = Task { @MainActor [weak self] in
            do { try await Task.sleep(for: .milliseconds(750)) } catch { return }
            guard let self else { return }
            self.refresh()
            if !self.presenting {
                let screens = self.areas
                for entry in self.undoFrames {
                    if let frame = entry.target.bounds, !screens.contains(where: { $0.intersects(frame) }) {
                        if !entry.target.window.place(Placement.fit(frame, in: screens), from: frame) {
                            self.feedback = "A window could not return to this display."
                        }
                    }
                }
                self.projects.changedScreens()
            }
        }
    }

    func prepare() {
        if let app = NSWorkspace.shared.frontmostApplication, app.processIdentifier != getpid() {
            lastWork = app
            intended = WindowTarget(app)
        } else if let current = WindowTarget(NSRunningApplication.current) {
            intended = current
            lastWork = .current
        }
        if intended?.bounds == nil { intended = nil }
        if !presenting && intended != nil && intended != target {
            selected = nil
            target = nil
        }
        selectionGeneration = generation
    }

    func dismiss() {
        if projectVisible { projects.clear() }
        outline(nil)
        recordingKey = nil
        choices = []
        titles = []
        target = nil
        selected = nil
    }

    func bind(_ action: WindowLayout, _ key: WindowBinding?, save: Bool = true) {
        guard let index = WindowLayout.allCases.firstIndex(of: action),
              register?(UInt32(index), key?.code ?? UInt32.max, key?.modifiers ?? 0) == true else {
            message = "Shortcut unavailable. Choose another."
            return
        }
        bindings[action.rawValue] = key
        if save, let data = try? JSONEncoder().encode(bindings) { UserDefaults.standard.set(data, forKey: "BrainzLayoutKeys") }
        message = key?.label ?? "Shortcut cleared"
        recordingKey = nil
    }

    func shortcut(_ index: Int) {
        guard WindowLayout.allCases.indices.contains(index) else { return }
        let action = WindowLayout.allCases[index]
        guard bindings[action.rawValue] != nil else { return }
        if presenting { return }
        if action == .undo { undoLayout(); return }
        outline(nil)
        let app = NSWorkspace.shared.frontmostApplication
        guard let focus = WindowTarget(app) else {
            target = nil
            selected = nil
            intended = nil
            lastWork = app
            projectVisible = false
            presentationVisible = false
            shelf?.tab = .windows
            shelf?.show()
            feedback = "Click a window first, then press the shortcut."
            return
        }
        target = focus
        selected = focus.app
        selectionGeneration = generation
        arrange(action)
    }

    var areas: [CGRect] {
        NSScreen.screens.map { LiveWindow.flip($0.visibleFrame) }.reduce(into: []) { result, area in
            if !result.contains(area) { result.append(area) }
        }
    }

    func outline(_ action: WindowLayout?) {
        preview?.orderOut(nil)
        guard let action, let frame = target?.bounds, let screen = WindowLayout.display(for: frame, in: areas) else { return }
        showOutline(action.frame(in: screen, current: frame))
    }

    func showOutline(_ rect: CGRect) {
        if preview == nil {
            let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            panel.isOpaque = false
            panel.backgroundColor = .clear
            panel.ignoresMouseEvents = true
            panel.level = .floating
            panel.sharingType = .none
            panel.contentView = NSHostingView(rootView: RoundedRectangle(cornerRadius: 9).strokeBorder(Color.accentColor, lineWidth: 2))
            preview = panel
        }
        preview?.setFrame(LiveWindow.flip(rect), display: true)
        preview?.orderFrontRegardless()
    }

    @Published fileprivate var plan = Arrangement<PaneApp>()
    @Published var feedback = ""
    @Published private var accessHint = ""

    var instruction: String {
        if !feedback.isEmpty { return feedback }
        if !accessHint.isEmpty { return accessHint }
        if plan.panes.contains(where: { $0 != nil }) { return "Drag panes to swap them." }
        if let target, let app = target.app.localizedName { return "Drag apps above or center " + app + "." }
        return "Drag apps into the layout above."
    }

    private func updateHint() {
        let apps = plan.panes.compactMap { $0?.app }
        var names: [String] = []
        for app in apps where !WindowAccess.allowed([app]) {
            if let name = app.localizedName, !names.contains(name) { names.append(name) }
        }
        if names.isEmpty { accessHint = "" }
        else if #available(macOS 27.3, *) {
            accessHint = "Brainz will ask to control " + ListFormatter.localizedString(byJoining: names) + "."
        } else {
            accessHint = "macOS will ask for Accessibility access."
        }
    }

    func changeLayout(_ style: Tiling) {
        plan.change(style)
        feedback = ""
        updateHint()
    }
    /// Keep the display's number, not its NSScreen. An old NSScreen reports the
    /// size from before a monitor was connected or its resolution changed.
    @Published private var displayNumber: CGDirectDisplayID?
    private var pickedDisplay = false
    var display: NSScreen? { NSScreen.screens.first { $0.number == displayNumber } }
    func pick(_ screen: NSScreen) {
        displayNumber = screen.number
        pickedDisplay = true
        feedback = ""
    }
    @Published fileprivate var screens: [NSScreen] = []
    @Published var undoFrames: [Move<WindowTarget>] = []
    var canUndo: Bool { !undoFrames.isEmpty }

    func refresh(preferred: NSRunningApplication? = nil) {
        trusted = AXIsProcessTrusted()

        screens = NSScreen.screens
        if display == nil { pickedDisplay = false }
        if !pickedDisplay {
            let beside = intended?.bounds.flatMap { WindowLayout.display(for: $0, in: areas) }
            displayNumber = (screens.first { Tiling.ultrawide($0.visibleFrame.size) }
                ?? screens.first { LiveWindow.flip($0.visibleFrame) == beside } ?? NSScreen.main ?? screens.first)?.number
        }
        if !configured, let display {
            configured = true
            if Tiling.ultrawide(display.visibleFrame.size) { changeLayout(.desk) }
        }
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [[String: Any]] ?? []
        var seen: Set<pid_t> = []
        apps = windows.compactMap { info in
            guard info[kCGWindowLayer as String] as? Int == 0,
                  let pid = info[kCGWindowOwnerPID as String] as? pid_t, seen.insert(pid).inserted,
                  let app = NSRunningApplication(processIdentifier: pid), app.activationPolicy == .regular else { return nil }
            return app
        }
        if apps.isEmpty {
            apps = NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular && !$0.isHidden }
        }
        if selected == nil { select(intended?.app ?? lastWork, exact: intended, automatic: true) }
        if feedback.hasPrefix("Allow access") { feedback = "" }
        updateHint()
    }

    func requestAccess(_ apps: [NSRunningApplication]) -> String? {
        let missing = apps.filter { !WindowAccess.allowed([$0]) }
        guard !missing.isEmpty else { return nil }
        let names = missing.compactMap(\.localizedName).joined(separator: ", ")
        if missing.contains(where: { $0.bundleIdentifier == nil }) { return "No app identifier for \(names)." }
        if WindowAccess.allowed(missing, prompt: true) { return nil }
        return "Allow access to \(names), then try again."
    }

    func arrangePlan() {
        guard !working else { return }
        guard let display else {
            refresh()
            feedback = "Display changed. Check your layout."
            return
        }
        let items = plan.panes.compactMap { $0 }
        guard !items.isEmpty else { return }
        if let gone = items.first(where: { $0.app.isTerminated }) {
            feedback = "\(gone.name) quit. Choose another app."
            return
        }
        if let issue = requestAccess(items.map(\.app)) { feedback = issue; return }
        updateHint()
        var moves: [(pane: Int, change: Change)] = []
        for (index, pane) in plan.panes.enumerated() {
            guard let pane else { continue }
            let candidates = pane.window.map { [$0] } ?? WindowTarget.windows(pane.app)
            if candidates.count > 1 { feedback = "Click the pane to choose a \(pane.name) window."; return }
            guard let live = candidates.first, let original = live.bounds else {
                feedback = "Open a window in \(pane.name) first."
                return
            }
            let target = WindowTarget(app: pane.app, window: live)
            guard !moves.contains(where: { $0.change.target == target }) else {
                feedback = "Choose different windows in \(pane.name)."
                return
            }
            moves.append((index, Change(target: target, before: original, after: original)))
        }
        let style = plan.style, ratio = plan.ratio, area = LiveWindow.flip(display.visibleFrame)
        feedback = "Arranging…"
        Task { await lay(moves, style: style, ratio: ratio, in: area) }
    }

    /// Wait for a window to reach its place. Some apps resize a moment after they
    /// accept the request, and some stop at their own minimum size.
    private func settle(_ target: WindowTarget, near goal: CGRect) async -> CGRect? {
        var last = target.bounds
        var calm = 0
        for _ in 0..<14 {
            if let last, Placement.close(last, goal) { return last }
            try? await Task.sleep(for: .milliseconds(30))
            let now = target.bounds
            calm = now == last ? calm + 1 : 0
            last = now
            if calm == 4 { break }
        }
        return last
    }

    /// Place every window, learn which ones have a minimum size, and share the
    /// remaining room among the others until the whole layout fits the display.
    func lay(_ moves: [(pane: Int, change: Change)], style: Tiling, ratio: CGFloat, in area: CGRect) async {
        guard !working, !moves.isEmpty else { return }
        working = true
        defer { working = false }
        let stamp = generation
        let calmed = WindowTarget.calm(moves.map(\.change.target.app))
        defer { calmed.forEach { WindowTarget.setEnhanced($0, true) } }
        let first = style.frames(in: area, ratio: ratio)
        var least = first.map { _ in CGSize.zero }
        // Don't squeeze an app below a readable size to make room for another.
        for move in moves {
            least[move.pane] = CGSize(width: min(320, first[move.pane].width), height: min(200, first[move.pane].height))
        }
        var goals = first
        var actual: [Int: CGRect] = [:]
        var roomy: Set<Int> = []
        for _ in 0..<5 {
            var learned = false
            for move in moves {
                guard generation == stamp else { feedback = "Display changed. Check your layout."; return }
                if let now = move.change.target.bounds, !Placement.close(now, goals[move.pane]) {
                    _ = move.change.target.window.place(goals[move.pane], from: now)
                }
            }
            for move in moves {
                let goal = goals[move.pane], target = move.change.target
                var now = await settle(target, near: goal)
                if let frame = now, !Placement.close(frame, goal),
                   abs(frame.minX - goal.minX) > 2 || abs(frame.minY - goal.minY) > 2
                    // A window arriving from a smaller display can keep that display's size.
                    || frame.width < goal.width - 40 || frame.height < goal.height - 40 {
                    _ = target.window.place(goal, from: frame)
                    now = await settle(target, near: goal)
                }
                actual[move.pane] = now
                // Only a window that moved tells us its real minimum.
                guard let now, abs(now.minX - goal.minX) <= 2 || abs(now.maxX - area.maxX) <= 2 else { continue }
                if now.width > goal.width + 2, now.width > least[move.pane].width {
                    least[move.pane].width = now.width
                    learned = true
                }
                if now.height > goal.height + 2, now.height > least[move.pane].height {
                    least[move.pane].height = now.height
                    learned = true
                }
                if now.width > goal.width + 2 || now.height > goal.height + 2 { roomy.insert(move.pane) }
            }
            guard learned else { break }
            goals = style.frames(in: area, ratio: ratio, least: least)
        }
        guard generation == stamp else { feedback = "Display changed. Check your layout."; return }
        var stuck: [String] = [], changes: [Change] = []
        for move in moves {
            let goal = goals[move.pane], name = move.change.target.app.localizedName ?? "a window"
            guard let now = actual[move.pane], area.insetBy(dx: -3, dy: -3).contains(now),
                  Placement.close(CGRect(origin: now.origin, size: goal.size), goal, tolerance: 24) else {
                stuck.append(name)
                if let now = actual[move.pane], now != move.change.before {
                    changes.append(Change(target: move.change.target, before: move.change.before, after: now))
                }
                continue
            }
            if now != move.change.before { changes.append(Change(target: move.change.target, before: move.change.before, after: now)) }
        }
        if !changes.isEmpty {
            undoFrames = changes
            previousFocus = intended
            lastSwap = nil
            for change in changes { history.remember(change.target.window, from: change.before, to: change.after) }
        }
        for move in moves { move.change.target.window.raise() }
        let overlap = moves.contains { a in
            moves.contains { b in a.pane < b.pane && goals[a.pane].intersection(goals[b.pane]).width > 2
                && goals[a.pane].intersection(goals[b.pane]).height > 2 }
        }
        func list(_ names: [String]) -> String { ListFormatter.localizedString(byJoining: Array(Set(names)).sorted()) }
        let wide = moves.filter { roomy.contains($0.pane) }.compactMap(\.change.target.app.localizedName)
        feedback = !stuck.isEmpty ? "Couldn’t place \(list(stuck)). Try again or choose another window."
            : overlap ? "These apps need more room than this display has, so they overlap a little."
            : wide.isEmpty ? "Layout applied" : "Layout applied, with extra room for \(list(wide))."
        message = feedback
    }

    typealias Change = Move<WindowTarget>

    @discardableResult
    func perform(_ moves: [Change], atomic: Bool = false, remember: Bool = true, focus: WindowTarget? = nil) -> Int {
        guard !working, !moves.isEmpty else { return moves.count }
        working = true
        defer { working = false }
        let stamp = generation
        let screens = areas
        let result = Placement.execute(moves, atomic: atomic, accept: { actual, change in
            // An app at its minimum size, sitting where it was asked to go.
            guard !atomic, let area = WindowLayout.display(for: change.after, in: screens) else { return false }
            return actual.width >= change.after.width - 2 && actual.height >= change.after.height - 2
                && Placement.close(actual, Placement.anchor(actual.size, to: change.after, in: area), tolerance: 3)
        }, read: { $0.bounds }, write: { change in
            guard self.generation == stamp, self.areas == screens, change.target.bounds == change.before else { return false }
            let window = change.target.window
            guard window.place(change.after, from: change.before) else { return false }
            if let actual = change.target.bounds, !Placement.close(actual, change.after) {
                var retry = Placement.fit(change.after, in: screens)
                if !atomic, actual.width > change.after.width + 2 || actual.height > change.after.height + 2,
                   let area = WindowLayout.display(for: change.after, in: screens) {
                    retry = Placement.anchor(actual.size, to: change.after, in: area)
                }
                return window.place(retry, from: actual)
            }
            return true
        })
        if remember && !result.changes.isEmpty {
            undoFrames = result.changes
            previousFocus = intended ?? focus
            lastSwap = nil
            for change in result.changes {
                history.remember(change.target.window, from: change.before, to: change.after)
            }
        }
        if result.missed == 0 {
            if let focus { focus.activate() }
            else { for move in moves { move.target.window.raise() } }
        }
        let summary = result.missed == 0 ? "Layout applied" : "Couldn’t move \(result.missed == 1 ? "a window" : "\(result.missed) windows"). Try again."
        feedback = summary
        message = summary
        return result.missed
    }

    func undoLayout() {
        guard canUndo else { return }
        let moves = undoFrames.compactMap { change -> Change? in
            guard change.target.bounds == change.after else { return nil }
            return Change(target: change.target, before: change.after, after: Placement.fit(change.before, in: areas))
        }
        let skipped = undoFrames.count - moves.count + perform(moves, remember: false)
        for move in moves where move.target.bounds == move.after { history.forget(move.target.window) }
        if let previousFocus, previousFocus.bounds != nil, !moves.isEmpty { previousFocus.activate() }
        undoFrames = []
        lastSwap = nil
        feedback = skipped == 0 ? "Layout restored" : "Skipped \(skipped) changed or unavailable."
        message = feedback
    }

    fileprivate func assign(_ item: PaneApp?, at index: Int) {
        feedback = ""
        plan.assign(item, to: index)
        updateHint()
    }

    func choosePaneWindow(_ index: Int, choice: Int) {
        guard let selected, choices.indices.contains(choice) else { return }
        assign(PaneApp(app: selected, window: choices[choice], title: titles[choice]), at: index)
    }

    func select(_ app: NSRunningApplication?, exact: WindowTarget? = nil, automatic: Bool = false) {
        selected = app
        target = nil
        choices = []
        titles = []
        selectionGeneration = generation
        if let app {
            choices = WindowTarget.windows(app)
            titles = choices.enumerated().map { index, window in
                let name = window.title
                return name.isEmpty ? "Window \(index + 1)" : name
            }
            if let exact, choices.contains(exact.window) { target = exact }
            else if !automatic && choices.count == 1 { chooseWindow(0); return }
        }
        message = selectedIndex.map { titles[$0] } ?? "Choose window"
    }

    func chooseWindow(_ index: Int) {
        guard let selected, choices.indices.contains(index) else { return }
        target = WindowTarget(app: selected, window: choices[index])
        selectionGeneration = generation
        message = titles[index]
    }

    func arrange(_ layout: WindowLayout) {
        outline(nil)
        defer { feedback = message }
        if layout == .undo { undoLayout(); return }
        guard let selected else { message = "Choose window"; return }
        if let issue = requestAccess([selected]) { message = issue; return }
        guard let target, let current = target.bounds, selectionGeneration == generation,
              let screen = WindowLayout.display(for: current, in: areas) else {
            select(selected, automatic: true)
            message = "Choose window"
            return
        }
        let next: CGRect
        if layout == .restore || (layout == .fill && Placement.close(current, screen)) {
            guard let saved = history.original(for: target.window) else { message = "No previous frame"; return }
            next = Placement.fit(saved, in: areas)
        } else {
            next = layout.frame(in: screen, current: current)
        }
        if layout == .bring {
            if Placement.close(current, next) {
                if lastSwap == target && undoFrames.count == 2 && undoFrames.allSatisfy({ $0.target.bounds == $0.after }) { undoLayout() }
                return
            }
            if let partner = centerOccupant(next, except: target), let other = partner.bounds {
                exchange(target, current, partner, other)
                if target.bounds == other { lastSwap = target; recentCenter = target }
                return
            }
        }
        if perform([Change(target: target, before: current, after: next)], focus: target) == 0 {
            if layout == .bring || layout == .middleHalf { recentCenter = target }
            if layout == .restore { history.forget(target.window) }
        }
    }

    private func exchange(_ first: WindowTarget, _ a: CGRect, _ second: WindowTarget, _ b: CGRect) {
        perform([Change(target: first, before: a, after: b), Change(target: second, before: b, after: a)],
                atomic: true, focus: first)
    }

    private func centerOccupant(_ center: CGRect, except target: WindowTarget) -> WindowTarget? {
        if let recentCenter, recentCenter != target, let rect = recentCenter.bounds, Placement.close(rect, center) { return recentCenter }
        let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        let pids = Set(rows.compactMap { row -> pid_t? in
            guard row[kCGWindowLayer as String] as? Int == 0, let dict = row[kCGWindowBounds as String] as? NSDictionary,
                  let frame = CGRect(dictionaryRepresentation: dict), Placement.close(frame, center) else { return nil }
            return row[kCGWindowOwnerPID as String] as? pid_t
        })
        guard pids.count == 1, let pid = pids.first, let app = NSRunningApplication(processIdentifier: pid) else { return nil }
        let matches = WindowTarget.windows(app).filter { $0 != target.window && $0.bounds.map { Placement.close($0, center) } == true }
        guard matches.count == 1, let window = matches.first else { return nil }
        return WindowTarget(app: app, window: window)
    }
}

struct KeyRecorder: NSViewRepresentable {
    let record: (WindowBinding?) -> Void
    class Field: NSView {
        var record: ((WindowBinding?) -> Void)?
        override var acceptsFirstResponder: Bool { true }
        override func keyDown(with event: NSEvent) {
            if event.keyCode == kVK_Escape { record?(nil); return }
            let flags = event.modifierFlags
            var modifiers: UInt32 = 0
            var label = ""
            for (flag, value, name) in [(NSEvent.ModifierFlags.control, controlKey, "⌃"), (.option, optionKey, "⌥"),
                                         (.shift, shiftKey, "⇧"), (.command, cmdKey, "⌘")] where flags.contains(flag) {
                modifiers |= UInt32(value)
                label += name
            }
            let arrows = [123: "←", 124: "→", 125: "↓", 126: "↑", 36: "↩", 49: "Space"]
            label += arrows[Int(event.keyCode)] ?? event.charactersIgnoringModifiers?.uppercased() ?? "Key"
            record?(WindowBinding(code: UInt32(event.keyCode), modifiers: modifiers, label: label))
        }
    }
    func makeNSView(context: Context) -> Field {
        let field = Field()
        field.record = record
        DispatchQueue.main.async { field.window?.makeFirstResponder(field) }
        return field
    }
    func updateNSView(_ view: Field, context: Context) { view.record = record }
}

struct WindowsView: View {
    @Environment(\.colorScheme) private var scheme
    private var colors: ToolColors { ToolColors(scheme: scheme) }
    @ObservedObject var manager: WindowManager
    @Stored private var bindingAction = WindowLayout.bring
    @Stored private var settings = false

    @Stored private var dropIndex: Int?
    @Stored private var pickerIndex: Int?
    @Stored private var dragID = UUID().uuidString
    @Stored private var resizing = false

    var body: some View {
        if manager.presentationVisible || manager.presenting {
            PresentView(manager: manager, session: manager.presentation)
        } else if manager.projectVisible {
            ProjectLayoutView(session: manager.projects, manager: manager)
        } else {
            manual
        }
    }

    private var manual: some View {
        VStack(spacing: 11) {
            HStack {
                Menu {
                    ForEach(manager.screens, id: \.self) { screen in
                        Button(screen.localizedName) { manager.pick(screen) }
                    }
                } label: {
                    Label(manager.display?.localizedName ?? "Display", systemImage: "display").lineLimit(1)
                }.menuStyle(.borderlessButton).fixedSize().accessibilityLabel("Display to arrange")
                Spacer()
                Button { settings.toggle() } label: { Image(systemName: "keyboard") }
                    .buttonStyle(.plain).accessibilityLabel("Window shortcuts")
                    .popover(isPresented: $settings) { shortcuts }
            }.frame(height: 26)
            presets
            canvas
            tray
            Divider()
            footer
        }
        .onAppear { manager.refresh() }
        .onExitCommand {
            manager.shelf?.hide()
            manager.dismiss()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            manager.refresh()
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)) { _ in
            manager.refresh()
        }
    }

    private var presets: some View {
        HStack(spacing: 5) {
            ForEach(Tiling.choices(for: manager.display?.visibleFrame.size ?? CGSize(width: 16, height: 10)), id: \.self) { style in
                let selected = manager.plan.style == style
                Button {
                    manager.changeLayout(style)
                    pickerIndex = nil
                } label: {
                    Canvas { context, size in
                        for frame in style.frames(in: CGRect(origin: .zero, size: size)) {
                            let path = Path(roundedRect: frame.insetBy(dx: 1, dy: 1), cornerRadius: 1.8)
                            context.fill(path, with: .color(selected ? colors.accent : .secondary))
                        }
                    }.frame(width: 28, height: 19)
                        .frame(maxWidth: .infinity).frame(height: 32)
                        .background(selected ? colors.wash : Color.primary.opacity(0.055),
                                    in: RoundedRectangle(cornerRadius: 7))
                        .contentShape(Rectangle())
                }.buttonStyle(.plain).help(style.rawValue).accessibilityLabel(style.rawValue)
                    .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
    }

    private var canvas: some View {
        GeometryReader { geometry in
            // Draw the display in its own proportions, so a pane looks as wide as it will be.
            let screen = manager.display?.visibleFrame.size ?? CGSize(width: 16, height: 10)
            let scale = min(geometry.size.width / screen.width, geometry.size.height / screen.height)
            let size = CGSize(width: max(screen.width * scale, min(300, geometry.size.width)), height: screen.height * scale)
            let board = CGRect(x: (geometry.size.width - size.width) / 2, y: (geometry.size.height - size.height) / 2,
                               width: size.width, height: size.height)
            let area = board.insetBy(dx: 6, dy: 6)
            let frames = manager.plan.style.frames(in: area, ratio: manager.plan.ratio)
            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 14)
                    .fill(LinearGradient(colors: [Color(red: 0.24, green: 0.21, blue: 0.18),
                                                  Color(red: 0.17, green: 0.16, blue: 0.15)],
                                         startPoint: .topLeading, endPoint: .bottomTrailing))
                    .frame(width: board.width, height: board.height).position(x: board.midX, y: board.midY)
                ForEach(Array(frames.enumerated()), id: \.offset) { index, frame in
                    pane(index, frame: frame)
                        .frame(width: frame.width - 6, height: frame.height - 6)
                        .position(x: frame.midX, y: frame.midY)
                }
                if manager.plan.style.adjustable {
                    let centered = manager.plan.style.centered
                    ForEach(Array((centered ? [frames[0].maxX, frames[1].maxX] : [frames[0].maxX]).enumerated()), id: \.offset) { side, x in
                        Capsule().fill(Color.white.opacity(0.65)).frame(width: 3, height: 27)
                            .frame(width: 14, height: area.height).contentShape(Rectangle())
                            .position(x: x, y: area.midY)
                            .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .named("layout"))
                                .onChanged { value in
                                    resizing = true
                                    manager.feedback = ""
                                    let place = (value.location.x - area.minX) / area.width
                                    manager.plan.resize(!centered ? place : side == 0 ? 1 - 2 * place : 2 * place - 1)
                                }.onEnded { _ in resizing = false })
                            .accessibilityLabel(centered ? "Center width" : "Pane width")
                            .accessibilityAdjustableAction { direction in
                                manager.plan.resize(manager.plan.ratio + (direction == .increment ? 0.05 : -0.05))
                            }
                    }
                    if resizing {
                        Text("\(Int((manager.plan.ratio * 100).rounded()))%")
                            .font(Brand.font(10)).monospacedDigit().padding(5).background(.black.opacity(0.7), in: Capsule())
                            .foregroundStyle(.white).position(x: centered ? area.midX : frames[0].maxX, y: board.minY + 22)
                            .allowsHitTesting(false)
                    }
                }
            }.coordinateSpace(name: "layout")
        }.frame(height: 176)
    }

    private func pane(_ index: Int, frame: CGRect) -> some View {
        let item = manager.plan.panes[index]
        let highlighted = dropIndex == index
        let shape = RoundedRectangle(cornerRadius: 8)
        return ZStack {
            shape.fill(highlighted ? colors.accent.opacity(0.42) : .white.opacity(item == nil ? 0.055 : 0.14))
            shape.strokeBorder(.white.opacity(highlighted ? 1 : 0.38),
                               style: StrokeStyle(lineWidth: highlighted ? 2 : 1, dash: item == nil ? [5, 4] : []))
            if let item {
                VStack(spacing: 3) {
                    appIcon(item.app, size: frame.height < 100 ? 27 : 40)
                    Text(item.title ?? item.name).font(Brand.font(12, .medium)).lineLimit(1)
                }.padding(.horizontal, 9).frame(maxWidth: .infinity, maxHeight: .infinity)
                    .contentShape(Rectangle()).onTapGesture { showChoices(index) }
                    .draggable("\(dragID):pane:\(index)") { appIcon(item.app, size: 38) }
                    .overlay(alignment: .topTrailing) {
                        Button { manager.assign(nil, at: index) } label: {
                            Image(systemName: "xmark.circle.fill").foregroundStyle(.white.opacity(0.65)).padding(7)
                        }.buttonStyle(.plain).help("Remove \(item.name)")
                    }
            } else {
                Button { showChoices(index) } label: {
                    VStack(spacing: 5) {
                        Image(systemName: "plus.circle").font(.system(size: 19))
                        Text(highlighted ? "Release here" : "Drop app").font(Brand.font(12, .medium))
                    }.foregroundStyle(.white.opacity(0.85)).frame(maxWidth: .infinity, maxHeight: .infinity).contentShape(Rectangle())
                }.buttonStyle(.plain).accessibilityLabel("Choose app for pane \(index + 1)")
            }
        }.foregroundStyle(.white)
            .dropDestination(for: String.self) { tokens, _ in
                guard let token = tokens.first else { return false }
                let parts = token.components(separatedBy: ":")
                guard parts.count == 3, parts[0] == dragID, let value = Int(parts[2]) else { return false }
                if parts[1] == "pane", manager.plan.panes.indices.contains(value), let source = manager.plan.panes[value] {
                    manager.assign(source, at: index)
                } else if parts[1] == "app", let app = manager.apps.first(where: { $0.processIdentifier == value }) {
                    manager.assign(PaneApp(app: app), at: index)
                } else { return false }
                return true
            } isTargeted: { inside in
                if inside { dropIndex = index } else if dropIndex == index { dropIndex = nil }
            }
            .popover(isPresented: Binding(get: { pickerIndex == index }, set: { if !$0 { pickerIndex = nil } })) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 4) {
                        if let item, manager.selected == item.app && !manager.titles.isEmpty {
                            Text(item.name).font(Brand.font(13, .semibold))
                            ForEach(Array(manager.titles.enumerated()), id: \.offset) { choice, title in
                                Button(title) { manager.choosePaneWindow(index, choice: choice); pickerIndex = nil }
                                    .lineLimit(1).buttonStyle(.plain).padding(.vertical, 3)
                            }
                            Divider()
                        }
                        Text("Choose app").font(Brand.font(13, .semibold))
                        ForEach(manager.apps, id: \.processIdentifier) { app in
                            Button {
                                manager.assign(PaneApp(app: app), at: index)
                                pickerIndex = nil
                            } label: {
                                HStack {
                                    appIcon(app, size: 22)
                                    Text(app.localizedName ?? "Application").lineLimit(1)
                                    Spacer()
                                }.contentShape(Rectangle())
                            }.buttonStyle(.plain)
                        }
                    }.padding(12)
                }.frame(width: 235, height: 230)
            }
    }

    private func showChoices(_ index: Int) {
        if let item = manager.plan.panes[index] { manager.select(item.app) }
        pickerIndex = index
    }

    @ViewBuilder private func appIcon(_ app: NSRunningApplication, size: CGFloat) -> some View {
        if let icon = app.icon {
            Image(nsImage: icon).resizable().frame(width: size, height: size)
        } else {
            Image(systemName: "macwindow").frame(width: size, height: size)
        }
    }

    private var tray: some View {
        HStack(spacing: 4) {
            ForEach(manager.apps.prefix(6), id: \.processIdentifier) { app in
                VStack(spacing: 3) {
                    appIcon(app, size: 33)
                    Text(app.localizedName ?? "App").font(Brand.font(10.5)).lineLimit(1).truncationMode(.tail)
                }.frame(width: 59, height: 54).contentShape(Rectangle())
                    .onTapGesture {
                        if let empty = manager.plan.panes.firstIndex(where: { $0 == nil }) {
                            manager.assign(PaneApp(app: app), at: empty)
                        } else { manager.feedback = "Drag onto a pane to replace it." }
                    }
                    .draggable("\(dragID):app:\(app.processIdentifier)") { appIcon(app, size: 38) }
                    .help("Drag \(app.localizedName ?? "app") to a pane")
            }
            Spacer(minLength: 0)
            Button {
                showChoices(manager.plan.panes.firstIndex(where: { $0 == nil }) ?? 0)
            } label: {
                VStack(spacing: 3) {
                    Image(systemName: "ellipsis.circle").font(.system(size: 20)).frame(height: 33)
                    Text("All apps").font(Brand.font(10.5))
                }.frame(width: 54, height: 54)
            }.buttonStyle(.plain).foregroundStyle(.secondary)
        }.frame(height: 54)
    }

    private var footer: some View {
        HStack(spacing: 9) {
            Text(manager.instruction).help(manager.instruction)
                .font(Brand.font(12)).foregroundStyle(.secondary).lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            if manager.feedback.hasPrefix("Allow access") {
                Button("Settings…") { WindowAccess.settings() }.help("Open Accessibility settings for Brainz")
            }
            if manager.canUndo { Button("Undo") { manager.undoLayout() } }
            if manager.plan.panes.allSatisfy({ $0 == nil }) {
                if manager.target != nil { Button("Bring to Center") { manager.arrange(.bring) } }
            }
            else { Button("Apply layout") { manager.arrangePlan() }.buttonStyle(ToolAction()) }
        }.frame(height: 34)
    }

    private var shortcuts: some View {
        VStack(alignment: .leading, spacing: 10) {
            Picker("Action", selection: $bindingAction) {
                ForEach(WindowLayout.allCases, id: \.self) { action in Text(action.rawValue).tag(action) }
            }
            HStack {
                Text(manager.bindings[bindingAction.rawValue]?.label ?? "Unassigned")
                Spacer()
                Button("Record") { manager.recordingKey = bindingAction }
                Button("Clear") { manager.bind(bindingAction, nil) }
            }
            if let action = manager.recordingKey {
                Text("Press a shortcut or Escape").overlay(KeyRecorder { binding in
                    if let binding { manager.bind(action, binding) } else { manager.recordingKey = nil }
                })
            }
            Text(manager.message).font(Brand.font(10))
        }.padding(14).frame(width: 315).onDisappear { manager.recordingKey = nil }
    }
}
