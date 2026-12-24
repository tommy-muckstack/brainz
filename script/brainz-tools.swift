import AppKit
import SwiftUI
import IOKit.ps

// Use the property wrapper on Command Line Tools installations without SwiftUIMacros.
typealias Stored<Value> = SwiftUI.State<Value>

enum Tool: String, CaseIterable {
    case timer = "Timer", awake = "Keep Awake", zones = "Time zones", units = "Convert", palette = "Palette", windows = "Windows"

    static var available: [Tool] {
        #if BRAINZ_DESKTOP || TOOLS_TEST
        allCases
        #else
        allCases.filter { $0 != .windows }
        #endif
    }

    var panelSize: CGSize {
        var height: CGFloat = 344
        if self == .windows { height = 490 }
        #if BRAINZ_DESKTOP || TOOLS_TEST
        if self == .awake { height = 383 }
        #endif
        return CGSize(width: 668, height: height)
    }

    var icon: String {
        switch self {
        case .timer: return "timer"
        case .awake: return "cup.and.saucer"
        case .zones: return "globe"
        case .units: return "arrow.left.arrow.right"
        case .palette: return "swatchpalette"
        case .windows: return "rectangle.split.2x1"
        }
    }
}

struct Countdown: Identifiable {
    let id = UUID()
    let duration: TimeInterval
    var deadline: Date?
    var remaining: TimeInterval
    var audible = true

    init(seconds: Int, now: Date = Date()) {
        duration = Double(seconds)
        remaining = duration
        deadline = now.addingTimeInterval(duration)
    }

    static func seconds(_ input: String) -> Int? {
        let parts = input.trimmingCharacters(in: .whitespaces)
            .split(separator: ":", omittingEmptySubsequences: false)
        guard parts.count == 1 || parts.count == 2, let minutes = Int(parts[0]),
              (0...1440).contains(minutes) else { return nil }
        let seconds = parts.count == 2 ? Int(parts[1]) : 0
        guard let seconds, (0..<60).contains(seconds) else { return nil }
        let value = minutes * 60 + seconds
        return (1...86400).contains(value) ? value : nil
    }

    static func label(_ seconds: TimeInterval) -> String {
        let value = Int(ceil(seconds))
        return String(format: "%02d:%02d", value / 60, value % 60)
    }

    mutating func tick(_ now: Date) -> Bool {
        guard let deadline else { return false }
        remaining = max(0, deadline.timeIntervalSince(now))
        if remaining > 0 { return false }
        self.deadline = nil
        return true
    }

    mutating func toggle(_ now: Date) {
        if deadline != nil {
            _ = tick(now)
            deadline = nil
        } else {
            if remaining == 0 { remaining = duration }
            deadline = now.addingTimeInterval(remaining)
        }
    }
}

enum AwakeDuration: String, CaseIterable {
    case quarter = "15 min", half = "30 min", hour = "1 hr", two = "2 hr", unlimited = "Until stopped"

    var seconds: TimeInterval? {
        switch self {
        case .quarter: return 900
        case .half: return 1800
        case .hour: return 3600
        case .two: return 7200
        case .unlimited: return nil
        }
    }
}

struct AwakeSession {
    enum Source: UInt8 { case recording = 1, crew, agent }

    var duration = AwakeDuration.half
    var display = false
    var forRecording = true {
        didSet { if forRecording { skippedRecording = false } }
    }
    var forAgents = true {
        didSet { if forAgents { skippedAgents = false } }
    }
    private(set) var deadline: Date?
    private(set) var lowBattery = false
    private var recording = false
    private var crew = false
    private var agents = 0
    private var skippedRecording = false
    private var skippedAgents = false

    var manual: Bool { deadline != nil }
    var recordingActive: Bool { recording && forRecording && !skippedRecording }
    var agentsActive: Bool { (crew || agents > 0) && forAgents && !skippedAgents }
    var active: Bool { !lowBattery && (manual || recordingActive || agentsActive) }
    var options: ProcessInfo.ActivityOptions {
        guard active else { return [] }
        return manual && display ? [.idleSystemSleepDisabled, .idleDisplaySleepDisabled] : [.idleSystemSleepDisabled]
    }

    mutating func set(_ source: Source, active: Bool) {
        switch source {
        case .recording:
            recording = active
            if !active { skippedRecording = false }
        case .crew: crew = active
        case .agent: agents = max(0, agents + (active ? 1 : -1))
        }
        if !crew && agents == 0 { skippedAgents = false }
    }

    mutating func start(at now: Date) {
        deadline = duration.seconds.map { now.addingTimeInterval($0) } ?? .distantFuture
    }

    mutating func stop() {
        deadline = nil
        display = false
        // An in-flight recording or task must not immediately undo a manual stop.
        skippedRecording = recording
        skippedAgents = crew || agents > 0
    }

    mutating func refresh(at now: Date, battery: Int?) {
        lowBattery = battery.map { $0 <= 20 } ?? false
        if lowBattery { stop() }
        if let deadline, deadline <= now {
            self.deadline = nil
            display = false
        }
    }

    func remaining(at now: Date) -> String? {
        guard let deadline, deadline != .distantFuture else { return nil }
        let seconds = max(0, Int(ceil(deadline.timeIntervalSince(now))))
        if seconds < 3600 { return Countdown.label(Double(seconds)) }
        return String(format: "%d:%02d:%02d", seconds / 3600, seconds / 60 % 60, seconds % 60)
    }

    var reason: String {
        var reasons = [String]()
        if manual { reasons.append(deadline == .distantFuture ? "Until stopped" : "Timed session") }
        if recordingActive { reasons.append("Recording") }
        if agentsActive { reasons.append("Agent work") }
        return reasons.joined(separator: " · ")
    }
}

@MainActor
final class KeepAwake: NSObject, ObservableObject {
    @Published private(set) var session = AwakeSession()
    @Published private(set) var now = Date()
    weak var shelf: Shelf?
    private var token: NSObjectProtocol?
    private var status: NSStatusItem?
    private var ticker: Timer?
    private var battery: Int?
    private var nextBatteryCheck = Date.distantPast

    override init() {
        super.init()
        let defaults = UserDefaults.standard
        defaults.register(defaults: ["BrainzAwakeRecording": true, "BrainzAwakeAgents": true])
        session.forRecording = defaults.bool(forKey: "BrainzAwakeRecording")
        session.forAgents = defaults.bool(forKey: "BrainzAwakeAgents")
    }

    private static func batteryPercent() -> Int? {
        guard let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let sources = IOPSCopyPowerSourcesList(info)?.takeRetainedValue() as? [CFTypeRef] else { return nil }
        for source in sources {
            guard let details = IOPSGetPowerSourceDescription(info, source)?.takeUnretainedValue() as? [String: Any],
                  details[kIOPSTypeKey] as? String == kIOPSInternalBatteryType,
                  details[kIOPSPowerSourceStateKey] as? String == kIOPSBatteryPowerValue,
                  let current = details[kIOPSCurrentCapacityKey] as? Int,
                  let maximum = details[kIOPSMaxCapacityKey] as? Int, maximum > 0 else { continue }
            return current * 100 / maximum
        }
        return nil
    }

    func edit(_ change: (inout AwakeSession) -> Void) {
        var next = session
        change(&next)
        if next.forRecording != session.forRecording {
            UserDefaults.standard.set(next.forRecording, forKey: "BrainzAwakeRecording")
        }
        if next.forAgents != session.forAgents {
            UserDefaults.standard.set(next.forAgents, forKey: "BrainzAwakeAgents")
        }
        update(next, checkBattery: true)
    }

    func binding<Value>(_ key: WritableKeyPath<AwakeSession, Value>) -> Binding<Value> {
        Binding(get: { self.session[keyPath: key] }, set: { value in self.edit { $0[keyPath: key] = value } })
    }

    @objc private func showAwake() {
        shelf?.tab = .awake
        shelf?.show()
    }

    private func update(_ proposed: AwakeSession, checkBattery: Bool = false) {
        now = Date()
        var next = proposed
        if checkBattery || now >= nextBatteryCheck {
            battery = Self.batteryPercent()
            nextBatteryCheck = now.addingTimeInterval(15)
        }
        next.refresh(at: now, battery: battery)
        if next.options != session.options {
            if let token { ProcessInfo.processInfo.endActivity(token) }
            token = next.active ? ProcessInfo.processInfo.beginActivity(
                options: next.options, reason: "Brainz Keep Awake"
            ) : nil
        }
        session = next
        guard next.active else {
            ticker?.invalidate()
            ticker = nil
            guard let status else { return }
            NSStatusBar.system.removeStatusItem(status)
            self.status = nil
            #if !BRAINZ_DESKTOP && !TOOLS_TEST
            if let shelf, !shelf.visible, shelf.timers.isEmpty { NSApp.terminate(nil) }
            #endif
            return
        }
        if status == nil {
            let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
            item.button?.target = self
            item.button?.action = #selector(showAwake)
            item.button?.image = NSImage(systemSymbolName: "cup.and.saucer.fill", accessibilityDescription: "Keep Awake")
            item.button?.imagePosition = .imageLeading
            item.button?.font = .monospacedDigitSystemFont(ofSize: 12, weight: .medium)
            status = item
        }
        let remaining = next.remaining(at: now)
        status?.button?.title = remaining.map { " " + $0 } ?? ""
        status?.button?.toolTip = "Brainz Keep Awake · \(next.reason)"
        let interval: TimeInterval = remaining == nil ? 15 : 1
        if ticker?.timeInterval != interval {
            ticker?.invalidate()
            let timer = Timer(timeInterval: interval, repeats: true) { [weak self] _ in
                Task { @MainActor in
                    guard let self else { return }
                    self.update(self.session)
                }
            }
            RunLoop.main.add(timer, forMode: .common)
            ticker = timer
        }
    }

