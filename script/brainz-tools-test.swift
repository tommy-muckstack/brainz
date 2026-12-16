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
        print("Passed timer, unit conversion, daylight saving, day rollover and palette checks")
    }
}
