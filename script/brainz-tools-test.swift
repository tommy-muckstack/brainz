import Foundation
import AppKit

@main
struct ToolsChecks {
    @MainActor static func main() throws {
        precondition(PresentationFit.frame(in: CGRect(x: 0, y: 0, width: 5120, height: 1440)) ==
            CGRect(x: 1280, y: 0, width: 2560, height: 1440))
        let usable = CGRect(x: -1550, y: -225, width: 1531, height: 2111)
        let fitted = PresentationFit.frame(in: usable)
        precondition(usable.contains(fitted) && abs(fitted.midY - usable.midY) <= 1 && fitted.width == usable.width)
        let now = Date(timeIntervalSince1970: 100)
        precondition(Countdown.seconds("5") == 300)
        precondition(Countdown.seconds("1:09") == 69)
        for invalid in ["", "0", "0:00", "1:60", "-1", "1440:01", "3:2:1", "1:"] {
            precondition(Countdown.seconds(invalid) == nil)
        }
        var timer = Countdown(seconds: 10, now: now)
        var other = Countdown(seconds: 5, now: now)
        timer.toggle(now.addingTimeInterval(2))
        precondition(timer.remaining == 8 && timer.deadline == nil)
        precondition(other.tick(now.addingTimeInterval(5)))
        precondition(!other.tick(now.addingTimeInterval(6)))
        timer.toggle(now.addingTimeInterval(45))
        precondition(!timer.tick(now.addingTimeInterval(52)))
        precondition(timer.tick(now.addingTimeInterval(53)))
        timer.toggle(now.addingTimeInterval(54))
        precondition(timer.remaining == 10)
        let length = Conversion.groups[0]
        precondition(length.convert("5", from: "mi", to: "km") == 8.04672)
        precondition(length.convert("5", from: "mi", to: "kg") == nil)
        precondition(length.convert("nan", from: "mi", to: "km") == nil)
        for group in Conversion.groups {
            for source in group.units {
                for target in group.units {
                    let number = group.convert("13.75", from: source, to: target)!
                    let back = group.convert(String(number), from: target, to: source)!
                    precondition(abs(back - 13.75) < 0.000001)
                }
            }
        }
        precondition(Conversion.groups[2].convert("32", from: "°F", to: "°C") == 0)
        let zone = TimeZone(identifier: "America/New_York")!
        let dates = ISO8601DateFormatter()
        precondition(stamp(dates.date(from: "2026-03-08T06:59:00Z")!, in: zone, format: "HH:mm XXX") == "01:59 -05:00")
        precondition(stamp(dates.date(from: "2026-03-08T07:00:00Z")!, in: zone, format: "HH:mm XXX") == "03:00 -04:00")
        precondition(stamp(dates.date(from: "2026-01-01T00:00:00Z")!, in: zone, format: "yyyy-MM-dd") == "2025-12-31")
        precondition(Palette.colors("invalid").isEmpty)
        precondition(Palette.colors("#fff").map(Palette.hex).first == "#FFFFFF")
        precondition(Palette.colors("#DE5278").map(Palette.hex).first == "#DE5278")
        precondition(Palette.colors("123456").count == 5)
        try checkZones()
        checkAwake()
        checkWindows()
        try checkWorkspaces()
        print("Passed timer, conversion, time zone, palette, layout, pane assignment, split sizing, swap, rollback and restore checks")
    }

