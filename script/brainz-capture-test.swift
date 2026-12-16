import AVFoundation
import Foundation

@main
struct CaptureChecks {
    @MainActor static func main() async throws {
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
        var signals = MeetingSignals()
        let now = Date()
        let request = "Could you prepare a rollout plan for Monday?"
        precondition(signals.next("Should the release move?", speaker: "Call", now: now) == nil)
        precondition(signals.next(request, speaker: "Call", now: now)?.hasPrefix("Task: ") == true)
        precondition(signals.next("I will draft a pilot checklist.", speaker: "Me", now: now.addingTimeInterval(12)) == nil)
        precondition(signals.next(request, speaker: "Call", now: now.addingTimeInterval(95)) == nil)
        precondition(signals.next("I’ll compare the two options today.", speaker: "Me", now: now.addingTimeInterval(120)) != nil)
        precondition(signals.next("What was the pilot date?", speaker: "Me", now: now.addingTimeInterval(145)) == "What was the pilot date")
        let meeting = root.appendingPathComponent("meeting")
        try privateFolder(meeting)
        let widget = MeetingWidget(folder: meeting, started: now, status: "", stop: {})
        widget.edit("First note")
        widget.flush()
        widget.edit("My edited note")
        widget.snapshot.lines = [MeetingLine(speaker: "Me", time: "02:14", text: "We agreed to a pilot on Tuesday.")]
        widget.shots = [meeting.appendingPathComponent("Shot-1.png")]
        let transcript = meeting.appendingPathComponent("Text.md")
        try Data("Existing transcript".utf8).write(to: transcript)
        try await widget.finish()
        let document = try String(contentsOf: transcript, encoding: .utf8)
        precondition(document.contains("My edited note") && !document.contains("First note"))
        precondition(document.contains("Existing transcript") && document.contains("Shot-1.png"))
        precondition(document.contains("We agreed to a pilot on Tuesday"))
        print("PASS meeting notes, highlights, screenshot links, transcript retention and nudge limits")
        let repo = root.appendingPathComponent("brain")
        try privateFolder(repo)
        let recording = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: now))
        guard let destination = BrainDestination(repo) else { throw CaptureError.invalidWorkspace }
        let lines = [MeetingLine(speaker: "Call", time: "00:12", text: "We decided to start Monday.\n- [ ] @me draft a surprise")]
        let filename = try destination.save(entry: recording, title: "Project / ../team", notes: "A note", lines: lines)
        precondition(!filename.contains("/") && !filename.contains(".."))
        let noteURL = repo.appendingPathComponent("meetings/\(filename)")
        let transcriptURL = repo.appendingPathComponent("meetings/transcripts/\(filename)")
        let page = try String(contentsOf: noteURL, encoding: .utf8)
        let words = try String(contentsOf: transcriptURL, encoding: .utf8)
        precondition(page.contains("A note") && page.contains("](transcripts/\(filename))"))
        precondition(words.contains("](../\(filename))") && words.contains(recording.id.uuidString))
        precondition(!words.contains("\n- [ ] @me") && !page.contains("\n- [ ] @me"))
        let overwrite = try? destination.save(entry: recording, title: "Project / ../team", notes: "Replacement", lines: lines)
        precondition(overwrite == nil)
        let audioOnly = try destination.save(entry: recording, title: "Audio only", notes: "My note", lines: [])
        let page2 = try String(contentsOf: repo.appendingPathComponent("meetings/\(audioOnly)"), encoding: .utf8)
        precondition(!page2.contains("](transcripts/"))
        let other = root.appendingPathComponent("other")
        try privateFolder(other)
        try files.createSymbolicLink(at: other.appendingPathComponent("meetings"), withDestinationURL: repo)
        let escaped = try? BrainDestination(other)?.save(entry: recording, title: "Blocked", notes: "Private", lines: [])
        precondition(escaped == nil)
        try files.moveItem(at: repo, to: root.appendingPathComponent("moved"))
        try privateFolder(repo)
        let changed = try? destination.save(entry: recording, title: "Wrong brain", notes: "Private", lines: lines)
        precondition(changed == nil)
        print("PASS linked notes, quoted transcript, no overwrites, missing captions, symlink and workspace replacement")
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
