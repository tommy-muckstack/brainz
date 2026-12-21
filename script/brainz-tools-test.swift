import Foundation
import AppKit

@main
struct ToolsChecks {
    @MainActor static func main() throws {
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
        checkWindows()
        print("Passed timer, conversion, time zone, palette, layout, pane assignment, split sizing, shortcut, drag and restore checks")
    }

    static func checkWindows() {
        let layouts = WindowLayout.allCases
        precondition(layouts.count == 16 && Set(layouts.map { $0.key.0 }).count == layouts.count)
        // Control-Option-N/V/M already belong to the avatar.
        precondition(Set(layouts.map { $0.key.0 }).isDisjoint(with: [0x2D, 0x09, 0x2E]))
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
        let start = CGPoint(x: 90, y: 120), end = CGPoint(x: 0, y: 210)
        precondition(WindowManager.followsPointer(from: .zero, to: CGPoint(x: -90, y: -90), start: start, end: end))
        precondition(!WindowManager.followsPointer(from: .zero, to: .zero, start: start, end: end))
        precondition(!WindowManager.followsPointer(from: .zero, to: CGPoint(x: 10, y: -10), start: start, end: end))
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