    static func checkZones() throws {
        let local = TimeZone(identifier: "America/New_York")!
        let dates = ISO8601DateFormatter()
        let winter = dates.date(from: "2026-12-22T11:00:00Z")!
        func convert(_ query: String, _ now: Date = winter) throws -> ZoneConversion {
            try ZoneConversion.parse(query, now: now, local: local)
        }
        for input in ["Boston to Iceland, 9 am", "9am Boston to Iceland", "Boston 9 a.m. in Iceland", "9:00 ET → Reykjavík", "9am in Iceland"] {
            let answer = try convert(input)
            precondition(answer.from.zone == local && answer.to.zone.identifier == "Atlantic/Reykjavik")
            precondition(answer.date == dates.date(from: "2026-12-22T14:00:00Z")!)
            precondition(answer.difference == "5h ahead")
        }
        let summer = try convert("Boston to Iceland, 9 am", dates.date(from: "2026-07-01T12:00:00Z")!)
        precondition(summer.summary.contains("Boston") && summer.summary.contains("Iceland") && summer.difference == "4h ahead")
        let live = try convert("what time is it in Tokyo?")
        precondition(live.date == winter && live.to.zone.identifier == "Asia/Tokyo")
        let offset = try convert("14:30 UTC+05:30 to UTC")
        precondition(offset.difference == "5h 30m behind")
        let future = try convert("11:30pm in Houston, TX to Tokyo tomorrow")
        precondition(stamp(future.date, in: future.to.zone, format: "yyyy-MM-dd HH:mm") == "2026-12-24 14:30")
        let reverse = try convert("Iceland to Boston, midnight Friday")
        precondition(stamp(reverse.date, in: local, format: "EEE HH:mm") == "Thu 19:00")
        // Every country and territory with a clock of its own.
        let english = Locale(identifier: "en_US")
        for region in Locale.Region.isoRegions where region.identifier.count == 2 && region.subRegions.isEmpty {
            guard !["BV", "HM"].contains(region.identifier), let name = english.localizedString(forRegionCode: region.identifier) else { continue }
            precondition((try? convert("Boston to \(name), 9 am")) != nil, name)
        }
        for id in TimeZone.knownTimeZoneIdentifiers { precondition(ZonePlace.resolve(id, local: local)?.zone.identifier == id, id) }
        for phrase in ["Boston to Ireland, 9 am", "9.00am Boston to Dublin", "0900 Boston to Dublin", "9am Boston time in Ireland",
                       "what time is it in Ireland when it's 9am in Boston", "if it's 9am in Boston what time is it in Ireland",
                       "Boston, MA to Killarney, Ireland, 9 am", "Boston Ireland 9am", "9am my time in Ireland", "Boston - Ireland 9am"] {
            let answer = try convert(phrase)
            precondition(answer.to.zone.identifier == "Europe/Dublin" && answer.date == dates.date(from: "2026-12-22T14:00:00Z")!, phrase)
        }
        for (name, id) in ["Cambridge, MA": "America/New_York", "Cambridge, UK": "Europe/London", "Paris, Texas": "America/Chicago",
                           "London, Ontario": "America/Toronto", "Georgia": "America/New_York", "Tbilisi, Georgia": "Asia/Tbilisi",
                           "The Hague": "Europe/Amsterdam", "the Netherlands": "Europe/Amsterdam", "St. John's": "America/St_Johns",
                           "Barrow in Furness": "Europe/London", "São Paulo": "America/Sao_Paulo", "Łódź": "Europe/Warsaw"] {
            precondition(ZonePlace.resolve(name, local: local)?.zone.identifier == id, name)
        }
        for invalid in ["Boston to Irelnd", "25:00 London", "9:60 am Tokyo", "0pm Boston", "Boston to", ""] {
            precondition((try? convert(invalid)) == nil)
        }
        precondition((try? convert("Boston to UTC, 2:30am", dates.date(from: "2026-03-08T12:00:00Z")!)) == nil)
        precondition((try? convert("Boston to UTC, 1:30am", dates.date(from: "2026-11-01T12:00:00Z")!)) == nil)
    }