    deinit {
        if let token { ProcessInfo.processInfo.endActivity(token) }
        ticker?.invalidate()
    }
}

/// Quick Tools uses the same font as Brainz: the one chosen in settings when it's
/// installed, then the bundled Google Sans, then the system font.
enum Brand {
    private(set) static var family = pick(ProcessInfo.processInfo.environment["BRAINZ_UI_FONT"])

    private static func installed(_ name: String) -> Bool { NSFontManager.shared.availableMembers(ofFontFamily: name) != nil }

    private static func pick(_ wanted: String?) -> String? {
        if let wanted, installed(wanted) { return wanted }
        if !installed("Google Sans") {
            let folder = Bundle.main.bundleURL.appendingPathComponent("Contents/Resources/fonts")
            for file in (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
            where file.pathExtension.lowercased() == "ttf" {
                CTFontManagerRegisterFontsForURL(file as CFURL, .process, nil)
            }
        }
        return installed("Google Sans") ? "Google Sans" : nil
    }

    /// True when the font changed and open views need rebuilding.
    static func use(_ name: String) -> Bool {
        let next = pick(name)
        defer { family = next }
        return next != family
    }

    static func font(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        guard let family else { return .system(size: size, weight: weight) }
        return .custom(family, fixedSize: size).weight(weight)
    }
}

struct ToolColors {
    let scheme: ColorScheme
    var dark: Bool { scheme == .dark }
    var paper: Color { dark ? Color(red: 0.147, green: 0.145, blue: 0.137) : Color(red: 0.995, green: 0.989, blue: 0.967) }
    var rail: Color { dark ? Color(red: 0.11, green: 0.109, blue: 0.10) : Color(red: 0.954, green: 0.944, blue: 0.916) }
    var ink: Color { dark ? Color(red: 0.98, green: 0.962, blue: 0.91) : Color(red: 0.15, green: 0.14, blue: 0.12) }
    var muted: Color { ink.opacity(dark ? 0.70 : 0.72) }
    var accent: Color { dark ? Color(red: 1, green: 0.835, blue: 0.595) : Color(red: 0.52, green: 0.285, blue: 0.075) }
    var wash: Color { accent.opacity(dark ? 0.14 : 0.10) }
}

struct ToolAction: ButtonStyle {
    var secondary = false
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isEnabled) private var enabled
    func makeBody(configuration: Configuration) -> some View {
        let colors = ToolColors(scheme: scheme)
        configuration.label.font(Brand.font(13, .semibold))
            .padding(.horizontal, 16).frame(minHeight: 33)
            .foregroundStyle(secondary ? colors.ink : colors.paper)
            .background(secondary ? colors.ink.opacity(0.09) : colors.ink, in: Capsule())
            .opacity(!enabled ? 0.38 : configuration.isPressed ? 0.76 : 1)
            .contentShape(Capsule())
    }
}

private struct ToolChoice: ButtonStyle {
    var selected: Bool
    @Environment(\.colorScheme) private var scheme
    func makeBody(configuration: Configuration) -> some View {
        let colors = ToolColors(scheme: scheme)
        configuration.label
            .font(Brand.font(12, selected ? .semibold : .medium))
            .lineLimit(1).minimumScaleFactor(0.92)
            .frame(maxWidth: .infinity).frame(height: 32)
            .foregroundStyle(selected ? colors.accent : colors.muted)
            .background(selected ? colors.wash : colors.ink.opacity(configuration.isPressed ? 0.12 : 0.045),
                        in: RoundedRectangle(cornerRadius: 9))
            .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(colors.accent.opacity(selected ? 0.65 : 0)))
            .contentShape(Rectangle())
            .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct CoffeeCup: View {
    let awake: Bool
    @Environment(\.colorScheme) private var scheme
    var body: some View {
        let colors = ToolColors(scheme: scheme)
        Canvas { context, _ in
            let ink = Color(red: 0.19, green: 0.14, blue: 0.11)
            let glaze = Color(red: 1, green: 0.81, blue: 0.54)
            func oval(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) -> Path {
                Path(ellipseIn: CGRect(x: x, y: y, width: width, height: height))
            }
            func line(_ path: Path, _ color: Color, _ width: CGFloat) {
                context.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: width, lineCap: .round))
            }
            context.fill(oval(9, 60, 77, 10), with: .color(colors.ink.opacity(0.12)))
            line(oval(61, 30, 20, 19), glaze, 5)
            var cup = Path()
            cup.move(to: CGPoint(x: 17, y: 26))
            cup.addCurve(to: CGPoint(x: 44, y: 65), control1: CGPoint(x: 17, y: 54), control2: CGPoint(x: 25, y: 65))
            cup.addCurve(to: CGPoint(x: 71, y: 26), control1: CGPoint(x: 63, y: 65), control2: CGPoint(x: 71, y: 54))
            context.fill(cup, with: .color(glaze))
            context.fill(oval(17, 20, 54, 13), with: .color(Color(red: 1, green: 0.91, blue: 0.75)))
            context.fill(oval(21, 24, 46, 7), with: .color(ink))
            for x: CGFloat in [34, 54] {
                if awake {
                    context.fill(oval(x - 2, 40, 4, 7), with: .color(ink))
                } else {
                    var eye = Path()
                    eye.move(to: CGPoint(x: x - 3, y: 43))
                    eye.addQuadCurve(to: CGPoint(x: x + 3, y: 43), control: CGPoint(x: x, y: 48))
                    line(eye, ink, 2)
                }
                context.fill(oval(x - 4, 49, 8, 4), with: .color(.red.opacity(0.28)))
            }
            var smile = Path()
            smile.move(to: CGPoint(x: 41, y: 48))
            smile.addQuadCurve(to: CGPoint(x: 47, y: 48), control: CGPoint(x: 44, y: 52))
            line(smile, ink, 1.7)
            for x: CGFloat in [38, 49] {
                var steam = Path()
                steam.move(to: CGPoint(x: x, y: 19))
                steam.addCurve(to: CGPoint(x: x, y: x == 38 ? 6 : 2),
                               control1: CGPoint(x: x + 6, y: 13), control2: CGPoint(x: x - 5, y: 11))
                line(steam, colors.muted, 2)
            }
        }
        .frame(width: 92, height: 72).accessibilityHidden(true)
    }
}

struct KeepAwakeView: View {
    @ObservedObject var awake: KeepAwake
    @Environment(\.colorScheme) private var scheme
    private var colors: ToolColors { ToolColors(scheme: scheme) }

    private var status: String {
        let session = awake.session
        if session.lowBattery { return "Plug in your Mac to start a session." }
        if let time = session.remaining(at: awake.now) {
            return "\(time) left" + (session.recordingActive || session.agentsActive ? " · Automatic mode also active" : "")
        }
        if session.active { return session.manual ? session.reason : "Automatic · " + session.reason }
        return "Keep your Mac running while you step away."
    }

    var body: some View {
        let session = awake.session
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 6) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(session.active ? "Mac is awake" : "Keep Mac awake")
                        .font(Brand.font(27, .medium))
                    Text(status).monospacedDigit().font(Brand.font(12)).foregroundStyle(colors.muted)
                }
                Spacer(minLength: 0)
                CoffeeCup(awake: session.active)
            }
            Spacer()
            if !session.manual {
                HStack(spacing: 6) {
                    ForEach(AwakeDuration.allCases, id: \.self) { duration in
                        Button(duration.rawValue) { awake.edit { $0.duration = duration } }
                            .frame(width: duration == .unlimited ? 111 : nil)
                            .accessibilityLabel("Duration, \(duration.rawValue)")
                            .buttonStyle(ToolChoice(selected: session.duration == duration))
                    }
                }
            } else if let total = session.duration.seconds, let deadline = session.deadline {
                ProgressView(value: min(1, max(0, 1 - deadline.timeIntervalSince(awake.now) / total)))
                    .progressViewStyle(.linear).accessibilityLabel("Session progress")
                    .frame(height: 32)
            } else {
                Label("No time limit", systemImage: "infinity").foregroundStyle(colors.muted).frame(height: 32)
            }
            Spacer()
            HStack(spacing: 12) {
                Image(systemName: "display").font(.system(size: 16)).foregroundStyle(colors.muted)
                VStack(alignment: .leading, spacing: 3) {
                    Text("Keep display on").font(Brand.font(13, .medium))
                    Text("Manual sessions only. Screen lock still applies.").font(Brand.font(12)).foregroundStyle(colors.muted)
                }
                Spacer()
                Toggle("Keep display on for this manual session", isOn: awake.binding(\.display))
                    .labelsHidden().toggleStyle(.switch).controlSize(.small)
            }
            #if BRAINZ_DESKTOP || TOOLS_TEST
            Spacer()
            Divider()
            Spacer()
            HStack(spacing: 18) {
                Text("Auto-start").foregroundStyle(colors.muted)
                Spacer()
                Toggle("While recording", isOn: awake.binding(\.forRecording))
                Toggle("While agents work", isOn: awake.binding(\.forAgents))
            }.font(Brand.font(12)).toggleStyle(.switch).controlSize(.small)
            #endif
            Spacer()
            HStack {
                if session.active {
                    Button { awake.edit { $0.stop() } } label: {
                        Label(session.manual ? "Stop" : "Stop auto session", systemImage: "stop.fill").frame(maxWidth: .infinity, minHeight: 41)
                    }.buttonStyle(ToolAction(secondary: !session.manual)).accessibilityLabel("Stop keeping Mac awake")
                }
                if !session.manual {
                    Button { awake.edit { $0.start(at: Date()) } } label: {
                        let title = session.duration == .unlimited ? "Start until stopped" : "Start for \(session.duration.rawValue)"
                        Label(title, systemImage: "play.fill").frame(maxWidth: .infinity, minHeight: 41)
                    }.disabled(session.lowBattery)
                }
            }.buttonStyle(ToolAction())
            Label(session.lowBattery ? "Low battery" : "Stops at 20% battery when unplugged",
                  systemImage: session.lowBattery ? "battery.25" : "battery.75")
                .font(Brand.font(11)).foregroundStyle(colors.muted)
                .frame(maxWidth: .infinity).padding(.top, 11)
        }
        .onAppear { awake.edit { _ in } }
        .task(id: session.lowBattery) {
            while awake.session.lowBattery {
                do { try await Task.sleep(for: .seconds(15)) } catch { return }
                awake.edit { _ in }
            }
        }
    }
}

