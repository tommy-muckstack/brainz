import AppKit
import Carbon.HIToolbox
import SwiftUI

enum WindowLayout: String, CaseIterable {
    case left = "Left half", right = "Right half", top = "Top half", bottom = "Bottom half", fill = "Maximize"
    case northwest = "Top left", northeast = "Top right", southwest = "Bottom left", southeast = "Bottom right", center = "Center"
    case first = "Left third", middle = "Middle third", last = "Right third", leading = "Left two thirds", trailing = "Right two thirds"
    case restore = "Restore"

    var key: (Int, String) {
        switch self {
        case .left: (kVK_LeftArrow, "←")
        case .right: (kVK_RightArrow, "→")
        case .top: (kVK_UpArrow, "↑")
        case .bottom: (kVK_DownArrow, "↓")
        case .fill: (kVK_Return, "↩")
        case .northwest: (kVK_ANSI_U, "U")
        case .northeast: (kVK_ANSI_I, "I")
        case .southwest: (kVK_ANSI_J, "J")
        case .southeast: (kVK_ANSI_K, "K")
        case .center: (kVK_ANSI_C, "C")
        case .first: (kVK_ANSI_D, "D")
        case .middle: (kVK_ANSI_F, "F")
        case .last: (kVK_ANSI_G, "G")
        case .leading: (kVK_ANSI_E, "E")
        case .trailing: (kVK_ANSI_T, "T")
        case .restore: (kVK_Delete, "⌫")
        }
    }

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
        case .restore: return current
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

    static func display(for rect: CGRect, in areas: [CGRect]) -> CGRect? {
        func overlap(_ area: CGRect) -> CGFloat {
            let intersection = area.intersection(rect)
            return intersection.width * intersection.height
        }
        return areas.max { overlap($0) < overlap($1) }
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

private struct WindowTarget {
    let app: NSRunningApplication
    let window: AXUIElement

    init(app: NSRunningApplication, window: AXUIElement) {
        self.app = app
        self.window = window
    }

    init?(_ application: NSRunningApplication?) {
        guard let application, application.processIdentifier != getpid(), !application.isTerminated else { return nil }
        let root = AXUIElementCreateApplication(application.processIdentifier)
        AXUIElementSetMessagingTimeout(root, 0.25)
        guard let element = root.element(kAXFocusedWindowAttribute) ?? root.element(kAXMainWindowAttribute),
              element.read(kAXMinimizedAttribute) as? Bool != true else { return nil }
        app = application
        window = element
    }

    var fullScreen: Bool { window.read("AXFullScreen") as? Bool == true }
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
    case split = "Side by side", wide = "Wide left", narrow = "Wide right", columns = "Thirds"
    case rows = "Top and bottom", stack = "Stack right", grid = "Quarters", full = "One window"

    var ratio: CGFloat { self == .wide ? 2 / 3 : self == .narrow ? 1 / 3 : 0.5 }
    var adjustable: Bool { self != .columns && self != .full && self != .rows }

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
    var window: AXUIElement?
    var title: String?
    var name: String { app.localizedName ?? "Application" }
    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.app == rhs.app && lhs.window == rhs.window
    }
}

private enum WindowAccess {
    static func allowed(_ applications: [NSRunningApplication], prompt: Bool = false) -> Bool {
        guard !applications.isEmpty else { return false }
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
    @Published private(set) var trusted = false
    @Published private(set) var apps: [NSRunningApplication] = []
    @Published private(set) var selected: NSRunningApplication?
    @Published private(set) var message = ""
    @Published private(set) var shortcuts: Set<WindowLayout> = []
    @Published private(set) var snapping = false
    private var history = WindowHistory<AXUIElement>()
    private var target: WindowTarget?
    private var choices: [AXUIElement] = []
    @Published private(set) var titles: [String] = []
    var selectedIndex: Int? { target.flatMap { choices.firstIndex(of: $0.window) } }
    private var hotKeys: [EventHotKeyRef] = []
    private var handler: EventHandlerRef?
    private var monitor: Any?
    private var status: NSStatusItem?
    private var startingDrag = false
    private var drag: (target: WindowTarget, initial: CGRect, mouse: CGPoint)?
    private var preview: NSPanel?
    private let parent = getppid()
    weak var shelf: Shelf?
    var active: Bool { snapping || !shortcuts.isEmpty }
    var canRestore: Bool { target.map { history.original(for: $0.window) != nil } ?? false }

    override init() {
        super.init()
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(appQuit(_:)),
            name: NSWorkspace.didTerminateApplicationNotification, object: nil)
    }