    /// Every layout on every kind of display, including apps that refuse to be narrow.
    static func checkFitting() {
        // 49-inch 5120x1440 with and without the Dock, 34-inch, 4K, 13- and 14-inch, scaled, portrait, small.
        let displays = [CGSize(width: 5120, height: 1415), CGSize(width: 5120, height: 1340), CGSize(width: 3440, height: 1415),
                        CGSize(width: 3840, height: 2135), CGSize(width: 2560, height: 1415), CGSize(width: 1512, height: 874),
                        CGSize(width: 1440, height: 800), CGSize(width: 1280, height: 720), CGSize(width: 1080, height: 1895), CGSize(width: 1024, height: 665)]
        let demands: [[CGFloat]] = [[200, 200, 200, 200, 200], [500, 500, 500, 500, 500], [760, 200, 200, 500, 200], [200, 940, 400, 200, 200], [320, 320, 940, 320, 320]]
        for origin in [CGPoint(x: 0, y: 25), CGPoint(x: -5120, y: -300), CGPoint(x: 1512, y: 25)] {
            for display in displays {
                let area = CGRect(origin: origin, size: display)
                precondition(Set(Tiling.choices(for: display)).count == Tiling.choices(for: display).count)
                for style in Tiling.allCases {
                    for widths in demands {
                        let least = widths.prefix(style.columns.joined().count).map { CGSize(width: $0, height: 300) }
                        let frames = style.frames(in: area, least: Array(least))
                        let needed = style.columns.reduce(0) { $0 + ($1.map { least[$0].width }.max() ?? 0) }
                        for (index, frame) in frames.enumerated() {
                            precondition(area.contains(frame) && frame.width >= min(least[index].width, area.width) - 1)
                        }
                        if needed <= area.width {
                            precondition(frames.reduce(0) { $0 + $1.width * $1.height } == area.width * area.height)
                            for (a, b) in zip(frames.indices, frames.indices.dropFirst()) { precondition(frames[a].intersection(frames[b]).isEmpty) }
                        }
                    }
                }
            }
        }
        let desk = CGRect(x: 0, y: 25, width: 5120, height: 1415)
        precondition(Tiling.choices(for: desk.size).first == .desk && Tiling.choices(for: CGSize(width: 1512, height: 874)).first == .split)
        precondition(Tiling.quad.frames(in: desk).map(\.width) == [1280, 1280, 1280, 1280])
        precondition(Tiling.desk.frames(in: desk, ratio: 0.6).map(\.width) == [1024, 3072, 1024])
        let studio = Tiling.studio.frames(in: desk)
        precondition(studio[1] == CGRect(x: 1280, y: 25, width: 2560, height: 1415) && studio[0].maxY == studio[3].minY)
        // A 13-inch Mac: the sides grow to what the apps need and the center gives way.
        let laptop = CGRect(x: 0, y: 33, width: 1512, height: 874)
        precondition(Tiling.desk.frames(in: laptop, least: [500, 320, 500].map { CGSize(width: $0, height: 200) }).map(\.width) == [500, 512, 500])
        precondition(Placement.anchor(CGSize(width: 500, height: 874), to: CGRect(x: 1134, y: 33, width: 378, height: 874), in: laptop).maxX == 1512)
        // The timer pill stays in the corner, clear of the meeting recorder.
        let visible = CGRect(x: 0, y: 75, width: 1512, height: 874)
        let corner = TimerPills.frame(count: 1, in: visible, avoiding: nil)
        precondition(corner.maxX == 1488 && corner.maxY == 925 && TimerPills.size(9) == TimerPills.size(4))
        let recorder = CGRect(x: 1200, y: 860, width: 288, height: 63)
        precondition(!TimerPills.frame(count: 3, in: visible, avoiding: recorder).intersects(recorder))
    }

    static func checkAwake() {
        let start = Date(timeIntervalSince1970: 1000)
        precondition(Tool.available == [.timer, .awake, .zones, .units, .palette, .windows])
        precondition(Tool.available.allSatisfy { $0.panelSize.width == Tool.awake.panelSize.width })
        precondition(Tool.awake.panelSize.height > Tool.timer.panelSize.height)
        var session = AwakeSession()
        precondition(!session.active && !session.display && session.options.isEmpty)
        for duration in AwakeDuration.allCases {
            session.duration = duration
            session.start(at: start)
            precondition(session.options == [.idleSystemSleepDisabled])
            if let seconds = duration.seconds {
                session.refresh(at: start.addingTimeInterval(seconds - 0.1), battery: 21)
                precondition(session.remaining(at: start.addingTimeInterval(seconds - 0.1)) == "00:01")
                session.refresh(at: start.addingTimeInterval(seconds), battery: 21)
                precondition(!session.active)
            } else {
                session.refresh(at: start.addingTimeInterval(86400), battery: nil)
                precondition(session.active && session.remaining(at: start) == nil)
                session.stop()
            }
        }
        session.duration = .two
        session.display = true
        session.start(at: start)
        precondition(session.remaining(at: start) == "2:00:00")
        precondition(session.options.contains(.idleDisplaySleepDisabled))
        session.set(.recording, active: true)
        session.refresh(at: start.addingTimeInterval(7200), battery: nil)
        precondition(session.recordingActive && !session.manual && session.options == [.idleSystemSleepDisabled])
        session.set(.agent, active: true)
        session.set(.agent, active: true)
        session.set(.recording, active: false)
        session.set(.agent, active: false)
        precondition(session.active && session.agentsActive)
        session.set(.crew, active: true)
        session.set(.agent, active: false)
        precondition(session.agentsActive)
        session.stop()
        session.set(.crew, active: true)
        precondition(!session.active)
        session.set(.crew, active: false)
        session.set(.crew, active: true)
        precondition(session.active)
        session.forAgents = false
        precondition(!session.active)
        session.forRecording = false
        session.set(.recording, active: true)
        precondition(!session.active)
        session.forRecording = true
        session.start(at: start)
        session.refresh(at: start, battery: 20)
        precondition(session.lowBattery && !session.manual && session.options.isEmpty)
        session.refresh(at: start, battery: nil)
        precondition(!session.active)
        session.start(at: start)
        precondition(session.active)
        print("Passed Keep Awake durations, display, overlap, cancellation, automatic preferences and low battery checks")
    }