struct Conversion {
    let name: String
    let units: [String]
    let factors: [Double]

    static let groups = [
        Conversion(name: "Length", units: ["mi", "km", "m", "cm", "mm", "ft", "in", "yd"], factors: [1609.344, 1000, 1, 0.01, 0.001, 0.3048, 0.0254, 0.9144]),
        Conversion(name: "Weight", units: ["lb", "kg", "oz", "g", "mg"], factors: [0.45359237, 1, 0.028349523125, 0.001, 0.000001]),
        Conversion(name: "Temperature", units: ["°F", "°C", "K"], factors: []),
        Conversion(name: "Volume", units: ["US gal", "L", "mL", "US fl oz", "US cup"], factors: [3.785411784, 1, 0.001, 0.0295735295625, 0.2365882365]),
        Conversion(name: "Area", units: ["ft²", "m²", "acre", "ha", "km²"], factors: [0.09290304, 1, 4046.8564224, 10000, 1000000]),
        Conversion(name: "Speed", units: ["mph", "km/h", "m/s"], factors: [1.609344, 1, 3.6]),
        Conversion(name: "Time", units: ["hr", "min", "sec", "day", "ms"], factors: [3600, 60, 1, 86400, 0.001])
    ]

    func convert(_ input: String, from: String, to: String) -> Double? {
        guard let value = Double(input.trimmingCharacters(in: .whitespaces)), value.isFinite,
              let a = units.firstIndex(of: from), let b = units.firstIndex(of: to) else { return nil }
        let result: Double
        if factors.isEmpty {
            let celsius = a == 0 ? (value - 32) * 5 / 9 : a == 2 ? value - 273.15 : value
            result = b == 0 ? celsius * 9 / 5 + 32 : b == 2 ? celsius + 273.15 : celsius
        } else {
            result = value * factors[a] / factors[b]
        }
        return result.isFinite ? result : nil
    }
}

func stamp(_ date: Date, in zone: TimeZone, format: String = "EEE, MMM d · h:mm a (XXX)") -> String {
    let formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_US_POSIX")
    formatter.timeZone = zone
    formatter.dateFormat = format
    return formatter.string(from: date)
}

enum Palette {
    static func hex(_ color: NSColor) -> String {
        guard let rgb = color.usingColorSpace(.sRGB) else { return "" }
        let bytes = [rgb.redComponent, rgb.greenComponent, rgb.blueComponent]
            .map { Int((min(1, max(0, $0)) * 255).rounded()) }
        return String(format: "#%02X%02X%02X", bytes[0], bytes[1], bytes[2])
    }

    static func colors(_ input: String) -> [NSColor] {
        var text = input.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.hasPrefix("#") { text.removeFirst() }
        if text.count == 3 { text = text.map { "\($0)\($0)" }.joined() }
        guard text.count == 6, text.allSatisfy(\.isHexDigit), let rgb = Int(text, radix: 16) else { return [] }
        func channel(_ shift: Int) -> CGFloat { CGFloat((rgb >> shift) & 255) / 255 }
        let base = NSColor(srgbRed: channel(16), green: channel(8), blue: channel(0), alpha: 1)
        let hue = base.saturationComponent < 0.04 ? 0.59 : base.hueComponent
        let strength = max(0.24, min(0.86, base.saturationComponent))
        func tint(_ shift: CGFloat, _ saturation: CGFloat, _ brightness: CGFloat) -> NSColor {
            NSColor(hue: (hue + shift).truncatingRemainder(dividingBy: 1),
                    saturation: saturation, brightness: brightness, alpha: 1)
        }
        return [base, tint(0, strength * 0.25, 0.99), tint(0.06, strength, 0.88),
                tint(0.5, strength, 0.92), tint(0, strength * 0.65, 0.25)]
    }
}

@MainActor
final class Shelf: NSObject, ObservableObject, NSWindowDelegate {
    @Published var tab = Tool.timer {
        didSet {
            guard let window, oldValue.panelSize != tab.panelSize else { return }
            window.isMovableByWindowBackground = tab != .windows
            var rect = window.frame
            rect.origin.y += rect.height - tab.panelSize.height
            rect.origin.x += (rect.width - tab.panelSize.width) / 2
            rect.size = tab.panelSize
            window.setFrame(window.constrainFrameRect(rect, to: window.screen), display: true)
        }
    }
    @Published var timers = [Countdown]()
    @Published var duration = "10"
    private var ticker: Timer?
    private var window: NSWindow?
    private var pill: NSPanel?

    let awake = KeepAwake()
    let windows = WindowManager()
    var visible: Bool { window?.isVisible == true }

    override init() {
        super.init()
        windows.shelf = self
        awake.shelf = self
    }

    func show() {
        windows.prepare()
        if tab == .windows { windows.refresh() }
        if window == nil {
            let panel = NSWindow(contentRect: NSRect(origin: .zero, size: tab.panelSize),
                                 styleMask: [.titled, .closable, .fullSizeContentView],
                                 backing: .buffered, defer: false)
            panel.title = "Brainz Quick Tools"
            panel.titleVisibility = .hidden
            panel.titlebarAppearsTransparent = true
            panel.isReleasedWhenClosed = false
            panel.isMovableByWindowBackground = tab != .windows
            panel.level = .floating
            panel.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
            panel.delegate = self
            panel.identifier = NSUserInterfaceItemIdentifier("BrainzTools")
            let host = NSHostingView(rootView: ToolsPanel(shelf: self))
            host.sizingOptions = []
            panel.contentView = host
            panel.center()
            window = panel
        }
        NSApp.activate(ignoringOtherApps: true)
        window?.makeKeyAndOrderFront(nil)
    }

    @objc func reopen(_ notification: Notification) { show() }
    @objc func showTimers() { tab = .timer; show() }

    func hide() { window?.orderOut(nil) }

    func useFont(_ name: String) {
        guard Brand.use(name) else { return }
        window?.orderOut(nil)
        window = nil
        pill?.orderOut(nil)
        pill = nil
        update()
    }

    func windowWillClose(_ notification: Notification) {
        windows.dismiss()
        #if !BRAINZ_DESKTOP
        if timers.isEmpty && !awake.session.active { NSApp.terminate(nil) }
        #endif
    }

    func start() {
        guard let seconds = Countdown.seconds(duration) else { return }
        timers.insert(Countdown(seconds: seconds), at: 0)
        if ticker == nil {
            let clock = Timer(timeInterval: 0.5, repeats: true) { [weak self] _ in
                Task { @MainActor in self?.update() }
            }
            RunLoop.main.add(clock, forMode: .common)
            ticker = clock
        }
        let screen = window?.screen
        update()
        if let screen { placePill(on: screen) }
        tuckAway()
    }