    @objc private func appQuit(_ note: Notification) {
        guard let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
              app.processIdentifier == parent, active else { return }
        setShortcuts(false)
        setSnapping(false)
        if let shelf, !shelf.visible && shelf.timers.isEmpty { NSApp.terminate(nil) }
    }

    private func updateStatus() {
        if active && status == nil {
            let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
            item.button?.image = NSImage(systemSymbolName: "rectangle.split.2x1", accessibilityDescription: "Brainz Windows")
            item.button?.toolTip = "Brainz Windows · Manage shortcuts and edge snapping"
            item.button?.target = self
            item.button?.action = #selector(showWindows)
            status = item
        } else if !active, let status {
            NSStatusBar.system.removeStatusItem(status)
            self.status = nil
        }
    }

    @objc private func showWindows() {
        single = true
        shelf?.tab = .windows
        shelf?.show()
    }

    @Published fileprivate var plan = Arrangement<PaneApp>()
    @Published fileprivate var feedback = ""
    @Published fileprivate var single = false
    @Published private var accessHint = ""

    var instruction: String {
        if !feedback.isEmpty { return feedback }
        if !accessHint.isEmpty { return accessHint }
        if plan.panes.contains(where: { $0 != nil }) { return "Drag panes to swap them." }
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
    @Published private var undoFrames: [(WindowTarget, CGRect, CGRect)] = []
    var canUndo: Bool { !undoFrames.isEmpty }

    func refresh(preferred: NSRunningApplication? = nil) {
        trusted = AXIsProcessTrusted()
        if !trusted && active { setShortcuts(false); setSnapping(false) }
        screens = NSScreen.screens
        if !screens.contains(where: { $0 == display }) { display = NSScreen.main ?? screens.first }
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [[String: Any]] ?? []
        var seen: Set<pid_t> = [getpid()]
        apps = windows.compactMap { info in
            guard info[kCGWindowLayer as String] as? Int == 0,
                  let pid = info[kCGWindowOwnerPID as String] as? pid_t, seen.insert(pid).inserted,
                  let app = NSRunningApplication(processIdentifier: pid), app.activationPolicy == .regular else { return nil }
            return app
        }
        if apps.isEmpty {
            apps = NSWorkspace.shared.runningApplications.filter { $0.activationPolicy == .regular && !$0.isHidden }
        }
        if single { select(preferred ?? apps.first) }
        if feedback.hasPrefix("Allow access") { feedback = "" }
        updateHint()
    }

    private func requestAccess(_ apps: [NSRunningApplication]) -> String? {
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
        let frames = plan.style.frames(in: Self.flip(display.visibleFrame), ratio: plan.ratio)
        var moves: [(WindowTarget, CGRect, CGRect)] = []
        for (pane, frame) in zip(plan.panes, frames) {
            guard let pane else { continue }
            let destination = pane.window.map { WindowTarget(app: pane.app, window: $0) } ?? WindowTarget(pane.app)
            guard let destination, let original = destination.window.bounds,
                  destination.window.read(kAXMinimizedAttribute) as? Bool != true else {
                feedback = "Open a window in \(pane.name) first."
                return
            }
            guard !destination.fullScreen else { feedback = "Exit full screen in \(pane.name)."; return }
            guard !moves.contains(where: { $0.0.window == destination.window }) else {
                feedback = "Choose different windows in \(pane.name)."
                return
            }
            guard destination.window.movable(kAXPositionAttribute),
                  original.size == frame.size || destination.window.movable(kAXSizeAttribute) else {
                feedback = "\(pane.name) can’t fit this pane."
                return
            }
            moves.append((destination, original, frame))
        }
        var changes: [(WindowTarget, CGRect, CGRect)] = []
        var limited: [String] = []
        for (target, before, frame) in moves where before != frame {
            let moved = target.window.place(frame, from: before)
            let actual = target.window.bounds
            if !moved || actual != frame { limited.append(target.app.localizedName ?? "App") }
            if let actual, before != actual {
                changes.append((target, before, actual))
                history.remember(target.window, from: before, to: actual)
            }
        }
        for (target, _, _) in moves {
            AXUIElementPerformAction(target.window, kAXRaiseAction as CFString)
        }
        if !changes.isEmpty { undoFrames = changes }
        feedback = limited.isEmpty ? "Layout applied" : "Couldn’t fit \(limited.joined(separator: ", ")) exactly."
    }

    func undoLayout() {
        var remaining: [(WindowTarget, CGRect, CGRect)] = []
        for (target, before, after) in undoFrames {
            guard WindowAccess.allowed([target.app]), !target.fullScreen,
                  target.window.bounds == after else { remaining.append((target, before, after)); continue }
            if !target.window.place(before, from: after) || target.window.bounds != before {
                remaining.append((target, before, after))
            } else {
                history.forget(target.window)
            }
        }
        undoFrames = remaining
        feedback = remaining.isEmpty ? "Layout restored" : "Some windows changed or are unavailable."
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

    func select(_ app: NSRunningApplication?) {
        selected = app
        target = nil
        choices = []
        titles = []
        if let app, WindowAccess.allowed([app]) {
            target = WindowTarget(app)
            let root = AXUIElementCreateApplication(app.processIdentifier)
            AXUIElementSetMessagingTimeout(root, 0.25)
            let windows = root.read(kAXWindowsAttribute) as? [AXUIElement] ?? []
            for window in windows where window.read(kAXMinimizedAttribute) as? Bool != true && window.movable(kAXPositionAttribute) {
                choices.append(window)
                let name = window.read(kAXTitleAttribute) as? String ?? ""
                titles.append(name.isEmpty ? "Window \(choices.count)" : name)
            }
            if selectedIndex == nil && !choices.isEmpty { chooseWindow(0); return }
        }
        message = target == nil ? "Choose a layout" : selectedIndex.map { titles[$0] } ?? ""
    }

    func chooseWindow(_ index: Int) {
        guard let selected, choices.indices.contains(index) else { return }
        target = WindowTarget(app: selected, window: choices[index])
        message = titles[index]
    }

    func arrange(_ layout: WindowLayout) {
        guard let selected else { return }
        if let issue = requestAccess([selected]) { message = issue; return }
        if target == nil { select(selected) }
        guard let target else { message = "Open a window first"; return }
        apply(layout, to: target)
    }

    private func shortcut(_ layout: WindowLayout) {
        if NSApp.isActive {
            if shelf?.visible == true && shelf?.tab == .windows { arrange(layout) }
            return
        }
        guard let front = NSWorkspace.shared.frontmostApplication, WindowAccess.allowed([front]), let focused = WindowTarget(front) else {
            NSSound.beep()
            return
        }
        apply(layout, to: focused)
    }

    private func apply(_ layout: WindowLayout, to destination: WindowTarget,
                       area: CGRect? = nil, beforeDrag: CGRect? = nil) {
        let window = destination.window
        if selected != destination.app {
            choices = []
            titles = []
            selected = destination.app
        }
        target = destination
        guard WindowAccess.allowed([destination.app]) else { refresh(); return }
        guard !destination.fullScreen else { message = "Exit full screen first"; return }
        let areas = NSScreen.screens.map { Self.flip($0.visibleFrame) }
        guard let current = window.bounds, let screen = area ?? WindowLayout.display(for: current, in: areas) else {
            message = "Window unavailable. Choose another app."
            return
        }
        let next: CGRect
        if layout == .restore {
            guard let saved = history.original(for: window) else { message = "No previous layout"; return }
            next = areas.contains(where: { $0.intersects(saved) }) ? saved : WindowLayout.center.frame(in: screen, current: saved)
        } else {
            next = layout.frame(in: screen, current: current)
        }
        guard next != current else {
            if layout == .restore { history.forget(window) }
            message = layout.rawValue
            return
        }
        let success = window.place(next, from: current)
        guard let actual = window.bounds else { message = "Couldn’t read window size"; return }
        if layout == .restore && success && actual == next {
            history.forget(window)
        } else if layout != .restore && actual != current {
            history.remember(window, from: beforeDrag ?? current, to: actual)
        }
        if !success { message = "Can’t move or resize this window" }
        else if actual != next { message = "App limited the window size" }
        else { message = layout.rawValue }
    }

    private static let signature: OSType = 0x427A576E // BzWn

    func setShortcuts(_ enabled: Bool) {
        for hotKey in hotKeys { UnregisterEventHotKey(hotKey) }
        hotKeys.removeAll()
        shortcuts = []
        message = ""
        if let handler { RemoveEventHandler(handler); self.handler = nil }
        defer { updateStatus() }
        guard enabled, AXIsProcessTrusted() else { return }
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let result = InstallEventHandler(GetApplicationEventTarget(), { _, event, context in
            guard let event, let context else { return OSStatus(eventNotHandledErr) }
            var key = EventHotKeyID()
            guard GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout<EventHotKeyID>.size, nil, &key) == noErr else {
                return OSStatus(eventNotHandledErr)
            }
            return MainActor.assumeIsolated {
                guard key.signature == WindowManager.signature, Int(key.id) < WindowLayout.allCases.count else {
                    return OSStatus(eventNotHandledErr)
                }
                let manager = Unmanaged<WindowManager>.fromOpaque(context).takeUnretainedValue()
                manager.shortcut(WindowLayout.allCases[Int(key.id)])
                return noErr
            }
        }, 1, &spec, Unmanaged.passUnretained(self).toOpaque(), &handler)
        guard result == noErr else { message = "Shortcuts unavailable"; return }
        for (index, layout) in WindowLayout.allCases.enumerated() {
            var ref: EventHotKeyRef?
            let key = EventHotKeyID(signature: Self.signature, id: UInt32(index))
            if RegisterEventHotKey(UInt32(layout.key.0), UInt32(controlKey | optionKey), key,
                                   GetApplicationEventTarget(), UInt32(kEventHotKeyExclusive), &ref) == noErr, let ref {
                hotKeys.append(ref)
                shortcuts.insert(layout)
            }
        }
        let missing = WindowLayout.allCases.count - shortcuts.count
        message = missing == 0 ? "Shortcuts on" : "\(missing) shortcuts unavailable"
        if shortcuts.isEmpty { setShortcuts(false) }
    }

    private static func flip(_ frame: CGRect) -> CGRect {
        WindowLayout.flip(frame, primaryHeight: NSScreen.screens.first?.frame.height ?? 0)
    }

    func setSnapping(_ enabled: Bool) {
        if let monitor { NSEvent.removeMonitor(monitor); self.monitor = nil }
        drag = nil
        preview?.orderOut(nil)
        snapping = false
        message = ""
        startingDrag = false
        defer { updateStatus() }
        guard enabled, AXIsProcessTrusted() else { return }
        monitor = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .leftMouseDragged, .leftMouseUp]) {
            [weak self] event in self?.handleMouse(event)
        }
        snapping = monitor != nil
        message = snapping ? "Drag a window to an edge" : "Edge snapping unavailable"
    }