    static func checkWorkspaces() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let a = ProjectScope(directory: root.path, brain: String(repeating: "a", count: 64), projectID: "sample", name: "Demo")
        let b = ProjectScope(directory: root.path, brain: String(repeating: "b", count: 64), projectID: "sample", name: "Demo")
        let screen = CGRect(x: -1441, y: 26, width: 1441, height: 831)
        let desk = UUID().uuidString
        func slot(_ display: String, _ index: Int, unique: Bool = true) -> DeskSlot {
            DeskSlot(bundle: "org.example.Test", display: display, frame: Tiling.desk.frames(in: screen)[index], area: screen, unique: unique)
        }
        let left = slot(desk, 0), right = slot(desk, 2)
        precondition(left.frame(in: screen) == Tiling.desk.frames(in: screen)[0])
        let laptop = DeskLayout(projectID: "sample", profile: ["built-in"], resume: false, automatic: false, slots: [slot("built-in", 1)])
        let wide = DeskLayout(projectID: "sample", profile: [desk], resume: true, automatic: false, slots: [left, right])
        try LayoutStore.update(a, profile: laptop.profile, with: laptop)
        try LayoutStore.update(a, profile: wide.profile, with: wide)
        let saved = try LayoutStore.load(a), untouched = try LayoutStore.load(b)
        precondition(saved.layouts.count == 2 && untouched.layouts.isEmpty)
        let ambiguous = [left.bundle: [1, 2]]
        precondition(wide.match(available: ambiguous, live: [:]).isEmpty)
        precondition(wide.match(available: ambiguous, live: [left.id: 1, right.id: 1]).count == 1)
        precondition(wide.match(available: ambiguous, live: [left.id: 2, right.id: 1]).count == 2)
        precondition(wide.match(available: [left.bundle: [3]], live: [left.id: 2, right.id: 1]).isEmpty)
        precondition(laptop.match(available: [left.bundle: [3]], live: [:]).count == 1)
        precondition(laptop.match(available: ambiguous, live: [:]).isEmpty)
        try LayoutStore.update(a, profile: wide.profile, with: nil)
        let remaining = try LayoutStore.load(a)
        precondition(remaining.layouts == [laptop])
        for bytes in [Data("bad data".utf8), Data(#"{"version":2,"layouts":[]}"#.utf8)] {
            try bytes.write(to: a.url)
            do { try LayoutStore.update(a, profile: laptop.profile, with: laptop); preconditionFailure("overwritten") }
            catch { let old = try Data(contentsOf: a.url); precondition(old == bytes) }
        }
        print("Passed workspace scope, persistence, display round trip, matching and recovery checks")
    }