    /// Timers count down in the top-right corner, below a meeting recorder if one is there.
    private func placePill(on chosen: NSScreen? = nil) {
        guard !timers.isEmpty else {
            pill?.orderOut(nil)
            pill = nil
            return
        }
        let isNew = pill == nil
        if pill == nil {
            let panel = NSPanel(contentRect: NSRect(origin: .zero, size: TimerPills.size(1)),
                                styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            panel.isReleasedWhenClosed = false
            panel.isOpaque = false
            panel.backgroundColor = .clear
            panel.hasShadow = true
            panel.level = .floating
            panel.hidesOnDeactivate = false
            panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
            panel.identifier = NSUserInterfaceItemIdentifier("BrainzTimers")
            let host = FirstClickHost(rootView: TimerPills(shelf: self))
            host.sizingOptions = []
            panel.contentView = host
            pill = panel
        }
        guard let pill, let screen = chosen ?? pill.screen ?? NSScreen.main ?? NSScreen.screens.first else { return }
        let frame = TimerPills.frame(count: timers.count, in: screen.visibleFrame, avoiding: Self.recorder())
        if frame != pill.frame { pill.setFrame(frame, display: true) }
        if isNew { pill.orderFrontRegardless() }
    }

    private static func recorder() -> NSRect? {
        let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        for row in rows where (row[kCGWindowLayer as String] as? Int ?? 0) > 0 {
            guard let pid = row[kCGWindowOwnerPID as String] as? pid_t,
                  NSRunningApplication(processIdentifier: pid)?.executableURL?.lastPathComponent == "brainz-capture",
                  let bounds = row[kCGWindowBounds as String] as? NSDictionary,
                  let rect = CGRect(dictionaryRepresentation: bounds), rect.width < 700, rect.height > 20 else { continue }
            return WindowLayout.flip(rect, primaryHeight: NSScreen.screens.first?.frame.height ?? 0)
        }
        return nil
    }

    /// Quick Tools shrinks into the timer pill. One layer moves inside a still,
    /// transparent window, so nothing reflows on the way.
    private func tuckAway() {
        guard let window, window.isVisible, let pill else { return }
        defer { window.orderOut(nil) }
        guard !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion,
              let view = window.contentView, let screen = window.screen,
              let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
        view.cacheDisplay(in: view.bounds, to: bitmap)
        guard let picture = bitmap.cgImage else { return }
        let stage = NSWindow(contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
        stage.isReleasedWhenClosed = false
        stage.backgroundColor = .clear
        stage.isOpaque = false
        stage.hasShadow = false
        stage.ignoresMouseEvents = true
        stage.level = .floating
        stage.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        let canvas = NSView(frame: NSRect(origin: .zero, size: screen.frame.size))
        canvas.wantsLayer = true
        stage.contentView = canvas
        let from = window.frame.offsetBy(dx: -screen.frame.minX, dy: -screen.frame.minY)
        let to = pill.frame.offsetBy(dx: -screen.frame.minX, dy: -screen.frame.minY)
        let card = CALayer()
        card.contents = picture
        card.contentsGravity = .resize
        card.masksToBounds = true
        card.frame = to
        card.opacity = 0
        canvas.layer?.addSublayer(card)
        stage.orderFrontRegardless()

        let length = 0.48
        func move(_ key: String, _ a: Any, _ b: Any, _ curve: CAMediaTimingFunction) -> CABasicAnimation {
            let animation = CABasicAnimation(keyPath: key)
            animation.fromValue = a
            animation.toValue = b
            animation.duration = length
            animation.timingFunction = curve
            return animation
        }
        // Width collapses ahead of the climb, which reads as being pulled into the corner.
        let pull = CAMediaTimingFunction(controlPoints: 0.55, 0, 0.25, 1)
        let fade = CAKeyframeAnimation(keyPath: "opacity")
        fade.values = [1, 1, 0]
        fade.keyTimes = [0, 0.78, 1]
        fade.duration = length
        let all = CAAnimationGroup()
        all.animations = [
            move("position", NSValue(point: NSPoint(x: from.midX, y: from.midY)), NSValue(point: NSPoint(x: to.midX, y: to.midY)), pull),
            move("bounds.size", NSValue(size: from.size), NSValue(size: to.size), CAMediaTimingFunction(controlPoints: 0.4, 0, 0.2, 1)),
            move("cornerRadius", 16, TimerPills.radius, pull), fade
        ]
        all.duration = length
        pill.alphaValue = 0
        CATransaction.begin()
        CATransaction.setCompletionBlock { stage.orderOut(nil) }
        card.add(all, forKey: "tuck")
        CATransaction.commit()
        DispatchQueue.main.asyncAfter(deadline: .now() + length * 0.72) {
            NSAnimationContext.runAnimationGroup { context in
                context.duration = 0.16
                pill.animator().alphaValue = 1
            }
        }
    }

    func update() {
        guard !timers.isEmpty else {
            ticker?.invalidate()
            ticker = nil
            placePill()
            return
        }
        let now = Date()
        var finished = false
        var sound = false
        for index in timers.indices where timers[index].deadline != nil {
            if timers[index].tick(now) {
                finished = true
                if timers[index].audible { sound = true }
            }
        }
        if sound { NSSound.beep() }
        if finished && window?.isVisible == true && tab != .timer {
            NSApp.requestUserAttention(.informationalRequest)
        }
        placePill()
    }
}

/// Lets the first click on a background panel reach its buttons.
private final class FirstClickHost<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

/// The countdown stack in the top-right corner. Finished timers come first.
struct TimerPills: View {
    static let radius: CGFloat = 14
    static let most = 4
    private static let pill = CGSize(width: 178, height: 44)
    private static let gap: CGFloat = 8

    static func size(_ count: Int) -> CGSize {
        let rows = CGFloat(max(1, min(most, count)))
        return CGSize(width: pill.width, height: rows * pill.height + (rows - 1) * gap)
    }

    static func frame(count: Int, in visible: CGRect, avoiding recorder: CGRect?) -> CGRect {
        let size = size(count)
        var frame = CGRect(x: visible.maxX - size.width - 24, y: visible.maxY - size.height - 24, width: size.width, height: size.height)
        if let recorder, frame.insetBy(dx: -12, dy: -12).intersects(recorder) {
            frame.origin.y = recorder.minY - size.height - 12
            if frame.minY < visible.minY + 12 {
                frame.origin = CGPoint(x: max(visible.minX + 12, recorder.minX - size.width - 12), y: visible.maxY - size.height - 24)
            }
        }
        return frame
    }

    static func sorted(_ timers: [Countdown]) -> [Countdown] {
        func rank(_ timer: Countdown) -> (Int, TimeInterval) { (timer.remaining == 0 ? 0 : timer.deadline != nil ? 1 : 2, timer.remaining) }
        return timers.sorted { rank($0) < rank($1) }
    }

    @ObservedObject var shelf: Shelf
    @Environment(\.colorScheme) private var scheme
    @Stored private var hovered: UUID?

    var body: some View {
        let shown = Array(Self.sorted(shelf.timers).prefix(Self.most))
        VStack(spacing: Self.gap) {
            ForEach(shown) { timer in row(timer, more: timer.id == shown.last?.id ? shelf.timers.count - shown.count : 0) }
        }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private func row(_ timer: Countdown, more: Int) -> some View {
        let colors = ToolColors(scheme: scheme)
        let done = timer.remaining == 0, paused = !done && timer.deadline == nil
        let shape = RoundedRectangle(cornerRadius: Self.radius, style: .continuous)
        return HStack(spacing: 9) {
            Button { shelf.showTimers() } label: {
                HStack(spacing: 9) {
                    Image(systemName: done ? "bell.fill" : paused ? "pause.fill" : "timer")
                        .font(.system(size: 14, weight: .medium)).foregroundStyle(colors.accent).frame(width: 18)
                    Text(done ? "Time’s up" : Countdown.label(timer.remaining)).font(Brand.font(15, .medium)).monospacedDigit()
                        .foregroundStyle(paused ? colors.muted : colors.ink)
                    if more > 0 { Text("+\(more)").font(Brand.font(12)).foregroundStyle(colors.muted) }
                    Spacer(minLength: 0)
                }.frame(maxHeight: .infinity).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityLabel(done ? "Timer finished. Open timers" : "\(Countdown.label(timer.remaining)) left. Open timers")
            if hovered == timer.id || done {
                if !done {
                    icon(paused ? "play.fill" : "pause.fill", paused ? "Resume timer" : "Pause timer") {
                        if let i = shelf.timers.firstIndex(where: { $0.id == timer.id }) { shelf.timers[i].toggle(Date()) }
                    }
                }
                icon("xmark", "Dismiss timer") { shelf.timers.removeAll { $0.id == timer.id } }
            }
        }
        .padding(.leading, 13).padding(.trailing, 8).frame(height: Self.pill.height)
        .background(done ? colors.wash : .clear, in: shape).background(colors.paper, in: shape)
        .overlay(shape.strokeBorder(done ? colors.accent : colors.ink.opacity(0.12), lineWidth: done ? 1.5 : 1))
        .onHover { over in hovered = over ? timer.id : hovered == timer.id ? nil : hovered }
    }

    private func icon(_ name: String, _ label: String, _ action: @escaping () -> Void) -> some View {
        Button { action(); shelf.update() } label: {
            Image(systemName: name).font(.system(size: 11, weight: .semibold)).foregroundStyle(ToolColors(scheme: scheme).muted)
                .frame(width: 26, height: 28).contentShape(Rectangle())
        }.buttonStyle(.plain).accessibilityLabel(label)
    }
}

struct CountdownView: View {
    @ObservedObject var shelf: Shelf
    var body: some View {
        VStack(spacing: 12) {
            let empty = shelf.timers.isEmpty
            HStack(spacing: 10) {
                TextField("mm:ss", text: $shelf.duration).font(Brand.font(empty ? 42 : 26, .medium))
                    .textFieldStyle(.plain).multilineTextAlignment(.trailing).frame(width: empty ? 168 : 105).accessibilityLabel("Minutes or minutes and seconds")
                    .onSubmit { shelf.start() }
                Text(shelf.duration.contains(":") ? "min : sec" : "minutes").foregroundStyle(.secondary)
                if !empty {
                    Spacer()
                    start.padding(.trailing, 5)
                } else { Spacer().frame(width: 92) }
            }
            .frame(maxWidth: .infinity, minHeight: empty ? 90 : 42)
            .background(Color.primary.opacity(0.035), in: RoundedRectangle(cornerRadius: 14))
            HStack {
                ForEach([1, 5, 10, 15, 25, 45], id: \.self) { value in
                    Button("\(value) min") { shelf.duration = "\(value)" }.buttonStyle(ToolChoice(selected: shelf.duration == "\(value)"))
                }
            }
            if shelf.timers.isEmpty {
                Spacer(minLength: 0)
                start
                Text("Enter minutes or mm:ss, or choose a preset.").font(Brand.font(12)).foregroundStyle(.secondary)
            } else {
                Divider()
                ScrollView {
                    VStack {
                        ForEach(shelf.timers) { timer in
                            HStack {
                                Text(Countdown.label(timer.remaining)).monospacedDigit().font(Brand.font(17, .medium))
                                Text(timer.remaining == 0 ? "Done" : timer.deadline == nil ? "Paused" : "of " + Countdown.label(timer.duration))
                                    .foregroundStyle(.secondary)
                                Spacer()
                                Button {
                                    if let i = shelf.timers.firstIndex(where: { $0.id == timer.id }) { shelf.timers[i].audible.toggle() }
                                } label: { Image(systemName: timer.audible ? "bell" : "bell.slash") }
                                .accessibilityLabel(timer.audible ? "Mute timer" : "Enable timer sound")
                                Button {
                                    if let i = shelf.timers.firstIndex(where: { $0.id == timer.id }) { shelf.timers[i].toggle(Date()); shelf.update() }
                                } label: { Image(systemName: timer.deadline != nil ? "pause.fill" : timer.remaining == 0 ? "arrow.clockwise" : "play.fill") }
                                .accessibilityLabel(timer.deadline != nil ? "Pause timer" : timer.remaining == 0 ? "Restart timer" : "Resume timer")
                                Button {
                                    shelf.timers.removeAll { $0.id == timer.id }
                                    shelf.update()
                                } label: { Image(systemName: "xmark") }.accessibilityLabel("Dismiss timer")
                            }.padding(.vertical, 3)
                        }
                    }
                }
            }
        }
    }
    private var start: some View {
        Button { shelf.start() } label: {
            Label("Start timer", systemImage: "play.fill")
                .frame(maxWidth: shelf.timers.isEmpty ? .infinity : nil, minHeight: shelf.timers.isEmpty ? 41 : 33)
        }
        .buttonStyle(ToolAction())
        .disabled(Countdown.seconds(shelf.duration) == nil)
    }
}

// Adapted from My Man's QuickTimeZone.swift (Apache-2.0, see third_party/myman).
// Accept time-first and city-first queries, resolving the day in the source city.
struct ZonePlace: Equatable {
    let zone: TimeZone
    let name: String

    init(_ zone: TimeZone, name: String? = nil) {
        self.zone = zone
        self.name = name ?? zone.identifier.split(separator: "/").last.map(String.init)?
            .replacingOccurrences(of: "_", with: " ") ?? zone.identifier
    }

    static func resolve(_ input: String, local: TimeZone, loose: Bool = true) -> Self? {
        let text = input.trimmingCharacters(in: .whitespaces)
        // Try “The Hague” whole before reading “the Netherlands” without its article.
        return lookup(text, local: local, loose: loose)
            ?? (text.lowercased().hasPrefix("the ") ? lookup(String(text.dropFirst(4)), local: local, loose: loose) : nil)
    }

    private static func lookup(_ text: String, local: TimeZone, loose: Bool) -> Self? {
        if let offset = groups(#"^(?:utc|gmt)\s*([+-])\s*(\d{1,2})(?::(\d{2}))?$"#, text.lowercased()) {
            guard let hours = Int(offset[2]), let minutes = Int(offset[3].isEmpty ? "0" : offset[3]),
                  hours <= 14, minutes < 60, hours < 14 || minutes == 0,
                  let zone = TimeZone(secondsFromGMT: (offset[1] == "-" ? -1 : 1) * (hours * 3600 + minutes * 60)) else { return nil }
            return Self(zone, name: text.uppercased().replacingOccurrences(of: " ", with: ""))
        }
        // “my time” is a name; the “time” in “Boston time” isn't.
        let full = Places.key(text)
        if ["here", "local", "local time", "my time", "my", "home", "me"].contains(full) { return Self(local, name: "Your time") }
        let key = full.hasSuffix(" time") ? String(full.dropLast(5)) : full
        guard !key.isEmpty else { return nil }
        func found(_ place: (zone: String, name: String)?) -> Self? {
            place.flatMap { place in TimeZone(identifier: place.zone).map { Self($0, name: place.name) } }
        }
        if let city = found(cityAliases[key]) { return city }
        if let id = aliases[key], let zone = TimeZone(identifier: id) {
            return Self(zone, name: key.count <= 3 ? key.uppercased() : key.capitalized)
        }
        if let hours = offsets[key], let zone = TimeZone(secondsFromGMT: Int(hours * 3600)) {
            return Self(zone, name: key.uppercased())
        }
        let places = Places.shared
        if let region = found(places.region(key, american: local.identifier.hasPrefix("America/"))) { return region }
        // A full identifier such as Europe/Dublin, then a zone's own city.
        if let id = identifiers[text.lowercased()] ?? identifiers[key], let zone = TimeZone(identifier: id) { return Self(zone) }
        return found(places.city(key)) ?? found(places.qualified(key, loose: loose) { cityAliases[$0]?.zone ?? aliases[$0] ?? identifiers[$0] })
    }

    private static let offsets: [String: Double] = [
        "utc": 0, "gmt": 0, "zulu": 0, "z": 0, "est": -5, "edt": -4, "cst": -6, "cdt": -5, "mst": -7, "mdt": -6,
        "pst": -8, "pdt": -7, "akst": -9, "akdt": -8, "hst": -10, "ast": -4, "adt": -3, "nst": -3.5, "ndt": -2.5,
        "wet": 0, "west": 1, "bst": 1, "cet": 1, "cest": 2, "eet": 2, "eest": 3, "msk": 3, "gst": 4, "pkt": 5,
        "wib": 7, "ict": 7, "hkt": 8, "sgt": 8, "awst": 8, "jst": 9, "kst": 9, "acst": 9.5, "acdt": 10.5,
        "aest": 10, "aedt": 11, "nzst": 12, "nzdt": 13
    ]

    private static let identifiers: [String: String] = {
        var names = [String: [String]]()
        for id in TimeZone.knownTimeZoneIdentifiers {
            names[id.lowercased(), default: []].append(id)
            if id.contains("/"), let city = id.split(separator: "/").last { names[Places.key(String(city)), default: []].append(id) }
        }
        // macOS lists some zones only under an older name, such as Asia/Calcutta.
        for id in Places.shared.identifiers where names[id.lowercased()] == nil { names[id.lowercased()] = [id] }
        return names.compactMapValues { $0.count == 1 ? $0.first : nil }
    }()

    private static let aliases = [
        "new york": "America/New_York", "nyc": "America/New_York", "et": "America/New_York", "eastern": "America/New_York",
        "east coast": "America/New_York", "la": "America/Los_Angeles", "pt": "America/Los_Angeles", "pacific": "America/Los_Angeles",
        "west coast": "America/Los_Angeles", "ct": "America/Chicago", "central": "America/Chicago",
        "mt": "America/Denver", "mountain": "America/Denver", "atlantic": "America/Halifax",
        "ist": "Asia/Kolkata", "delhi": "Asia/Kolkata", "uk": "Europe/London",
        "newfoundland": "America/St_Johns", "labrador": "America/Goose_Bay", "sark": "Europe/London",
        "diego garcia": "Indian/Chagos", "ceuta": "Africa/Ceuta", "melilla": "Africa/Ceuta", "ceuta and melilla": "Africa/Ceuta",
        "ascension island": "Atlantic/St_Helena", "tristan da cunha": "Atlantic/St_Helena", "clipperton island": "Pacific/Pitcairn",
        "bali": "Asia/Makassar", "canary islands": "Atlantic/Canary", "tenerife": "Atlantic/Canary", "azores": "Atlantic/Azores",
        "madeira": "Atlantic/Madeira", "easter island": "Pacific/Easter", "galapagos": "Pacific/Galapagos", "tahiti": "Pacific/Tahiti",
        "zanzibar": "Africa/Dar_es_Salaam", "crete": "Europe/Athens", "sicily": "Europe/Rome", "corsica": "Europe/Paris",
        "tasmania": "Australia/Hobart", "maui": "Pacific/Honolulu", "kauai": "Pacific/Honolulu", "oahu": "Pacific/Honolulu"
    ]

    /// IANA uses representative cities: Houston and DC don't have their own
    /// identifiers. Resolve common destinations to regional rules, not fixed
    /// offsets, and keep the requested city's name on the answer.
    private static let cityAliases: [String: (zone: String, name: String)] = [
        "marrakech": ("Africa/Casablanca", "Marrakech"), "fez": ("Africa/Casablanca", "Fez"), "mecca": ("Asia/Riyadh", "Mecca"),
        "medina": ("Asia/Riyadh", "Medina"), "rio": ("America/Sao_Paulo", "Rio de Janeiro"),
        "seville": ("Europe/Madrid", "Seville"), "saragossa": ("Europe/Madrid", "Zaragoza"),
        "majorca": ("Europe/Madrid", "Majorca"), "mallorca": ("Europe/Madrid", "Mallorca"), "ibiza": ("Europe/Madrid", "Ibiza"),
        "bruges": ("Europe/Brussels", "Bruges"), "ghent": ("Europe/Brussels", "Ghent"), "lucerne": ("Europe/Zurich", "Lucerne"),
        "bavaria": ("Europe/Berlin", "Bavaria"), "tuscany": ("Europe/Rome", "Tuscany"), "oporto": ("Europe/Lisbon", "Porto"),
        "santorini": ("Europe/Athens", "Santorini"), "mykonos": ("Europe/Athens", "Mykonos"),
        "rhodes": ("Europe/Athens", "Rhodes"), "corfu": ("Europe/Athens", "Corfu"),
        "cologne": ("Europe/Berlin", "Cologne"), "kiev": ("Europe/Kyiv", "Kyiv"), "odessa ukraine": ("Europe/Kyiv", "Odesa"),
        "nuremberg": ("Europe/Berlin", "Nuremberg"), "hanover": ("Europe/Berlin", "Hanover"),
        "bangalore": ("Asia/Kolkata", "Bangalore"), "bombay": ("Asia/Kolkata", "Mumbai"),
        "calcutta": ("Asia/Kolkata", "Kolkata"), "madras": ("Asia/Kolkata", "Chennai"),
        "saigon": ("Asia/Ho_Chi_Minh", "Ho Chi Minh City"), "rangoon": ("Asia/Yangon", "Yangon"),
        "peking": ("Asia/Shanghai", "Beijing"), "canton": ("Asia/Shanghai", "Guangzhou"),
        "mexico city": ("America/Mexico_City", "Mexico City"), "cdmx": ("America/Mexico_City", "Mexico City"),
        "washington": ("America/New_York", "Washington, DC"), "washington state": ("America/Los_Angeles", "Washington state"),
        "vegas": ("America/Los_Angeles", "Las Vegas"), "nola": ("America/Chicago", "New Orleans"),
        "silicon valley": ("America/Los_Angeles", "Silicon Valley"), "cape cod": ("America/New_York", "Cape Cod"),
        "houston": ("America/Chicago", "Houston"),
        "houston tx": ("America/Chicago", "Houston"),
        "houston texas": ("America/Chicago", "Houston"),
        "dallas": ("America/Chicago", "Dallas"),
        "austin": ("America/Chicago", "Austin"),
        "san antonio": ("America/Chicago", "San Antonio"),
        "fort worth": ("America/Chicago", "Fort Worth"),
        "dc": ("America/New_York", "Washington, DC"),
        "washington dc": ("America/New_York", "Washington, DC"),
        "washington d c": ("America/New_York", "Washington, DC"),
        "district of columbia": ("America/New_York", "Washington, DC"),
        "boston": ("America/New_York", "Boston"),
        "philadelphia": ("America/New_York", "Philadelphia"),
        "philly": ("America/New_York", "Philadelphia"),
        "baltimore": ("America/New_York", "Baltimore"),
        "atlanta": ("America/New_York", "Atlanta"),
        "miami": ("America/New_York", "Miami"),
        "orlando": ("America/New_York", "Orlando"),
        "tampa": ("America/New_York", "Tampa"),
        "charlotte": ("America/New_York", "Charlotte"),
        "raleigh": ("America/New_York", "Raleigh"),
        "pittsburgh": ("America/New_York", "Pittsburgh"),
        "new york city": ("America/New_York", "New York"),
        "nashville": ("America/Chicago", "Nashville"),
        "memphis": ("America/Chicago", "Memphis"),
        "new orleans": ("America/Chicago", "New Orleans"),
        "minneapolis": ("America/Chicago", "Minneapolis"),
        "st louis": ("America/Chicago", "St. Louis"),
        "saint louis": ("America/Chicago", "St. Louis"),
        "kansas city": ("America/Chicago", "Kansas City"),
        "milwaukee": ("America/Chicago", "Milwaukee"),
        "oklahoma city": ("America/Chicago", "Oklahoma City"),
        "salt lake city": ("America/Denver", "Salt Lake City"),
        "slc": ("America/Denver", "Salt Lake City"),
        "seattle": ("America/Los_Angeles", "Seattle"),
        "portland": ("America/Los_Angeles", "Portland"),
        "portland oregon": ("America/Los_Angeles", "Portland"),
        "portland maine": ("America/New_York", "Portland, Maine"),
        "las vegas": ("America/Los_Angeles", "Las Vegas"),
        "san diego": ("America/Los_Angeles", "San Diego"),
        "san jose": ("America/Los_Angeles", "San Jose"),
        "sacramento": ("America/Los_Angeles", "Sacramento"),
        "oakland": ("America/Los_Angeles", "Oakland"),
        "sf": ("America/Los_Angeles", "San Francisco"),
        "ottawa": ("America/Toronto", "Ottawa"),
        "calgary": ("America/Edmonton", "Calgary"),
        "manchester": ("Europe/London", "Manchester"),
        "edinburgh": ("Europe/London", "Edinburgh")
    ]

    fileprivate static func groups(_ pattern: String, _ text: String) -> [String]? {
        guard let regex = try? NSRegularExpression(pattern: pattern),
              let match = regex.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)) else { return nil }
        return (0..<match.numberOfRanges).map { Range(match.range(at: $0), in: text).map { String(text[$0]) } ?? "" }
    }
}

struct ZoneConversion {
    var from: ZonePlace
    var to: ZonePlace
    var date: Date

    struct Problem: Error { let hint: String }

    static func parse(_ input: String, now: Date = Date(), local: TimeZone = .current) throws -> Self {
        let example = Problem(hint: "Try “Boston to Ireland, 9 am” or “14:30 London to Tokyo”.")
        guard input.utf8.count <= 200 else { throw example }
        func replace(_ pattern: String, _ with: String, in text: String) -> String {
            text.replacingOccurrences(of: pattern, with: with, options: .regularExpression)
        }
        var text = input.lowercased()
        for (pattern, with) in [
            (#"\bcongo\s*[-–]\s*"#, "congo "),
            (#"→|=>|->|\s[-–—]\s|\b(?:versus|vs|into)\b"#, " to "),
            (#"[’`]"#, "'"),
            // 9.30 and a.m., before other periods become spaces.
            (#"\b(\d{1,2})\.(\d{2})(?!\d)"#, "$1:$2"),
            (#"\b([ap])\.\s?m\b\.?"#, "$1m"),
            (#"\b(st|mt|ft)\."#, "$1 "), (#"[?!]"#, " "), (#"\s*,\s*"#, " , "), (#"\.(?=\s|$)"#, " "),
            (#"\bo'?clock\b"#, " "),
            (#"\b(\d{1,2})(\d{2})\s*([ap])m?\b"#, "$1:$2$3m"),
            (#"(?<![\d:])([01]\d|2[0-3])([0-5]\d)\b"#, "$1:$2"),
            (#"(\d)\s*([ap])\s?m?(?=\s|$)"#, "$1$2m"),
            (#"\b(?:noon|midday)\b"#, "12pm"), (#"\bmidnight\b"#, "12am"),
            // “What time is it in Dublin” and “9 am Boston time in Dublin” both name a destination.
            (#"\b(?:what(?:'?s| is| will)?(?: the)?(?: current)? time(?: is it| will it be| it is| be)?|what(?:'?s| is) it|current time|time)\s+in\b"#, " to "),
            (#"^\s*between (.+) and (.+)$"#, "$1 to $2"),
            (#"^\s*to (.+?) (?:when|if) (?:it'?s|it is|its) (.+)$"#, "$2 to $1"),
            (#"\b(?:when|if)?\s*(?:it'?s|it is)\b"#, " "),
            (#"\b(?:convert|from|at|now|right now|please)\b"#, " ")
        ] { text = replace(pattern, with, in: text) }
        let days = ["sunday","monday","tuesday","wednesday","thursday","friday","saturday"]
        let day = ZonePlace.groups(#"\b(today|tomorrow|yesterday|"# + days.joined(separator: "|") + #")\b"#, text)?[1]
        if let day { text = text.replacingOccurrences(of: day, with: " ") }
        let clock = ZonePlace.groups(#"(?:^|\s)(\d{1,2})(?::(\d{2}))?\s*(am|pm)?(?=\s|$)"#, text)
        if let clock, let match = text.range(of: clock[0]) { text.replaceSubrange(match, with: " ") }
        // A comma left between words means “Killarney, Ireland”, not Killarney to Ireland.
        text = replace(#"^[\s,]+|[\s,]+$|,(?=\s*(?:,|to\b|in\b))|(?<=\bto|\bin)\s*,"#, " ", in: text)
        let qualified = text.contains(",")
        text = text.replacingOccurrences(of: ",", with: " ").split(whereSeparator: \.isWhitespace).joined(separator: " ")
        while let word = ["in ", "to "].first(where: text.hasPrefix) { text.removeFirst(word.count) }
        guard !text.isEmpty else { throw example }
        let words = text.components(separatedBy: " ")
        // Try each “to” or “in”, since a place name can contain one.
        let joints = words.indices.filter { ["to", "in"].contains(words[$0]) }
        let loose = qualified || !joints.isEmpty
        func place(_ words: ArraySlice<String>) -> ZonePlace? {
            words.isEmpty ? nil : ZonePlace.resolve(words.joined(separator: " "), local: local, loose: loose)
        }
        var pair: (ZonePlace, ZonePlace)?
        for i in joints where pair == nil {
            // “9 am in Boston to Dublin” leaves a second joining word behind.
            let rest = words[(i + 1)...].drop { $0 == "to" || $0 == "in" }
            if let from = place(words[..<i]), let to = place(rest) { pair = (from, to) }
        }
        if pair == nil {
            // “Barrow in Furness” is one place.
            if words != ["to"], words != ["in"], let only = place(words[...]) { pair = (ZonePlace(local, name: "Your time"), only) }
            else if joints.isEmpty {
                // “Boston Dublin 9 am”
                for i in words.indices.dropFirst() where pair == nil {
                    if let from = place(words[..<i]), let to = place(words[i...]) { pair = (from, to) }
                }
            }
        }
        guard let (from, to) = pair else {
            let sides = joints.first.map { [words[..<$0], words[($0 + 1)...]] } ?? [words[...]]
            if let missing = sides.first(where: { !$0.isEmpty && place($0) == nil }) {
                throw Problem(hint: "Couldn’t find “\(missing.joined(separator: " ").capitalized)”. Try a nearby city or its country.")
            }
            throw example
        }
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = from.zone
        let shift: Int
        if let day, let weekday = days.firstIndex(of: day) {
            shift = (weekday + 1 - calendar.component(.weekday, from: now) + 7) % 7
        } else { shift = day == "tomorrow" ? 1 : day == "yesterday" ? -1 : 0 }
        guard let base = calendar.date(byAdding: .day, value: shift, to: now) else { throw example }
        guard let clock else { return Self(from: from, to: to, date: base) }
        guard var hour = Int(clock[1]), let minute = Int(clock[2].isEmpty ? "0" : clock[2]), minute < 60,
              clock[3].isEmpty ? (0...23).contains(hour) : (1...12).contains(hour) else {
            throw Problem(hint: "Use a valid time such as 9 am or 14:30.")
        }
        if !clock[3].isEmpty { hour = hour % 12 + (clock[3] == "pm" ? 12 : 0) }
        func instant(_ policy: Calendar.RepeatedTimePolicy) -> Date? {
            calendar.date(bySettingHour: hour, minute: minute, second: 0, of: base,
                          matchingPolicy: .strict, repeatedTimePolicy: policy)
        }
        guard let date = instant(.first), calendar.isDate(date, inSameDayAs: base) else {
            throw Problem(hint: "The clocks skip that time in \(from.name). Try another time.")
        }
        guard date == instant(.last) else {
            throw Problem(hint: "That time occurs twice in \(from.name). Use a UTC offset.")
        }
        return Self(from: from, to: to, date: date)
    }

    var difference: String {
        let minutes = (to.zone.secondsFromGMT(for: date) - from.zone.secondsFromGMT(for: date)) / 60
        guard minutes != 0 else { return "Same time" }
        let duration = [abs(minutes) >= 60 ? "\(abs(minutes) / 60)h" : "",
                        minutes % 60 != 0 ? "\(abs(minutes) % 60)m" : ""].filter { !$0.isEmpty }.joined(separator: " ")
        return duration + (minutes > 0 ? " ahead" : " behind")
    }

    var summary: String {
        [from, to].map { "\($0.name) · \(stamp(date, in: $0.zone))" }.joined(separator: " → ")
    }
}

struct ZoneChooser: View {
    @Binding var place: ZonePlace
    @Stored private var search = ""
    @Stored private var choosing = false
    let date: Date
    let label: String

    private var choices: [ZonePlace] {
        guard search.trimmingCharacters(in: .whitespaces).isEmpty else {
            var seen = Set<String>()
            let exact = [ZonePlace.resolve(search, local: .current)].compactMap { $0 }
            let found = Places.shared.search(search).compactMap { place in TimeZone(identifier: place.zone).map { ZonePlace($0, name: place.name) } }
            return (exact + found).filter { seen.insert($0.name).inserted }
        }
        return ["New York", "Chicago", "Denver", "Los Angeles", "London", "Dublin", "Paris", "Dubai", "Mumbai",
                "Singapore", "Tokyo", "Sydney", "UTC"].compactMap { ZonePlace.resolve($0, local: .current) }
    }

    var body: some View {
        Button {
            search = ""
            choosing = true
        } label: {
            HStack {
                Text(place.name)
                    .lineLimit(1).truncationMode(.tail)
                Image(systemName: "chevron.down").font(.caption)
            }
        }
        .accessibilityLabel("\(label) time zone, \(place.zone.identifier)")
        .popover(isPresented: $choosing) {
            VStack {
                TextField("Find a city or country", text: $search)
                ScrollView {
                    LazyVStack(alignment: .leading) {
                        let choices = choices
                        if choices.isEmpty { Text("No matching place").foregroundStyle(.secondary) }
                        ForEach(choices, id: \.name) { choice in
                            Button {
                                place = choice
                                choosing = false
                            } label: {
                                HStack {
                                    Text(choice.name).lineLimit(1)
                                    Spacer()
                                    Text(stamp(date, in: choice.zone, format: "h:mm a")).foregroundStyle(.secondary)
                                }.padding(.vertical, 4).contentShape(Rectangle())
                            }.buttonStyle(.plain)
                        }
                    }
                }
            }.padding(12).frame(width: 322, height: 244)
        }
    }
}

struct ZoneView: View {
    @Environment(\.colorScheme) private var scheme
    @FocusState private var typing: Bool
    var active: Bool
    @Stored private var query = ""
    @Stored private var result = ZoneConversion(from: ZonePlace(.current),
        to: ZonePlace(TimeZone(identifier: TimeZone.current.identifier == "Europe/London" ? "America/New_York" : "Europe/London") ?? .gmt),
        date: Date())
    @Stored private var problem: String?
    var copy: (String) -> Void

    private func update(_ input: String) {
        query = input
        problem = nil
        guard !input.trimmingCharacters(in: .whitespaces).isEmpty else { return }
        do { result = try ZoneConversion.parse(input) }
        catch { problem = (error as? ZoneConversion.Problem)?.hint ?? "Check the time and places." }
    }

    private func card(_ place: Binding<ZonePlace>, destination: Bool) -> some View {
        let zone = place.wrappedValue.zone
        let date = result.date
        return VStack(alignment: .leading, spacing: 3) {
            ZoneChooser(place: Binding(get: { place.wrappedValue }, set: { update(""); place.wrappedValue = $0 }),
                        date: date, label: destination ? "To" : "From")
                .buttonStyle(.plain).font(Brand.font(13, .semibold))
            Text(stamp(date, in: zone, format: "h:mm a"))
                .font(Brand.font(27, .semibold)).monospacedDigit()
            Text(stamp(date, in: zone, format: "EEE, MMM d · z"))
                .font(Brand.font(12)).foregroundStyle(.secondary)
        }
        .lineLimit(1).minimumScaleFactor(0.85)
        .padding(.horizontal, 13).frame(maxWidth: .infinity, minHeight: 94, alignment: .leading)
        .background(destination ? ToolColors(scheme: scheme).wash : Color.primary.opacity(0.05),
                    in: RoundedRectangle(cornerRadius: 12))
    }

    var body: some View {
        VStack(spacing: 12) {
            HStack(spacing: 8) {
                Image(systemName: "globe").foregroundStyle(.secondary)
                TextField("Boston to Ireland, 9 am", text: Binding(get: { query }, set: update))
                    .textFieldStyle(.plain).font(Brand.font(15)).accessibilityLabel("Convert time between places")
                    .focused($typing)
                    .onChange(of: active) { enabled in typing = enabled }
                    .onAppear { if active { typing = true } }
                    .task { await Task.detached(priority: .utility) { _ = Places.shared }.value }
                    .onSubmit { update(query) }
                if !query.isEmpty {
                    Button { update("") } label: { Image(systemName: "xmark.circle.fill").foregroundStyle(.secondary) }
                        .buttonStyle(.plain).accessibilityLabel("Clear query")
                }
            }
            .padding(.horizontal, 11).frame(height: 36)
            .background(Color.primary.opacity(0.07), in: RoundedRectangle(cornerRadius: 9))
            if let problem {
                Text(problem).foregroundStyle(.secondary).frame(maxWidth: .infinity, alignment: .leading)
                HStack {
                    ForEach(["9 am ET to PT", "Time in Dublin", "London to Tokyo, noon"], id: \.self) { sample in
                        Button(sample) { update(sample) }
                    }
                }.controlSize(.small)
            } else {
                HStack(spacing: 9) {
                    card($result.from, destination: false)
                    Button {
                        update("")
                        (result.from, result.to) = (result.to, result.from)
                    } label: {
                        Image(systemName: "arrow.left.arrow.right").frame(width: 28, height: 32)
                    }.buttonStyle(.plain).accessibilityLabel("Swap time zones")
                    card($result.to, destination: true)
                }
                HStack(spacing: 8) {
                    DatePicker("Source date and time", selection: Binding(get: { result.date }, set: { update(""); result.date = $0 }),
                               displayedComponents: [.date, .hourAndMinute])
                        .labelsHidden().environment(\.timeZone, result.from.zone).controlSize(.small)
                    Button("Now") { update(""); result.date = Date() }.controlSize(.small)
                    Spacer(minLength: 0)
                    Text(result.difference).font(Brand.font(12)).foregroundStyle(.secondary).lineLimit(1)
                    Button("Copy") { copy(result.summary) }.buttonStyle(ToolAction())
                }
            }
        }
    }
}

struct UnitView: View {
    @Environment(\.colorScheme) private var scheme
    @Stored private var group = 0
    @Stored private var value = "5"
    @Stored private var from = "mi"
    @Stored private var to = "km"
    var copy: (String) -> Void
    var body: some View {
        let conversion = Conversion.groups[group]
        let answer = conversion.convert(value, from: from, to: to).map { String(format: "%.10g", $0) }
        VStack(spacing: 16) {
            Picker("Measure", selection: $group) {
                ForEach(Conversion.groups.indices, id: \.self) { i in Text(Conversion.groups[i].name).tag(i) }
            }.onChange(of: group) { index in
                let units = Conversion.groups[index].units
                from = units[0]
                to = units[1]
            }
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 10) {
                    Picker("From", selection: $from) {
                        ForEach(conversion.units, id: \.self) { Text($0) }
                    }
                    TextField("Value", text: $value).textFieldStyle(.plain).font(Brand.font(26, .medium))
                }
                .padding(14).frame(maxWidth: .infinity, minHeight: 98)
                .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 13))
                Button { (from, to) = (to, from) } label: {
                    Image(systemName: "arrow.left.arrow.right").frame(width: 26, height: 32)
                }.buttonStyle(.plain).accessibilityLabel("Swap units")
                VStack(alignment: .leading, spacing: 10) {
                    Picker("To", selection: $to) {
                        ForEach(conversion.units, id: \.self) { Text($0) }
                    }
                    Text(answer ?? "Enter a number").font(Brand.font(26, .medium))
                        .lineLimit(1).minimumScaleFactor(0.5).textSelection(.enabled)
                }
                .padding(14).frame(maxWidth: .infinity, minHeight: 98)
                .background(ToolColors(scheme: scheme).wash, in: RoundedRectangle(cornerRadius: 13))
            }
            HStack {
                Spacer()
                Button("Copy result") { if let answer { copy(answer) } }.buttonStyle(ToolAction()).disabled(answer == nil)
            }
        }
    }
}

struct PaletteView: View {
    @Stored private var input = "#E6BE58"
    @Stored private var sampler = NSColorSampler()
    var copy: (String) -> Void

    var body: some View {
        let colors = Palette.colors(input)
        VStack(spacing: 16) {
            HStack {
                TextField("#RRGGBB", text: $input).font(.system(.title3, design: .monospaced))
                    .textFieldStyle(.roundedBorder).accessibilityLabel("Base hex color")
                Button {
                    sampler.show { color in
                        if let color { input = Palette.hex(color) }
                    }
                } label: { Label("Pick", systemImage: "eyedropper") }
                Button("Copy all") { copy(colors.map(Palette.hex).joined(separator: " ")) }.buttonStyle(ToolAction()).disabled(colors.isEmpty)
            }
            if colors.isEmpty {
                Text("Enter a three- or six-digit hex color.").foregroundStyle(.secondary)
            } else {
                HStack(spacing: 6) {
                    ForEach(colors.indices, id: \.self) { i in
                        let hex = Palette.hex(colors[i])
                        Button {
                            copy(hex)
                        } label: {
                            VStack {
                                RoundedRectangle(cornerRadius: 10)
                                    .fill(Color(nsColor: colors[i])).frame(height: 112)
                                    .overlay(RoundedRectangle(cornerRadius: 10).stroke(.primary.opacity(0.12)))
                                Text(hex).font(.system(size: 12, design: .monospaced))
                            }
                        }.buttonStyle(.plain).accessibilityLabel("Copy \(hex)")
                    }
                }
            }
        }
    }
}

struct ToolsPanel: View {
    @ObservedObject var shelf: Shelf
    @Stored private var copied = false
    @Stored private var reset: Task<Void, Never>?

    private func copy(_ content: String) {
        NSPasteboard.general.clearContents()
        copied = NSPasteboard.general.setString(content, forType: .string)
        reset?.cancel()
        reset = Task { @MainActor in
            try? await Task.sleep(for: .seconds(1.4))
            if !Task.isCancelled { copied = false }
        }
    }

    @Environment(\.colorScheme) private var scheme
    @Stored private var hovered: Tool?

    var body: some View {
        let colors = ToolColors(scheme: scheme)
        HStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Quick Tools").font(Brand.font(13, .semibold))
                    .foregroundStyle(colors.muted).padding(.leading, 11).padding(.bottom, 9)
                ForEach(Tool.available, id: \.self) { tool in
                    let selected = shelf.tab == tool
                    Button { shelf.tab = tool } label: {
                        HStack(spacing: 10) {
                            Image(systemName: tool.icon).font(.system(size: 15, weight: .medium)).frame(width: 18)
                            Text(tool.rawValue).font(Brand.font(13, selected ? .semibold : .regular))
                        }
                        .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 11).frame(height: 36)
                        .foregroundStyle(selected ? colors.accent : colors.ink.opacity(0.84))
                        .background(selected ? colors.wash : colors.ink.opacity(hovered == tool ? 0.06 : 0),
                                    in: RoundedRectangle(cornerRadius: 10))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
                    .onHover { over in hovered = over ? tool : nil }
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 10).padding(.top, 44).padding(.bottom, 12)
            .frame(width: 156).background(colors.rail)
            Divider()
            VStack(alignment: .leading, spacing: 19) {
                if shelf.tab != .awake {
                    Text(shelf.tab.rawValue).font(Brand.font(26, .medium))
                }
                ZStack(alignment: .top) {
                    CountdownView(shelf: shelf).visible(shelf.tab == .timer)
                    if shelf.tab == .awake { KeepAwakeView(awake: shelf.awake) }
                    ZoneView(active: shelf.tab == .zones, copy: copy).visible(shelf.tab == .zones)
                    UnitView(copy: copy).visible(shelf.tab == .units)
                    PaletteView(copy: copy).visible(shelf.tab == .palette)
                    if shelf.tab == .windows { WindowsView(manager: shelf.windows) }
                }.frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
            }
            .padding(.horizontal, 25).padding(.top, shelf.tab == .awake ? 24 : 30).padding(.bottom, 22)
        }
        .frame(width: shelf.tab.panelSize.width, height: shelf.tab.panelSize.height)
        .font(Brand.font(13)).foregroundStyle(colors.ink)
        .background(colors.paper)
        .tint(scheme == .dark ? Color(red: 0.81, green: 0.55, blue: 0.30) : colors.accent)
        .overlay(alignment: .topTrailing) {
            if copied { Label("Copied", systemImage: "checkmark").foregroundStyle(.secondary).padding(.trailing, 20).padding(.top, 7) }
        }
        .ignoresSafeArea()
        .onExitCommand { NSApp.keyWindow?.performClose(nil) }
    }
}

extension View {
    func visible(_ shown: Bool) -> some View {
        opacity(shown ? 1 : 0).disabled(!shown).allowsHitTesting(shown).accessibilityHidden(!shown)
    }
}

#if !TOOLS_TEST && !BRAINZ_DESKTOP
@main
struct QuickTools {
    @MainActor static func main() throws {
        let arguments = Array(CommandLine.arguments.dropFirst())
        if !arguments.isEmpty {
            let result: Any
            switch arguments.first {
            case "palette" where arguments.count == 2:
                let colors = Palette.colors(arguments[1])
                guard !colors.isEmpty else { exit(2) }
                result = colors.map(Palette.hex)
            case "convert" where arguments.count == 4:
                guard let value = Conversion.groups.lazy.compactMap({ $0.convert(arguments[1], from: arguments[2], to: arguments[3]) }).first else { exit(2) }
                result = ["value": value, "unit": arguments[3]] as [String: Any]
            case "zone" where arguments.count == 3:
                guard let instant = ISO8601DateFormatter().date(from: arguments[1]),
                      let zone = TimeZone(identifier: arguments[2]) else { exit(2) }
                result = ["time": stamp(instant, in: zone, format: "yyyy-MM-dd'T'HH:mm:ssXXX")]
            default: exit(2)
            }
            print(String(decoding: try JSONSerialization.data(withJSONObject: result), as: UTF8.self))
            return
        }

        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        let menu = NSMenu()
        menu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        menu.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        app.mainMenu = menu
        let signal = Notification.Name("app.brainz.tools.open.\(getuid())")
        let lock = open(FileManager.default.temporaryDirectory.appendingPathComponent("brainz-quick-tools.lock").path,
                        O_CREAT | O_RDWR | O_NOFOLLOW, 0o600)
        guard lock >= 0 else { exit(1) }
        defer { close(lock) }
        if flock(lock, LOCK_EX | LOCK_NB) != 0 {
            guard errno == EWOULDBLOCK else { exit(1) }
            DistributedNotificationCenter.default().postNotificationName(signal, object: nil, userInfo: nil, deliverImmediately: true)
            return
        }
        let shelf = Shelf()
        DistributedNotificationCenter.default().addObserver(shelf, selector: #selector(Shelf.reopen(_:)), name: signal, object: nil)
        withExtendedLifetime(shelf) {
            shelf.show()
            app.run()
        }
    }
}
#endif