    private func handleMouse(_ event: NSEvent) {
        let point = NSEvent.mouseLocation
        if event.type == .leftMouseDown {
            startingDrag = true
            drag = nil
            preview?.orderOut(nil)
            return
        }
        let released = event.type == .leftMouseUp
        defer {
            if released { startingDrag = false; drag = nil; preview?.orderOut(nil) }
        }
        if startingDrag {
            startingDrag = false
            guard !released, let app = NSWorkspace.shared.frontmostApplication, WindowAccess.allowed([app]),
                  let focused = WindowTarget(app),
                  !focused.fullScreen, let frame = focused.window.bounds, Self.flip(frame).insetBy(dx: -8, dy: -8).contains(point),
                  focused.window.movable(kAXSizeAttribute) else { return }
            drag = (focused, frame, point)
            return
        }
        guard let drag, let screen = NSScreen.screens.first(where: { $0.frame.contains(point) }),
              let layout = WindowLayout.edge(at: CGPoint(x: point.x, y: screen.frame.maxY - point.y + screen.frame.minY),
                                              in: screen.frame),
              let current = drag.target.window.bounds, current.size == drag.initial.size,
              drag.target.app == NSWorkspace.shared.frontmostApplication,
              Self.followsPointer(from: drag.initial.origin, to: current.origin, start: drag.mouse, end: point)
        else { preview?.orderOut(nil); return }
        let area = Self.flip(screen.visibleFrame)
        if released {
            if preview?.isVisible == true { apply(layout, to: drag.target, area: area, beforeDrag: drag.initial) }
            return
        }
        if preview == nil {
            let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            panel.isOpaque = false
            panel.backgroundColor = .clear
            panel.ignoresMouseEvents = true
            panel.level = .floating
            panel.hidesOnDeactivate = false
            panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            panel.contentView = NSHostingView(rootView: RoundedRectangle(cornerRadius: 12)
                .fill(Color.accentColor.opacity(0.18)).overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Color.accentColor, lineWidth: 2)))
            preview = panel
        }
        preview?.setFrame(Self.flip(layout.frame(in: area, current: current)).insetBy(dx: 3, dy: 3), display: true)
        preview?.orderFrontRegardless()
    }

    // A text selection, a file drag and a resize must never move the focused window.
    nonisolated static func followsPointer(from origin: CGPoint, to position: CGPoint, start: CGPoint, end: CGPoint) -> Bool {
        let dx = position.x - origin.x, dy = position.y - origin.y
        return max(abs(dx), abs(dy)) > 6 && abs(dx - (end.x - start.x)) < 32 && abs(dy + (end.y - start.y)) < 48
    }
}