    static func checkWindows() {
        let layouts = WindowLayout.allCases
        precondition(Set(layouts.map(\.rawValue)).count == layouts.count)
        let main = CGRect(x: 0, y: 26, width: 1440, height: 830)
        let other = CGRect(x: -1919, y: -402, width: 1919, height: 1031)
        let window = CGRect(x: -545, y: 48, width: 655, height: 405)
        precondition(WindowLayout.display(for: window, in: [main, other]) == other)
        precondition(WindowLayout.display(for: main, in: [other, main]) == main)
        precondition(WindowLayout.display(for: main, in: []) == nil)
        for screen in [main, other] {
            func tile(_ layout: WindowLayout) -> CGRect { layout.frame(in: screen, current: window) }
            let flipped = WindowLayout.flip(screen, primaryHeight: 900)
            precondition(WindowLayout.flip(flipped, primaryHeight: 900) == screen)
            precondition(tile(.center).size == window.size)
            precondition(abs(tile(.center).midX - screen.midX) <= 0.5 && abs(tile(.center).midY - screen.midY) <= 0.5)
            precondition(tile(.fill) == screen)
            precondition(tile(.northwest).union(tile(.southwest)) == tile(.left))
            precondition(tile(.northeast).union(tile(.southeast)) == tile(.right))
            precondition(tile(.northwest).union(tile(.northeast)) == tile(.top))
            precondition(tile(.southwest).union(tile(.southeast)) == tile(.bottom))
            precondition(tile(.left).maxX == tile(.right).minX && tile(.left).union(tile(.right)) == screen)
            precondition(tile(.top).maxY == tile(.bottom).minY && tile(.top).union(tile(.bottom)) == screen)
            precondition(tile(.first).maxX == tile(.middle).minX && tile(.last).minX == tile(.middle).maxX)
            precondition(tile(.first).union(tile(.middle)) == tile(.leading))
            precondition(tile(.last).union(tile(.middle)) == tile(.trailing))
            precondition(tile(.first).union(tile(.trailing)) == screen)
            func edge(_ x: CGFloat, _ y: CGFloat) -> WindowLayout? {
                WindowLayout.edge(at: CGPoint(x: screen.minX + screen.width * x, y: screen.minY + screen.height * y), in: screen)
            }
            precondition(edge(0, 0) == .northwest && edge(1, 0) == .northeast)
            precondition(edge(0, 1) == .southwest && edge(1, 1) == .southeast)
            precondition(edge(0, 0.5) == .left && edge(1, 0.5) == .right)
            precondition(edge(0.5, 0) == .fill && edge(0.5, 0.5) == nil && edge(-0.1, 0) == nil)
            precondition(edge(0.2, 1) == .first && edge(0.5, 1) == .middle && edge(0.8, 1) == .last)
        }
        let wide = CGRect(x: 0, y: 0, width: 5120, height: 1440)
        precondition(Tiling.desk.frames(in: wide).map(\.width) == [1280, 2560, 1280])
        for width in [3440, 1471, 1080] {
            let area = CGRect(x: -40, y: 25, width: width, height: 1441)
            let columns = [WindowLayout.outerLeft, .innerLeft, .innerRight, .outerRight].map { $0.frame(in: area, current: area) }
            precondition(columns.map(\.width).reduce(0, +) == area.width)
            precondition(columns[1].union(columns[2]) == Tiling.desk.frames(in: area)[1])
            precondition(columns[3].maxX == area.maxX)
        }
        precondition(Placement.fit(other, in: [main]) == main)
        precondition(Placement.close(main, main.offsetBy(dx: 2, dy: -1)))
        precondition(!Placement.close(main, main.offsetBy(dx: 3, dy: 0)))
        let pair = [Move(target: 0, before: main, after: other), Move(target: 1, before: other, after: main)]
        var frames = [main, other]
        let failed = Placement.execute(pair, atomic: true, read: { frames[$0] }, write: { change in
            guard change.target != 1 else { return false }
            frames[change.target] = change.after
            return true
        })
        precondition(failed.changes.isEmpty && frames == [main, other])
        let swapped = Placement.execute(pair, atomic: true, read: { frames[$0] }, write: { frames[$0.target] = $0.after; return true })
        precondition(swapped.changes.count == 2 && frames == [other, main])
        frames[1] = window
        let undo = Placement.execute(pair.map { $0.reversed() }, atomic: false, read: { frames[$0] }, write: { frames[$0.target] = $0.after; return true })
        precondition(undo.missed == 1 && frames == [main, window])
        let unavailable = Placement.execute(pair, atomic: true, read: { _ in nil }, write: { _ in fatalError() })
        precondition(unavailable.missed == 2)
        var draft = Arrangement<Int>()
        draft.assign(1, to: 0)
        draft.assign(2, to: 1)
        draft.assign(1, to: 1)
        precondition(draft.panes == [2, 1])
        draft.assign(nil, to: 0)
        draft.assign(1, to: 0)
        precondition(draft.panes == [1, nil])
        draft.change(.grid)
        draft.assign(4, to: 3)
        draft.assign(5, to: 4)
        precondition(draft.panes == [1, nil, nil, 4])
        draft.change(.wide)
        precondition(draft.panes == [1, 4])
        draft.resize(1)
        precondition(draft.ratio == 0.75)
        draft.resize(0.03)
        precondition(draft.ratio == 0.25)
        draft.resize(0.51)
        precondition(draft.ratio == 0.5)
        for style in Tiling.allCases {
            draft.change(style)
            for percent in [0.25, 0.4, 0.5, 0.75] {
                draft.resize(percent)
                let panes = style.frames(in: other, ratio: draft.ratio)
                precondition(panes.count == draft.panes.count)
                precondition(panes.reduce(0, { $0 + $1.width * $1.height }) == other.width * other.height)
                for (index, rect) in panes.enumerated() {
                    precondition(other.contains(rect))
                    precondition(panes.prefix(index).allSatisfy { $0.intersection(rect).isEmpty })
                }
            }
        }
        checkFitting()
        var history = WindowHistory<Int>()
        history.remember(1, from: window, to: main)
        history.remember(2, from: main, to: other)
        history.remember(1, from: main, to: other)
        precondition(history.original(for: 1) == window && history.original(for: 2) == main)
        history.forget(2)
        precondition(history.original(for: 2) == nil && history.original(for: 1) == window)
        history.remember(1, from: main, to: window)
        precondition(history.original(for: 1) == main)
        for key in 2...33 { history.remember(key, from: main, to: other) }
        precondition(history.original(for: 1) == nil && history.original(for: 33) == main)
    }
}
