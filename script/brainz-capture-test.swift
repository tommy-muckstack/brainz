import AVFoundation
import Foundation

@main
struct CaptureChecks {
    static func main() async throws {
        let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try privateFolder(root)
        defer { try? files.removeItem(at: root) }

        let entry = Entry(id: UUID(), kind: .screenshot, captured: formatter.string(from: Date()))
        let folder = root.appendingPathComponent(entry.id.uuidString)
        try privateFolder(folder)
        try JSONEncoder().encode(entry).write(to: folder.appendingPathComponent("capture.json"))
        let before = try entries(root)
        precondition(before.isEmpty)
        let media = folder.appendingPathComponent(entry.kind.file)
        try Data("placeholder".utf8).write(to: media)
        let note = folder.appendingPathComponent("Text.md")
        try "example".write(to: note, atomically: true, encoding: .utf8)
        let server = CaptureServer(workspace: root.path, root: root)
        let info = try server.call("capture_read", ["id":entry.id.uuidString]) as? [String:String]
        precondition(info?["content"] == "example")
        let invalid = try? server.call("capture_read", ["id":"../private"])
        precondition(invalid == nil)
        try files.removeItem(at: note)
        try files.createSymbolicLink(at: note, withDestinationURL: media)
        let safe = try readCapture(root, entry.id)
        precondition(safe["content"] == nil)
        try files.removeItem(at: media)
        let after = try entries(root)
        precondition(after.isEmpty && files.fileExists(atPath: note.path) == false)
        print("PASS list, read, missing media, invalid ID and symlink filtering")
        if #available(macOS 15.0, *) {
            let tracks = ["mic", "system"].map { AudioTrack(root.appendingPathComponent($0 + ".caf")) }
            guard let format = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 1),
                  let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: 48000),
                  let samples = buffer.floatChannelData?[0] else { throw CaptureError.badAudio }
            buffer.frameLength = buffer.frameCapacity
            for (index, track) in tracks.enumerated() {
                for frame in 0..<48000 {
                    samples[frame] = 0.15 * sin(Float(frame) * (index == 0 ? 0.05 : 0.1))
                }
                track.writer = try AVAudioFile(forWriting: track.url, settings: format.settings)
                try track.writer?.write(from: buffer)
                track.start = Double(index) * 0.5
                track.close()
            }
            let output = root.appendingPathComponent("mixed.m4a")
            try await mix(tracks, into: output)
            let mixed = try AVAudioFile(forReading: output)
            let duration = Double(mixed.length) / mixed.processingFormat.sampleRate
            precondition((1.45...1.55).contains(duration))
            precondition(tracks.allSatisfy { !files.fileExists(atPath: $0.url.path) })
            print("PASS offset microphone and system audio mixed to M4A")
        }
    }
}