struct WindowsView: View {
    @ObservedObject var manager: WindowManager
    @Stored private var hovered: WindowLayout?

    @Stored private var dropIndex: Int?
    @Stored private var pickerIndex: Int?
    @Stored private var dragID = UUID().uuidString
    @Stored private var resizing = false

    var body: some View {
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
                singleWindow.onAppear { manager.refresh() }
            } else {
                presets
                canvas
                tray
                Divider()
                footer
            }
        }
        .onAppear { manager.refresh() }
        .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.didActivateApplicationNotification)) { note in
            guard manager.single, let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication,
                  app.processIdentifier != getpid(), app.activationPolicy == .regular, manager.shelf?.visible == true else { return }
            manager.refresh(preferred: app)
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
                            context.fill(path, with: .color(selected ? .accentColor : .secondary))
                        }
                    }.frame(width: 28, height: 19)
                        .frame(maxWidth: .infinity).frame(height: 32)
                        .background(selected ? Color.accentColor.opacity(0.18) : Color.primary.opacity(0.055),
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
                    .fill(LinearGradient(colors: [Color(red: 0.12, green: 0.23, blue: 0.35),
                                                  Color(red: 0.13, green: 0.16, blue: 0.25)],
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
            shape.fill(highlighted ? Color.accentColor.opacity(0.42) : .white.opacity(item == nil ? 0.055 : 0.14))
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
            if manager.canUndo { Button("Undo") { manager.undoLayout() } }
            Button("Apply layout") { manager.arrangePlan() }.buttonStyle(.borderedProminent)
                .disabled(manager.plan.panes.allSatisfy { $0 == nil })
        }.frame(height: 34)
    }

    private var singleWindow: some View {
        VStack(spacing: 17) {
            HStack(spacing: 8) {
                Menu {
                    if manager.titles.count > 1 {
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
                    Button("Refresh windows") { manager.refresh() }
                } label: {
                    HStack(spacing: 5) {
                        if let icon = manager.selected?.icon { Image(nsImage: icon).resizable().frame(width: 16, height: 16) }
                        Text(manager.selected?.localizedName ?? "Choose app").lineLimit(1)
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
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 5), spacing: 5) {
                ForEach(WindowLayout.allCases.dropLast(), id: \.self) { layout in
                    Button { manager.arrange(layout) } label: {
                        glyph(layout)
                            .frame(maxWidth: .infinity).frame(height: 58)
                            .background(hovered == layout ? Color.accentColor.opacity(0.16) : Color.primary.opacity(0.055),
                                        in: RoundedRectangle(cornerRadius: 7))
                            .contentShape(Rectangle())
                    }.buttonStyle(.plain).disabled(manager.selected == nil)
                        .accessibilityLabel(layout.rawValue).help(hint(layout))
                        .onHover { hovered = $0 ? layout : nil }
                }
            }
            HStack {
                Toggle("⌃⌥ Shortcuts", isOn: Binding(get: { !manager.shortcuts.isEmpty }, set: manager.setShortcuts))
                    .help("Use Control and Option with a layout key in any app. Hover a layout to see its shortcut.")
                Spacer()
                Toggle("Drag to snap", isOn: Binding(get: { manager.snapping }, set: manager.setSnapping))
                    .help("Drag a window to an edge. Release when the preview appears.")
            }.toggleStyle(.switch).controlSize(.small).disabled(!manager.trusted)
            if !manager.trusted {
                Text("Choose an app and a layout to request access.").font(.callout).foregroundStyle(.secondary)
            }
        }
    }

    private func hint(_ layout: WindowLayout) -> String {
        guard !manager.shortcuts.isEmpty else { return layout.rawValue }
        return layout.rawValue + (manager.shortcuts.contains(layout) ? "   ⌃⌥" + layout.key.1 : " · Key unavailable")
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
