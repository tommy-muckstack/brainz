import AppKit
import NaturalLanguage

@main
struct SelectionChecks {
    @MainActor static func main() throws {
        _ = NSApplication.shared
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        let service = SelectionService.shared
        service.install { bytes, count in
            guard let bytes else { return false }
            return String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self) == "  🎨 #E6BE58  "
        }
        for sample in ["  🎨 #E6BE58  ", " ", String(repeating: "🧠", count: 8193), "bad\0text", "unaccepted"] {
            board.clearContents()
            precondition(board.setString(sample, forType: .string))
            var failure: NSString?
            service.useSelection(board, userData: nil, error: &failure)
            precondition((failure == nil) == (sample == "  🎨 #E6BE58  "))
        }
        func mask(_ values: [String]) throws -> UInt32 {
            let data = try JSONEncoder().encode(values)
            return data.withUnsafeBytes { raw in
                relatedLabels(raw.bindMemory(to: UInt8.self).baseAddress!, raw.count)
            }
        }
        let query = "Where do new customers finish the onboarding process?"
        let tooMany = try mask(Array(repeating: query, count: 14))
        let result = try mask([query, query, "Mountain hiking trail weather forecasts"])
        precondition(tooMany == 0 && result & 2 == 0)
        if NLEmbedding.sentenceEmbedding(for: .english) != nil {
            precondition(result & 1 == 1)
            print("Matched the same English question and excluded unrelated text")
        } else {
            precondition(result == 0)
            print("No English embedding installed. Verified abstention.")
        }
        print("Passed selection Service checks with a dedicated test pasteboard")
    }
}
