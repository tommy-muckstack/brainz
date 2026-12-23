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

    static func execute<Key>(_ plan: [Move<Key>], atomic: Bool,
                             read: (Key) -> CGRect?, write: (Move<Key>) -> Bool) -> (changes: [Move<Key>], missed: Int) {
        var changes: [Move<Key>] = []
        var missed = 0
        if atomic && !plan.allSatisfy({ read($0.target) == $0.before }) { return ([], plan.count) }
        for move in plan where move.before != move.after {
            if read(move.target) == move.before {
                let success = write(move)
                if let actual = read(move.target) {
                    if actual != move.before { changes.append(Move(target: move.target, before: move.before, after: actual)) }
                    if success && close(actual, move.after) { continue }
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
    case desk = "25 / 50 / 25", split = "Side by side", wide = "Wide left", narrow = "Wide right", columns = "Thirds"
    case rows = "Top and bottom", stack = "Stack right", grid = "Quarters", full = "One window"

    var ratio: CGFloat { self == .wide ? 2 / 3 : self == .narrow ? 1 / 3 : 0.5 }
    var adjustable: Bool { self != .desk && self != .columns && self != .full && self != .rows }

    func frames(in area: CGRect, ratio: CGFloat? = nil) -> [CGRect] {
        let x = area.minX + (area.width * (ratio ?? self.ratio)).rounded()
        let y = area.minY + (area.height / 2).rounded()
        func column(_ left: CGFloat, _ right: CGFloat) -> CGRect {
            CGRect(x: left, y: area.minY, width: right - left, height: area.height)
        }
        func halves(_ box: CGRect) -> [CGRect] {
            [CGRect(x: box.minX, y: box.minY, width: box.width, height: y - box.minY),
             CGRect(x: box.minX, y: y, width: box.width, height: box.maxY - y)]
        }
        let left = column(area.minX, x), right = column(x, area.maxX)
        switch self {
        case .split, .wide, .narrow: return [left, right]
        case .desk: return [WindowLayout.outerLeft, .middleHalf, .outerRight].map { $0.frame(in: area, current: area) }
        case .columns: return [WindowLayout.first, .middle, .last].map { $0.frame(in: area, current: area) }
        case .rows: return halves(area)
        case .stack: return [left] + halves(right)
        case .grid:
            let a = halves(left), b = halves(right)
            return [a[0], b[0], a[1], b[1]]
        case .full: return [area]
        }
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
    @Published var swap: WindowTarget?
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
        swap = nil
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
        swap = nil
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
        swap = nil
        outline(nil)
        let app = NSWorkspace.shared.frontmostApplication
        guard let focus = WindowTarget(app) else {
            target = nil
            selected = nil
            intended = nil
            lastWork = app
            projectVisible = false
            presentationVisible = false
            single = true
            shelf?.tab = .windows
            shelf?.show()
            message = "Choose window"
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
    @Published var single = false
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
    @Published fileprivate var display: NSScreen?
    @Published fileprivate var screens: [NSScreen] = []
    @Published var undoFrames: [Move<WindowTarget>] = []
    var canUndo: Bool { !undoFrames.isEmpty }

    func refresh(preferred: NSRunningApplication? = nil) {
        trusted = AXIsProcessTrusted()

        screens = NSScreen.screens
        if !screens.contains(where: { $0 == display }) {
            display = screens.first { $0.visibleFrame.width > 2.6 * $0.visibleFrame.height } ?? NSScreen.main ?? screens.first
        }
        if !configured, let display {
            configured = true
            if display.visibleFrame.width > 2.6 * display.visibleFrame.height { changeLayout(.desk) }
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
        guard let display, NSScreen.screens.contains(display) else {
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
        let frames = plan.style.frames(in: LiveWindow.flip(display.visibleFrame), ratio: plan.ratio)
        var moves: [Change] = []
        for (pane, frame) in zip(plan.panes, frames) {
            guard let pane else { continue }
            let candidates = pane.window.map { [$0] } ?? WindowTarget.windows(pane.app)
            if candidates.count > 1 { feedback = "Click the pane to choose a \(pane.name) window."; return }
            guard let live = candidates.first, let original = live.bounds else {
                feedback = "Open a window in \(pane.name) first."
                return
            }
            let destination = WindowTarget(app: pane.app, window: live)
            guard !moves.contains(where: { $0.target == destination }) else {
                feedback = "Choose different windows in \(pane.name)."
                return
            }
            moves.append(Change(target: destination, before: original, after: frame))
        }
        perform(moves)
    }

    typealias Change = Move<WindowTarget>

    @discardableResult
    func perform(_ moves: [Change], atomic: Bool = false, remember: Bool = true, focus: WindowTarget? = nil) -> Int {
        guard !working, !moves.isEmpty else { return moves.count }
        working = true
        defer { working = false }
        let stamp = generation
        let screens = areas
        let result = Placement.execute(moves, atomic: atomic, read: { $0.bounds }, write: { change in
            guard self.generation == stamp, self.areas == screens, change.target.bounds == change.before else { return false }
            let window = change.target.window
            guard window.place(change.after, from: change.before) else { return false }
            if let actual = change.target.bounds, !Placement.close(actual, change.after) {
                let retry = Placement.fit(change.after, in: screens)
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
        let summary = result.missed == 0 ? "Layout applied" : "Couldn’t fit \(result.missed). Try a wider pane."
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

    func beginSwap() {
        guard let target, target.bounds != nil else { message = "Choose window"; return }
        swap = target
        outline(nil)
        message = "Choose the second window"
    }

    func arrange(_ layout: WindowLayout) {
        outline(nil)
        if layout == .undo { undoLayout(); return }
        guard let selected else { message = "Choose window"; return }
        if let issue = requestAccess([selected]) { message = issue; return }
        guard let target, let current = target.bounds, selectionGeneration == generation,
              let screen = WindowLayout.display(for: current, in: areas) else {
            select(selected, automatic: true)
            message = "Choose window"
            return
        }
        if let swap {
            guard swap != target, let other = swap.bounds else { message = "Choose another window"; return }
            self.swap = nil
            exchange(swap, other, target, current)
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
    @Stored private var hovered: WindowLayout?
    @FocusState private var keyboardLayout: WindowLayout?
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
                Picker("Mode", selection: $manager.single) {
                    Text("Arrange").tag(false)
                    Text("Single window").tag(true)
                }.labelsHidden().pickerStyle(.segmented).frame(width: 208)
                Spacer()
                if !manager.single {
                    Menu {
                        ForEach(manager.screens, id: \.self) { screen in
                            Button(screen.localizedName) { manager.display = screen; manager.feedback = "" }
                        }
                    } label: {
                        Label(manager.display?.localizedName ?? "Display", systemImage: "display").lineLimit(1)
                    }.menuStyle(.borderlessButton).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: 175).help("Choose a display")
                }
            }.frame(height: 26)
            if manager.single {
                singleWindow.onAppear { manager.refresh() }.onDisappear { manager.outline(nil) }
            } else {
                presets
                canvas
                tray
                Divider()
                footer
            }
        }
        .onAppear { manager.refresh() }
        .onExitCommand {
            if manager.swap != nil { manager.swap = nil; manager.message = "Swap cancelled" }
            else { manager.shelf?.hide(); manager.dismiss() }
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
            ForEach(Tiling.allCases, id: \.self) { style in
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
            let area = CGRect(origin: .zero, size: geometry.size).insetBy(dx: 6, dy: 6)
            let frames = manager.plan.style.frames(in: area, ratio: manager.plan.ratio)
            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 14)
                    .fill(LinearGradient(colors: [Color(red: 0.24, green: 0.21, blue: 0.18),
                                                  Color(red: 0.17, green: 0.16, blue: 0.15)],
                                         startPoint: .topLeading, endPoint: .bottomTrailing))
                ForEach(Array(frames.enumerated()), id: \.offset) { index, frame in
                    pane(index, frame: frame)
                        .frame(width: frame.width - 6, height: frame.height - 6)
                        .position(x: frame.midX, y: frame.midY)
                }
                if manager.plan.style.adjustable, let left = frames.first {
                    Capsule().fill(Color.white.opacity(0.65)).frame(width: 3, height: 27)
                        .frame(width: 14, height: area.height).contentShape(Rectangle())
                        .position(x: left.maxX, y: area.midY)
                        .gesture(DragGesture(minimumDistance: 1, coordinateSpace: .named("layout"))
                            .onChanged { value in
                                resizing = true
                                manager.feedback = ""
                                manager.plan.resize((value.location.x - area.minX) / area.width)
                            }.onEnded { _ in resizing = false })
                        .help("Drag to change the split")
                        .accessibilityLabel("Pane width")
                        .accessibilityAdjustableAction { direction in
                            manager.plan.resize(manager.plan.ratio + (direction == .increment ? 0.05 : -0.05))
                        }
                    if resizing {
                        Text("\(Int((manager.plan.ratio * 100).rounded()))%")
                            .font(.caption.monospacedDigit()).padding(5).background(.black.opacity(0.7), in: Capsule())
                            .foregroundStyle(.white).position(x: left.maxX, y: 22).allowsHitTesting(false)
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
                    Text(item.title ?? item.name).font(.system(size: 12, weight: .medium)).lineLimit(1)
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
                        Text(highlighted ? "Release here" : "Drop app").font(.system(size: 12, weight: .medium))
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
                            Text(item.name).font(.headline)
                            ForEach(Array(manager.titles.enumerated()), id: \.offset) { choice, title in
                                Button(title) { manager.choosePaneWindow(index, choice: choice); pickerIndex = nil }
                                    .lineLimit(1).buttonStyle(.plain).padding(.vertical, 3)
                            }
                            Divider()
                        }
                        Text("Choose app").font(.headline)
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
                    Text(app.localizedName ?? "App").font(.system(size: 10.5)).lineLimit(1).truncationMode(.tail)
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
                    Text("All apps").font(.system(size: 10.5))
                }.frame(width: 54, height: 54)
            }.buttonStyle(.plain).foregroundStyle(.secondary)
        }.frame(height: 54)
    }

    private var footer: some View {
        HStack(spacing: 9) {
            Text(manager.instruction).help(manager.instruction)
                .font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
            if manager.feedback.hasPrefix("Allow access") {
                Button("Settings…") { WindowAccess.settings() }.help("Open Accessibility settings for Brainz")
            }
            if manager.canUndo { Button("Undo") { manager.undoLayout() } }
            if manager.plan.panes.allSatisfy({ $0 == nil }) {
                Button(manager.target == nil ? "Choose window…" : "Bring to Center") {
                    manager.single = true
                    if manager.target != nil { manager.arrange(.bring) }
                }.help(manager.selected?.localizedName ?? "Choose window")
            }
            else { Button("Apply layout") { manager.arrangePlan() }.buttonStyle(ToolAction()) }
        }.frame(height: 34)
    }

    private var singleWindow: some View {
        VStack(spacing: 9) {
            HStack(spacing: 8) {
                Menu {
                    if !manager.titles.isEmpty {
                        Section(manager.selected?.localizedName ?? "Windows") {
                            ForEach(Array(manager.titles.enumerated()), id: \.offset) { index, title in
                                Button { manager.chooseWindow(index) } label: {
                                    if manager.selectedIndex == index {
                                        Label(title, systemImage: "checkmark")
                                    } else { Text(title) }
                                }
                            }
                        }
                        Divider()
                    }
                    ForEach(manager.apps, id: \.processIdentifier) { app in
                        Button(app.localizedName ?? "Application") { manager.select(app) }
                    }
                    Divider()
                    Button("Refresh windows") {
                        manager.refresh()
                        manager.select(manager.selected)
                    }
                } label: {
                    HStack(spacing: 5) {
                        if let icon = manager.selected?.icon { Image(nsImage: icon).resizable().frame(width: 16, height: 16) }
                        Text(manager.selected?.localizedName ?? "Choose window").lineLimit(1)
                    }
                }.frame(width: 132).help("Choose an app or one of its windows")
                Text(hovered.map { hint($0) } ?? manager.message)
                    .font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button { manager.arrange(.restore) } label: {
                    Label("Restore", systemImage: "arrow.uturn.backward")
                }.controlSize(.small).disabled(!manager.canRestore)
                    .help(hint(.restore)).onHover { hovered = $0 ? .restore : nil }
            }.frame(height: 28)
            HStack {
                Button("Bring to Center") { manager.arrange(.bring) }.buttonStyle(ToolAction())
                    .onHover { manager.outline($0 ? .bring : nil) }
                Button(manager.swap == nil ? "Swap Windows" : "Confirm swap") {
                    if manager.swap == nil { manager.beginSwap() } else { manager.arrange(.bring) }
                }
                Button("Undo Layout") { manager.undoLayout() }.disabled(!manager.canUndo)
                Spacer()
                Button { settings.toggle() } label: { Image(systemName: "keyboard") }
                    .help("Configure shortcuts").popover(isPresented: $settings) { shortcuts }
            }
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 5), spacing: 5) {
                ForEach(WindowLayout.allCases.dropLast(3), id: \.self) { layout in
                    Button { manager.arrange(layout) } label: {
                        glyph(layout)
                            .frame(maxWidth: .infinity).frame(height: 43)
                            .background(hovered == layout ? colors.wash : Color.primary.opacity(0.055),
                                        in: RoundedRectangle(cornerRadius: 7))
                            .contentShape(Rectangle())
                    }.buttonStyle(.plain).disabled(manager.selected == nil)
                        .accessibilityLabel(layout.rawValue).help(hint(layout))
                        .focused($keyboardLayout, equals: layout)
                        .onHover { hovered = $0 ? layout : nil; manager.outline(hovered ?? keyboardLayout) }
                }
            }.onChange(of: keyboardLayout) { value in manager.outline(value) }
            if manager.swap != nil { Text("Choose a different window, then confirm. Escape cancels.").font(.callout) }
            else if let app = manager.selected, !WindowAccess.allowed([app]) {
                HStack {
                    Text("Allow Brainz to move " + (app.localizedName ?? "these") + " windows.").lineLimit(1)
                    Button("Settings…") { WindowAccess.settings() }
                    Button("Try again") {
                        if let issue = manager.requestAccess([app]) { manager.message = issue }
                        else { manager.select(app) }
                    }
                }.font(.callout)
            }
        }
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
            Text(manager.message).font(.caption)
        }.padding(14).frame(width: 315).onDisappear { manager.recordingKey = nil }
    }

    private func hint(_ layout: WindowLayout) -> String {
        layout.rawValue + (manager.bindings[layout.rawValue].map { "   " + $0.label } ?? "")
    }

    private func glyph(_ layout: WindowLayout) -> some View {
        let area = CGRect(x: 0, y: 0, width: 30, height: 20)
        let tile = layout.frame(in: area, current: CGRect(x: 0, y: 0, width: 16, height: 12)).insetBy(dx: 1.5, dy: 1.5)
        return ZStack(alignment: .topLeading) {
            RoundedRectangle(cornerRadius: 4).strokeBorder(Color.secondary.opacity(0.65), lineWidth: 1.25)
            RoundedRectangle(cornerRadius: 2).fill(Color.accentColor)
                .frame(width: tile.width, height: tile.height).offset(x: tile.minX, y: tile.minY)
        }.frame(width: area.width, height: area.height)
    }
}
