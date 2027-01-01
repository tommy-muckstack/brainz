import AppKit
import SwiftUI
import AVFoundation
import Foundation

@main
struct CaptureChecks {
    // A stacked 1x/2x desktop with negative coordinates. Changing the source
    // surface after acquisition must not affect the preview or the saved crop.
    @MainActor static func frozenChecks() throws {
        let top = CGRect(x: -20, y: 0, width: 160, height: 120)
        let bottom = top.offsetBy(dx: 0, dy: -120)
        let source = try Evidence.bitmap(320, 240)
        let area = CGRect(x: 0, y: 0, width: 320, height: 240)
        source.setFillColor(NSColor.red.cgColor)
        source.fill(area)
        let second = try Evidence.bitmap(160, 120)
        second.setFillColor(NSColor.blue.cgColor)
        second.fill(area)
        guard let red = source.makeImage(), let blue = second.makeImage(),
              let capture = CompositeCapture.compose([
                  .init(image: red, frame: top, scaleFactor: 2),
                  .init(image: blue, frame: bottom, scaleFactor: 1)
              ], combinedFrame: top.union(bottom), scaleFactor: 2)
        else { throw CaptureError.noDisplay }
        guard let single = CompositeCapture.compose([
            .init(image: red, frame: top, scaleFactor: 2)
        ], combinedFrame: top, scaleFactor: 2),
              let detail = single.crop(to: CGRect(x: -10, y: 20, width: 25, height: 30))?
                .cgImage(forProposedRect: nil, context: nil, hints: nil) else { throw CaptureError.interrupted }
        precondition(detail.width == 50 && detail.height == 60)
        source.setFillColor(NSColor.green.cgColor)
        source.fill(area)
        let across = CGRect(x: -10, y: -20, width: 40, height: 40)
        guard let crop = capture.crop(to: across)?.cgImage(forProposedRect: nil, context: nil, hints: nil)
        else { throw CaptureError.interrupted }
        precondition(crop.width == 80 && crop.height == 80)
        let pixels = NSBitmapImageRep(cgImage: crop)
        precondition((pixels.colorAt(x: 20, y: 10)?.redComponent ?? 0) > 0.95)
        precondition((pixels.colorAt(x: 20, y: 70)?.blueComponent ?? 0) > 0.95)
        precondition(capture.crop(to: across.offsetBy(dx: 300, dy: 0)) == nil)
        precondition(SelectionOverlayCoordinator.region(from: .zero, to: .zero) == nil)
        precondition(SelectionOverlayCoordinator.region(
            from: CGPoint(x: 30, y: 20), to: CGPoint(x: -10, y: -20)
        ) == across)
        let bounds = CGRect(x: 0, y: 0, width: 900, height: 600)
        for point in [CGPoint.zero, CGPoint(x: 899, y: 598), CGPoint(x: 12, y: 591), CGPoint(x: 450, y: 300)] {
            let lens = SelectionOverlayView.lensRect(at: point, in: bounds)
            precondition(bounds.contains(lens) && !lens.contains(point))
        }
        let picker = SelectionOverlayCoordinator(frozenCapture: capture)
        let view = SelectionOverlayView(screenFrame: top, coordinator: picker, frozenCapture: capture)
        precondition(view.acceptsFirstMouse(for: nil))
        view.updateSelection(start: CGPoint(x: 0, y: 20), current: CGPoint(x: 110, y: 100))
        guard let preview = view.bitmapImageRepForCachingDisplay(in: view.bounds)
        else { throw CaptureError.noDisplay }
        view.cacheDisplay(in: view.bounds, to: preview)
        let y = preview.pixelsHigh / 2
        guard let inside = preview.colorAt(x: preview.pixelsWide / 2, y: y)?.usingColorSpace(.deviceRGB),
              let outside = preview.colorAt(x: 4, y: y)?.usingColorSpace(.deviceRGB)
        else { throw CaptureError.interrupted }
        // Device RGB primaries vary with the display profile.
        precondition(inside.alphaComponent > 0.99 && inside.redComponent > 0.9 && inside.greenComponent < 0.25)
        precondition(outside.alphaComponent > 0.99 && outside.redComponent < 0.75)
    }

    @MainActor static func evidenceChecks(_ root: URL) async throws {
        _ = NSApplication.shared
        try frozenChecks()
        // Scrolling capture: frames of a tall page, scrolled by known amounts, stitch back into the page.
        let pageWidth = 120, pageHeight = 900, view = 300
        guard let page = CGContext(data: nil, width: pageWidth, height: pageHeight, bitsPerComponent: 8, bytesPerRow: 0,
                                   space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { throw CaptureError.interrupted }
        var seed: UInt64 = 7
        for row in 0..<pageHeight {
            for block in 0..<12 {
                seed = seed &* 6364136223846793005 &+ 1442695040888963407
                let shade = CGFloat(seed >> 56) / 255
                page.setFillColor(CGColor(red: shade, green: CGFloat(row % 7) / 7, blue: CGFloat(block) / 12, alpha: 1))
                page.fill(CGRect(x: block * 10, y: row, width: 10, height: 1))
            }
        }
        guard let tall = page.makeImage() else { throw CaptureError.interrupted }
        // CGImage rows run top-down; scrolling by `top` shows rows top..<top+view.
        func frameAt(_ top: Int) -> CGImage { tall.cropping(to: CGRect(x: 0, y: top, width: pageWidth, height: view))! }
        var stitcher = Stitcher()
        for top in [0, 0, 90, 260, 260, 500, 600] { stitcher.add(frameAt(top)) }
        precondition(stitcher.height == 900, "stitched height \(stitcher.height)")
        guard let joined = stitcher.image() else { throw CaptureError.interrupted }
        precondition(Stitcher.rows(joined) == Stitcher.rows(tall), "stitched page matches")
        precondition(Stitcher.offset(from: Stitcher.rows(frameAt(0)), to: Stitcher.rows(frameAt(120))) == 120)
        precondition(Stitcher.offset(from: Stitcher.rows(frameAt(0)), to: Stitcher.rows(frameAt(0))) == 0)
        print("PASS frozen selection, opaque preview, cross-display crop, reverse drag and cancellation, scrolling stitch")
        try BrainzDemo.checkDemo()
        try DemoGitHub.checkDemoGitHub()
        DemoDelivery.checkSettings()
        precondition(DemoDelivery.validRepo("example/checkout") && !DemoDelivery.validRepo("example/.."))
        precondition(DemoDelivery.validDM("https://demo.slack.com/archives/D12345678"))
        precondition(!DemoDelivery.validDM("https://demo.slack.com/archives/C12345678"))
        precondition(!DemoDelivery.validDM("https://demo.slack.com.attacker.example/archives/D12345678"))
        let testFolder = root.appendingPathComponent("Images")
        try privateFolder(testFolder)
        let canvas = try Evidence.bitmap(200,120)
        guard let plain = canvas.makeImage() else { throw CaptureError.invalidCommand }
        canvas.setFillColor(CGColor(gray:0.6,alpha:1))
        canvas.fill(CGRect(x:20,y:94,width:12,height:10))
        guard let changed = canvas.makeImage() else { throw CaptureError.invalidCommand }
        let difference = try Evidence.difference(plain,changed)
        precondition(difference == CGRect(x:14,y:10,width:24,height:22))
        let values = try [plain,changed].map { try Evidence.save(testFolder,Evidence.png($0),phase:"after") }
        guard let first = values[0]["id"] as? String, let last = values[1]["id"] as? String,
              let original = UUID(uuidString:last) else { throw CaptureError.missingCapture }
        let marks: [JSONObject] = [
            ["side":"after","kind":"redact","x":16,"y":10,"width":20,"height":20],
            ["side":"before","kind":"arrow","x":60,"y":40,"width":90,"height":18,"label":"Here"]
        ]
        let args: JSONObject = ["before":first,"after":last,"marks":marks]
        let output = try await Evidence.perform(testFolder,"evidence_markup",args)
        guard let raw = output["id"] as? String, let result = UUID(uuidString:raw) else { throw CaptureError.missingCapture }
        let rendered = try Evidence.source(testFolder,result,rendered:true)
        let mark = NSBitmapImageRep(data:rendered)
        precondition(mark?.pixelsWide == 416 && mark?.pixelsHigh == 172)
        precondition(mark?.colorAt(x:240,y:72)?.redComponent == 0)
        let unchanged = try Evidence.source(testFolder,original)
        precondition(Evidence.digest(unchanged) == values[1]["sha256"] as? String)
        let unapproved = try? Evidence.source(testFolder,original,rendered:true)
        let foreign = try? Evidence.source(root,result)
        precondition(unapproved == nil && foreign == nil)
        var invalid = args
        invalid["marks"] = [["side":"after","kind":"redact","x":198,"y":3,"width":40,"height":4]]
        let over = try? await Evidence.perform(testFolder,"evidence_markup",invalid)
        precondition(over == nil)
        let path = testFolder.appendingPathComponent(raw).appendingPathComponent("Screenshot.png")
        try unchanged.write(to:path,options:.atomic)
        let altered = try? Evidence.source(testFolder,result,rendered:true)
        precondition(altered == nil)
        try await jiraChecks(rendered)
        let jira = try EvidenceUpload.jira(host:"test.atlassian.net",issue:"QA-12",email:"test",token:"sample",image:rendered)
        precondition(jira.url?.path == "/rest/api/3/issue/QA-12/attachments" && jira.httpMethod == "POST")
        precondition(jira.httpBody?.range(of:rendered) != nil && jira.value(forHTTPHeaderField:"X-Atlassian-Token") == "no-check")
        let fakeHost = try? EvidenceUpload.jira(host:"test.atlassian.net.example.com",issue:"QA-12",email:"test",token:"sample",image:rendered)
        precondition(fakeHost == nil)
        print("PASS demo timing, task signals, isolated GitHub draft, DM constraints, diff, redaction, bounds, original preservation, workspace isolation, review digest, Jira multipart")
    }

    @MainActor static func jiraChecks(_ rendered: Data) async throws {
        precondition(JiraAccount.site(" https://TEST.atlassian.net/ ") == "test.atlassian.net")
        for value in ["test.atlassian.net.other.com", "user@test.atlassian.net", "team.atlassian.net/path",
                      "team.atlassian.net:9000", "http://team.atlassian.net", "team.atlassian.net?redirect=1"] {
            precondition(JiraAccount.site(value) == nil)
        }
        let account = JiraAccount(host: "test.atlassian.net", email: "me@example.com", token: "fake")
        let cloud = UUID().uuidString.lowercased()
        var approved = false
        var requests: [URLRequest] = []
        func review(_ title: String, _ message: String, _ image: NSImage) -> Bool {
            precondition(title.contains("QA-12") && message.contains(account.host) && message.contains(account.email))
            precondition(!message.contains(account.token) && image.size.width == 416)
            return approved
        }
        func send(_ request: URLRequest) async throws -> Data {
            precondition(approved)
            requests.append(request)
            if request.httpMethod == "GET" {
                precondition(request.url?.absoluteString == "https://test.atlassian.net/_edge/tenant_info")
                precondition(request.value(forHTTPHeaderField: "Authorization") == nil && request.httpBody == nil)
                return try JSONSerialization.data(withJSONObject: ["cloudId": cloud])
            }
            precondition(request.url?.absoluteString == "https://api.atlassian.com/ex/jira/\(cloud)/rest/api/3/issue/QA-12/attachments")
            precondition(request.httpBody?.range(of: rendered) != nil)
            return Data(#"[{"id":12345}]"#.utf8)
        }
        let cancelled = await EvidenceUpload.submitJira(data: rendered, issue: "QA-12", account: account,
                                                        scoped: true, approve: review, send: send)
        precondition(cancelled["status"] as? String == "cancelled" && requests.isEmpty)
        approved = true
        let invalid = await EvidenceUpload.submitJira(data: rendered, issue: "QA-12/other", account: account,
                                                      scoped: true, approve: review, send: send)
        precondition(invalid["status"] as? String == "configure_jira" && requests.isEmpty)
        let result = await EvidenceUpload.submitJira(data: rendered, issue: "QA-12", account: account,
                                                     scoped: true, approve: review, send: send)
        precondition(result["status"] as? String == "attached" && requests.count == 2)
        precondition(result["sha256"] as? String == Evidence.digest(rendered))
        precondition(result["attachmentId"] as? String == "12345")
        let denied = await EvidenceUpload.submitJira(data: rendered, issue: "QA-12", account: account,
                                                     scoped: false, approve: review, send: { _ in throw CaptureError.permissionDenied })
        precondition(denied["status"] as? String == "jira_access_denied")
        let unknown = await EvidenceUpload.submitJira(data: rendered, issue: "QA-12", account: account,
                                                      scoped: false, approve: review, send: { request in
            requests.append(request)
            throw CaptureError.interrupted
        })
        precondition(unknown["status"] as? String == "unconfirmed_check_issue_before_retry" && requests.count == 3)
        print("PASS Jira consent, site isolation, scoped upload, exact PNG and no retry after uncertain transfer")
    }

    static func clipNamingChecks(_ root: URL) throws {
        let folder = root.appendingPathComponent(UUID().uuidString)
        let repo = folder.appendingPathComponent("brain")
        try privateFolder(folder)
        try privateFolder(repo)
        guard let destination = BrainDestination(repo) else { throw CaptureError.invalidWorkspace }
        let label = "Speaker 2"
        let lines = [
            MeetingLine(speaker: label, time: "00:04", text: "First person", voiceClip: 1),
            MeetingLine(speaker: label, time: "00:09", text: "Second person", voiceClip: 0),
            MeetingLine(speaker: label, time: "00:14", text: "Unreviewed"),
            MeetingLine(speaker: "Speaker 20", time: "00:20", text: "Another person")
        ]
        let turns = TranscriptText.paragraphs(lines, oneGuest: false)
        precondition(turns == lines)
        let entry = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: Date()))
        guard let note = try destination.save(entry: entry, title: "Review", notes: "", lines: lines) else {
            throw CaptureError.invalidWorkspace
        }
        try Data(note.utf8).write(to: folder.appendingPathComponent("BrainNote.txt"))
        let local = folder.appendingPathComponent("Text.md")
        let library = folder.appendingPathComponent("Test-library.json")
        let clips = [Speakers.Clip(start: 7.5, duration: 3, turns: ["00:09"]),
                     Speakers.Clip(start: 2, duration: 2, turns: ["00:04"])]
        func prepare(_ clips: [Speakers.Clip]?) throws {
            try CallTranscript.write(turns, to: local)
            try VoiceQuestions(title: "Review", questions: [
                .init(label: label, embedding: Array(repeating: 0.1, count: 64), quote: "", candidates: [], clips: clips),
                .init(label: "Speaker 3", embedding: [0, 1], quote: "", candidates: ["Invitee"])
            ]).store(in: folder)
        }
        try prepare(clips)
        let json = #"{"clips":[{"start":7.5,"duration":3},{"start":2,"duration":2}],"names":[" Morgan ","José"]}"#
        let answer = try JSONDecoder().decode(VoiceNaming.Answer.self, from: Data(json.utf8))
        try VoiceNaming.answer(folder, label: label, answer: answer, workspace: repo, library: library)
        let text = try String(contentsOf: local, encoding: .utf8)
        let shared = try String(contentsOf: repo.appendingPathComponent("meetings/transcripts/\(note)"), encoding: .utf8)
        precondition(text.contains("**José · 00:04**") && text.contains("**Morgan · 00:09**"))
        precondition(shared.contains("**00:04 · José**") && shared.contains("**00:09 · Morgan**"))
        precondition(text.contains("**Speaker 2 · 00:14**") && shared.contains("**00:20 · Speaker 20**"))
        precondition(!regular(library) && VoiceQuestions.load(folder)?.questions.map(\.label) == ["Speaker 3"])

        try prepare(nil)
        let legacy = [Speakers.Clip(start: 4, duration: 3), Speakers.Clip(start: 9.1, duration: 2)]
        try VoiceNaming.answer(folder, label: label, answer: .init(clips: legacy, names: ["", "Lin"]),
                               workspace: nil, library: library)
        let partial = try String(contentsOf: local, encoding: .utf8)
        precondition(partial.contains("**Speaker 2 · 00:04**") && partial.contains("**Lin · 00:09**") && !regular(library))
        try prepare(nil)
        let merged = [Speakers.Clip(start: 4, duration: 2), Speakers.Clip(start: 6, duration: 2)]
        try VoiceNaming.answer(folder, label: label, answer: .init(clips: merged, names: ["Lin", "Mo"]),
                               workspace: nil, library: library)
        let ambiguous = try String(contentsOf: local, encoding: .utf8)
        precondition(ambiguous.contains("**Speaker 2 · 00:04**") && ambiguous.contains("Clip 1 · 00:04 · Lin")
                     && ambiguous.contains("Clip 2 · 00:06 · Mo") && !regular(library))
        try prepare(clips)
        let same = VoiceNaming.Answer(clips: clips, names: ["Lin", "Lin"])
        try VoiceNaming.answer(folder, label: label, answer: same, workspace: nil, library: library)
        let confirmed = try String(contentsOf: local, encoding: .utf8)
        precondition(confirmed.contains("**Lin · 00:14**") && VoiceLibrary.load(library).profiles.map(\.name) == ["Lin"])
        precondition(VoiceQuestions.load(folder)?.questions.map(\.label) == ["Speaker 3"])
        print("PASS per-clip speaker names, split transcript turns, partial answers and voice learning")
    }

    /// Spoken audio in the format screen capture saves comes back as
    /// timed lines with the right speaker.
    static func transcriptChecks(_ root: URL) async throws {
        guard CallTranscript.available else { return }
        let spoken = root.appendingPathComponent("Spoken.aiff")
        let saved = root.appendingPathComponent("System.caf")
        for (tool, arguments) in [("/usr/bin/say", ["-o", spoken.path, "How many checkouts did we lose last week?"]),
                                  ("/usr/bin/afconvert", ["-f", "caff", "-d", "LEF32@48000", "-c", "2", spoken.path, saved.path])] {
            let process = try Process.run(URL(fileURLWithPath: tool), arguments: arguments)
            process.waitUntilExit()
            guard process.terminationStatus == 0 else { return }
        }
        if #available(macOS 26.0, *) {
            let live = MeetingLog(), queue = DispatchQueue(label: "test.captions")
            let captions = queue.sync { StreamingCaptions("Call", folder: root, queue: queue, log: live) }
            let file = try AVAudioFile(forReading: saved, commonFormat: .pcmFormatFloat32, interleaved: false)
            for _ in 0..<50 where queue.sync(execute: { captions.partial == nil }) {
                try await Task.sleep(for: .milliseconds(100))
                if queue.sync(execute: { live.warning != nil }) { break }
            }
            let silence = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 4800)!
            silence.frameLength = 4800
            var feeding = true
            while feeding {
                guard let chunk = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 4800) else { break }
                feeding = file.framePosition < file.length
                if feeding { try file.read(into: chunk, frameCount: 4800) }
                queue.sync { captions.append(feeding ? chunk : silence) }
                try await Task.sleep(for: .milliseconds(20))
            }
            // Two seconds of quiet lets the last sentence settle.
            for _ in 0..<20 { queue.sync { captions.append(silence) }; try await Task.sleep(for: .milliseconds(100)) }
            for _ in 0..<40 where queue.sync(execute: { live.lines.isEmpty }) { try await Task.sleep(for: .milliseconds(100)) }
            queue.sync { captions.finish() }
            let heard = queue.sync { live.lines.map(\.text).joined(separator: " ").lowercased() }
            precondition(heard.contains("checkouts"), "live captions heard: \(heard) warning: \(String(describing: live.warning))")
            precondition(regular(root.appendingPathComponent("Question.txt")), "a spoken question becomes a live hint")
        }
        let lines = try await CallTranscript.lines([CallTranscript.Source(speaker: "Call", file: saved.lastPathComponent, offset: 0)], in: root)
        precondition(lines.contains { $0.speaker == "Call" && $0.text.lowercased().contains("checkouts") }, "\(lines)")
        let text = root.appendingPathComponent("Text.md")
        try CallTranscript.write(lines, to: text)
        let written = try String(contentsOf: text, encoding: .utf8)
        precondition(written.contains("**Call · 00:00**"))
    }

    /// A red test movie plus separate narration ends as one H.264 and one
    /// AAC track; with a background it keeps every source pixel inside the frame.
    @available(macOS 15.0, *)
    static func videoChecks(_ root: URL) async throws {
        let size = CGSize(width: 640, height: 360)
        precondition(Recorder.pixelSize(points: CGSize(width: 1512, height: 982), scale: 2) == CGSize(width: 3024, height: 1964))
        precondition(Recorder.pixelSize(points: CGSize(width: 2560, height: 1440), scale: 2) == CGSize(width: 3840, height: 2160))
        precondition(Recorder.pixelSize(points: CGSize(width: 801, height: 451), scale: 2) == CGSize(width: 1602, height: 902))
        let windows = VideoZoom.windows([VideoClick(time: 1, x: 0.2, y: 0.2), VideoClick(time: 1.5, x: 0.4, y: 0.2),
                                         VideoClick(time: 6, x: 0.9, y: 0.9)])
        precondition(windows.count == 2 && abs(windows[0].x - 0.3) < 0.001)
        precondition(VideoZoom.zoom(at: 0, windows).0 == 1 && VideoZoom.zoom(at: 2, windows).0 > 1.6)
        precondition(VideoZoom.zoom(at: 4.5, windows).0 == 1, "far-apart clicks zoom out between")
        // Close windows stay zoomed and pan across instead of popping out.
        let near = [VideoZoom.Window(start: 1, end: 3, x: 0.2, y: 0.2), VideoZoom.Window(start: 4, end: 6, x: 0.8, y: 0.2)]
        let middle = VideoZoom.zoom(at: 3.5, near)
        precondition(abs(middle.0 - 1.7) < 0.001 && abs(middle.1 - 0.5) < 0.001)
        precondition(VideoZoom.zoom(at: 2.99, near).0 > 1.69 && VideoZoom.zoom(at: 4.01, near).1 == 0.8)
        // The drawn pointer glides to where it went, without overshooting, and hides outside the area.
        let path = VideoPointer(moves: [VideoClick(time: 0, x: 0.1, y: 0.1), VideoClick(time: 1, x: 0.9, y: 0.5),
                                        VideoClick(time: 2, x: 1.5, y: 0.5)], height: 0.04).smoothed()
        precondition(abs(path[30].0 - 0.1) < 0.001 && path[66].0 > 0.4 && path[66].0 < 0.9)
        precondition(path[59...119].allSatisfy { $0.0 <= 0.9 + 1e-9 } && abs(path[119].0 - 0.9) < 0.01 && path[119].2)
        precondition(!path[150].2, "hidden once the pointer leaves the area")

        let movie = root.appendingPathComponent("Capture.mov")
        let writer = try AVAssetWriter(url: movie, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: size.width, AVVideoHeightKey: size.height])
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey as String: size.width, kCVPixelBufferHeightKey as String: size.height])
        writer.add(input)
        precondition(writer.startWriting())
        writer.startSession(atSourceTime: .zero)
        for frame in 0..<60 {
            while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(5)) }
            guard let pool = adaptor.pixelBufferPool else { throw CaptureError.recordingFailed }
            var buffer: CVPixelBuffer?
            CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer)
            guard let buffer else { throw CaptureError.recordingFailed }
            CVPixelBufferLockBaseAddress(buffer, [])
            if let base = CVPixelBufferGetBaseAddress(buffer) {
                let bytes = base.assumingMemoryBound(to: UInt8.self)
                for index in stride(from: 0, to: CVPixelBufferGetBytesPerRow(buffer) * Int(size.height), by: 4) {
                    bytes[index] = 0; bytes[index + 1] = 0; bytes[index + 2] = 230; bytes[index + 3] = 255
                }
            }
            CVPixelBufferUnlockBaseAddress(buffer, [])
            adaptor.append(buffer, withPresentationTime: CMTime(value: CMTimeValue(frame), timescale: 30))
        }
        input.markAsFinished()
        await writer.finishWriting()
        let silent = root.appendingPathComponent("Silent.mp4")
        try await VideoFinish.shareReady(movie, narration: nil, to: silent)
        let silentTracks = try await AVURLAsset(url: silent).loadTracks(withMediaType: .audio)
        precondition(silentTracks.isEmpty)
        if #available(macOS 26.0, *) {
            let transcript = try await VideoTranscript.cues(for: silent)
            precondition(transcript == nil)
            let missing = root.appendingPathComponent("Missing.mp4")
            do {
                _ = try await VideoTranscript.cues(for: missing)
                throw CaptureError.recordingFailed
            } catch CaptureError.missingCapture {}
        }
        let noEvents = VideoStyle(backdrop: .none, custom: .white, zoom: true, pointer: VideoPointer(moves: [], height: 0.04))
        let unchanged = root.appendingPathComponent("Unchanged.mp4")
        try await VideoFinish.render(silent, style: noEvents, clicks: [], trim: nil, to: unchanged)
        precondition(files.contentsEqual(atPath: silent.path, andPath: unchanged.path), "No events should preserve the original bitstream")
        let click = VideoClick(time: 0.5, x: 0.5, y: 0.5)
        precondition(noEvents.needsRendering(clicks: [click]))
        let pointer = VideoPointer(moves: [click], height: 0.04)
        precondition(VideoStyle(backdrop: .none, custom: .white, zoom: false, pointer: pointer).needsRendering(clicks: []))
        let spoken = root.appendingPathComponent("Narration.aiff"), narration = root.appendingPathComponent("Microphone.caf")
        for (tool, arguments) in [("/usr/bin/say", ["-o", spoken.path, "Checkout"]),
                                  ("/usr/bin/afconvert", ["-f", "caff", "-d", "LEF32@48000", "-c", "1", spoken.path, narration.path])] {
            let process = try Process.run(URL(fileURLWithPath: tool), arguments: arguments)
            process.waitUntilExit()
        }
        for style in [VideoStyle(backdrop: .none, custom: .white, zoom: false),
                      VideoStyle(backdrop: .honey, custom: .white, zoom: false, pointer: pointer),
                      VideoStyle(backdrop: .ocean, custom: .white, zoom: true),
                      VideoStyle(backdrop: .custom, custom: .green, zoom: false)] {
            let output = root.appendingPathComponent("Screen-\(style.backdrop.rawValue).mp4")
            try await VideoFinish.finish(capture: movie, narration: VideoNarration(url: narration, offset: 0.2, gain: 2,
                                                                                    mutes: [VideoSpan(start: 1, end: 1.4)]),
                                         style: style, clicks: [click], to: output)
            // A styled video keeps its clean master beside it for the editor.
            precondition(regular(root.appendingPathComponent(VideoEdit.master)) == (style.backdrop != .none), "\(style.backdrop): master")
            let asset = AVURLAsset(url: output)
            let videoTracks = try await asset.loadTracks(withMediaType: .video)
            let audioTracks = try await asset.loadTracks(withMediaType: .audio)
            precondition(videoTracks.count == 1 && audioTracks.count == 1, "\(style.backdrop): tracks")
            let natural = try await videoTracks[0].load(.naturalSize)
            precondition(natural == (style.backdrop == .none ? size : CGSize(width: 690, height: 410)), "Canvas size \(natural)")
            let frame = try await LibraryCapture.frame(asset, at: CMTime(seconds: 0.533, preferredTimescale: 600))
            let bitmap = NSBitmapImageRep(data: frame)
            precondition(bitmap?.pixelsWide == Int(natural.width) && bitmap?.pixelsHigh == Int(natural.height))
            let generator = AVAssetImageGenerator(asset: asset)
            let (image, _) = try await generator.image(at: CMTime(seconds: 0.1, preferredTimescale: 600))
            guard let pixels = NSBitmapImageRep(cgImage: image).colorAt(x: 2, y: 2) else { throw CaptureError.recordingFailed }
            let red = pixels.redComponent > 0.6 && pixels.blueComponent < 0.3
            precondition(style.backdrop == .none ? red : !red, "\(style.backdrop): corner \(pixels)")
            if style.backdrop == .custom {
                precondition(pixels.greenComponent > 0.7 && pixels.blueComponent < 0.3)
                // A display-scaled mask used to clip the left and bottom of the card.
                let bitmap = NSBitmapImageRep(cgImage: image)
                for (x, y) in [(30, 205), (659, 205), (345, 30), (345, 379)] {
                    guard let edge = bitmap.colorAt(x: x, y: y) else { throw CaptureError.recordingFailed }
                    precondition(edge.redComponent > 0.6 && edge.greenComponent < 0.3, "Missing card edge at \(x), \(y)")
                }
            }
            if style.backdrop == .ocean { precondition(pixels.blueComponent > 0.6) }
            if style.backdrop == .honey {
                let bitmap = NSBitmapImageRep(cgImage: image)
                guard let opposite = bitmap.colorAt(x: bitmap.pixelsWide - 3, y: bitmap.pixelsHigh - 3),
                      let shadow = bitmap.colorAt(x: bitmap.pixelsWide / 2, y: bitmap.pixelsHigh - 21),
                      let margin = bitmap.colorAt(x: bitmap.pixelsWide / 2, y: bitmap.pixelsHigh - 3) else {
                    throw CaptureError.recordingFailed
                }
                precondition(pixels.greenComponent > opposite.greenComponent + 0.12, "Honey gradient orientation")
                precondition(shadow.redComponent < margin.redComponent - 0.03, "Shadow under the card")
            }
            VideoFinish.poster(for: output, to: root.appendingPathComponent("Poster.png"))
            precondition(regular(root.appendingPathComponent("Poster.png")))
        }

        // Paused stretches are cut out of the picture and the sound, frame-exact.
        precondition(VideoSpan.shifted(0.4, removing: [VideoSpan(start: 0.5, end: 1)]) == 0.4)
        precondition(VideoSpan.shifted(0.7, removing: [VideoSpan(start: 0.5, end: 1)]) == nil)
        precondition(VideoSpan.shifted(1.5, removing: [VideoSpan(start: 0.5, end: 1)]) == 1)
        let paused = root.appendingPathComponent("Paused.mp4")
        try await VideoFinish.finish(capture: movie, narration: VideoNarration(url: narration, offset: 0), pauses: [VideoSpan(start: 0.5, end: 1)],
                                     style: VideoStyle(backdrop: .none, custom: .white, zoom: false), clicks: [], to: paused)
        let pausedLength = try await AVURLAsset(url: paused).load(.duration).seconds
        precondition(abs(pausedLength - 1.5) < 0.1, "paused length \(pausedLength)")

        // The editor renders a trim from the master without touching it.
        let master = root.appendingPathComponent(VideoEdit.master)
        let trimmed = root.appendingPathComponent("Trimmed.mp4")
        try files.copyItem(at: paused, to: trimmed)
        try await VideoFinish.render(master, style: VideoStyle(backdrop: .mint, custom: .white, zoom: false, pointer: VideoPointer(moves: [VideoClick(time: 0, x: 0.5, y: 0.5)], height: 0.05)), clicks: [],
                                     trim: VideoSpan(start: 0.25, end: 1.25), to: trimmed)
        let trimmedLength = try await AVURLAsset(url: trimmed).load(.duration).seconds
        precondition(abs(trimmedLength - 1) < 0.1 && regular(master), "trimmed length \(trimmedLength)")
        let edit = VideoEdit(backdrop: "mint", zoom: true, trim: VideoSpan(start: 0.25, end: 1.25), clicks: [VideoClick(time: 0.5, x: 0.1, y: 0.9)])
        try edit.save(beside: trimmed)
        precondition(VideoEdit.load(beside: trimmed) == edit)

        // Editing by text: filler words cut cleanly, and the cut renders shorter.
        let said = [VideoWord(start: 0.1, end: 0.4, text: "So"), VideoWord(start: 0.45, end: 0.7, text: "um,"),
                    VideoWord(start: 0.72, end: 1.1, text: "checkout"), VideoWord(start: 1.2, end: 1.3, text: "uh")]
        precondition(said.indices.filter { said[$0].isFiller } == [1, 3])
        let fillerCuts = VideoWord.cuts(said, removing: [1, 3])
        precondition(fillerCuts == [VideoSpan(start: 0.4, end: 0.72), VideoSpan(start: 1.14, end: 1.36)], "\(fillerCuts)")
        precondition(VideoWord.cuts(said, removing: [1, 2]).count == 1, "neighbours join into one cut")
        precondition(VideoWord.chosen(said, by: fillerCuts) == [1, 3])
        precondition(VideoSpan.merged([VideoSpan(start: 2, end: 3), VideoSpan(start: 0, end: 1), VideoSpan(start: 0.5, end: 2)])
                     == [VideoSpan(start: 0, end: 3)])
        let shortened = root.appendingPathComponent("Shortened.mp4")
        try files.copyItem(at: paused, to: shortened)
        try await VideoFinish.render(master, style: VideoStyle(backdrop: .none, custom: .white, zoom: false), clicks: [],
                                     trim: nil, cuts: [VideoSpan(start: 0.2, end: 0.7)], to: shortened)
        let shortenedLength = try await AVURLAsset(url: shortened).load(.duration).seconds
        let masterLength = try await AVURLAsset(url: master).load(.duration).seconds
        precondition(abs(shortenedLength - (masterLength - 0.5)) < 0.1, "cut length \(shortenedLength) of \(masterLength)")
        let (_, movedStyle, movedClicks) = try await VideoFinish.cut(AVURLAsset(url: master),
            style: VideoStyle(backdrop: .none, custom: .white, zoom: true, pointer: VideoPointer(moves: [VideoClick(time: 1, x: 0, y: 0)], height: 0.05)),
            clicks: [VideoClick(time: 1, x: 0, y: 0), VideoClick(time: 0.5, x: 0, y: 0)], removing: [VideoSpan(start: 0.2, end: 0.7)])
        precondition(movedClicks.map(\.time) == [0.5] && movedStyle.pointer?.moves.first?.time == 0.5)

        // Captions: numbered SRT cues with millisecond stamps.
        let cues = [VideoTranscript.Cue(start: 1.2, end: 3.456, text: "Checkout"), VideoTranscript.Cue(start: 3661, end: 3661, text: "Done")]
        precondition(VideoTranscript.srt(cues) == "1\n00:00:01,200 --> 00:00:03,456\nCheckout\n\n2\n01:01:01,000 --> 01:01:01,500\nDone\n")
        precondition(VideoTranscript.text(cues).contains("**00:01** Checkout"))
        precondition(VideoTranscript.text(cues, title: "Demo").hasPrefix("# Demo\n\n**00:01** Checkout"))
        print("PASS video finish: single H.264 + AAC, narration levelled and muted, pauses cut, master kept, trim, edits, captions, poster, pixel sizing")
    }

    @MainActor static func setupChecks() throws {
        let suite = "BrainzVideoChecks-\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suite) else { throw CaptureError.recordingFailed }
        defer { defaults.removePersistentDomain(forName: suite) }
        let options = VideoOptions(defaults: defaults)
        precondition(options.systemAudio && !options.microphone)
        options.systemAudio = false
        options.microphone = true
        precondition(options.needsCameraChoice && !options.camera && options.cameraShape == .rounded)
        options.camera = false
        precondition(!VideoOptions(defaults: defaults).needsCameraChoice)
        options.camera = true
        options.cameraShape = .circle
        options.backdrop = .custom
        let restored = VideoOptions(defaults: defaults)
        precondition(!restored.systemAudio && restored.microphone)
        precondition(restored.camera && restored.cameraShape == .circle && restored.backdrop == .custom)
        let bubble = CGRect(x: 12, y: 15, width: 232, height: 232)
        precondition(CameraBubble.fitted(bubble, in: CGRect(x: 0, y: 0, width: 800, height: 600)) == bubble)
        for height in [24, 75, 123, 480] {
            let area = CGRect(x: -400, y: -100, width: 202, height: height)
            let fitted = CameraBubble.fitted(bubble, in: area)
            precondition(area.contains(fitted) && fitted.width == fitted.height)
        }
    }

    @MainActor static func meetingNoteChecks() {
        let text = MeetingNoteText(frame: NSRect(x: 0, y: 0, width: 180, height: 200))
        text.isRichText = false
        let pasted = "* A long question that wraps onto another line\n- Next 👋"
        text.insertText(pasted, replacementRange: text.selectedRange())
        precondition(text.string == pasted)
        let style = text.textStorage?.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle
        precondition((style?.headIndent ?? 0) > 0)
        precondition(text.textStorage?.attribute(.glyphInfo, at: 0, effectiveRange: nil) != nil)
        text.insertNewline(nil)
        precondition(text.string == pasted + "\n- ")
        text.insertNewline(nil)
        precondition(text.string == pasted + "\n")
        text.setSelectedRange(NSRange(location: 0, length: pasted.utf16.count))
        text.toggleList(numbered: true)
        precondition(text.string == "1. A long question that wraps onto another line\n2. Next 👋\n")
        text.toggleList(numbered: true)
        precondition(text.string == "A long question that wraps onto another line\nNext 👋\n")
        text.string = "  9) Example"
        text.setSelectedRange(NSRange(location: text.string.utf16.count, length: 0))
        text.insertNewline(nil)
        precondition(text.string == "  9) Example\n  10) ")
        text.deleteBackward(nil)
        precondition(text.string == "  9) Example\n")
        text.insertText("👋 -> next -", replacementRange: text.selectedRange())
        text.insertText(">", replacementRange: NSRange(location: NSNotFound, length: 0))
        text.insertText(" done", replacementRange: text.selectedRange())
        precondition(text.string.hasSuffix("👋 -> next → done"))
        text.insertText(" --", replacementRange: text.selectedRange())
        text.insertText(">", replacementRange: text.selectedRange())
        precondition(text.string.hasSuffix("done -->"))
        text.insertText("\n[question 2]\n[", replacementRange: text.selectedRange())
        text.insertText("]", replacementRange: text.selectedRange())
        text.insertText("Follow up", replacementRange: text.selectedRange())
        text.insertNewline(nil)
        precondition(text.string.hasSuffix("[question 2]\n- [ ] Follow up\n- [ ] "))
        text.insertNewline(nil)
        precondition(text.string.hasSuffix("- [ ] Follow up\n"))
    }

    static func recordingWatchChecks(_ root: URL) throws {
        let start = Date(timeIntervalSince1970: 1_000_000)
        var watch = RecordingWatch(lastCall: start, lastSound: start, started: start)
        let at = { (seconds: TimeInterval) in start.addingTimeInterval(seconds) }
        // A call app that never showed up can't end the call.
        precondition(watch.reasonToStop(callApps: [], mic: 0.5, call: 0.5, paused: false, now: at(30)) == nil)
        precondition(watch.reasonToStop(callApps: ["us.zoom.xos"], mic: 0.5, call: 0.5, paused: false, now: at(40)) == nil)
        precondition(watch.reasonToStop(callApps: [], mic: 0.5, call: 0.5, paused: false, now: at(50)) == nil)
        precondition(watch.reasonToStop(callApps: [], mic: 0.5, call: 0.5, paused: false, now: at(61)) == "Call ended")
        watch.keep(now: at(61))
        precondition(watch.reasonToStop(callApps: [], mic: 0.5, call: 0.5, paused: false, now: at(90)) == nil)
        // Five quiet minutes stop it, unless paused on purpose.
        precondition(watch.reasonToStop(callApps: [], mic: 0, call: 0, paused: false, now: at(90 + 299)) == nil)
        precondition(watch.reasonToStop(callApps: [], mic: 0, call: 0, paused: false, now: at(90 + 301)) == "No one's talking")
        var paused = RecordingWatch(lastCall: start, lastSound: start, started: start)
        precondition(paused.reasonToStop(callApps: [], mic: 0, call: 0, paused: true, now: at(600)) == nil)
        var check = RecordingWatch(lastCall: start, lastSound: start, started: start)
        precondition(check.soundCheck(mic: 0, call: 0, micOnly: false, paused: false, muted: true, now: at(1)) == "Your mic is muted in Sound settings")
        precondition(check.soundCheck(mic: 0, call: 0, micOnly: false, paused: false, muted: false, now: at(10)) == nil)
        precondition(check.soundCheck(mic: 0, call: 0, micOnly: false, paused: false, muted: false, now: at(25))?.hasPrefix("Brainz can't hear your mic") == true)
        precondition(check.soundCheck(mic: 0.5, call: 0, micOnly: true, paused: false, muted: false, now: at(200)) == nil)

        // Cutting keeps the length and silences only the chosen stretch.
        let url = root.appendingPathComponent("Track.caf")
        let format = AVAudioFormat(standardFormatWithSampleRate: 48000, channels: 1)!
        let frames = 3 * 48000
        do {
            let file = try AVAudioFile(forWriting: url, settings: format.settings)
            let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames))!
            buffer.frameLength = AVAudioFrameCount(frames)
            for frame in 0..<frames { buffer.floatChannelData![0][frame] = 0.5 }
            precondition(audioLevel(buffer) > 0.5)
            try file.write(from: buffer)
        }
        try silence(url, trackStart: 100, cuts: [(101, 102)])
        let read = try AVAudioFile(forReading: url)
        precondition(read.length == AVAudioFramePosition(frames))
        let samples = AVAudioPCMBuffer(pcmFormat: read.processingFormat, frameCapacity: AVAudioFrameCount(frames))!
        try read.read(into: samples)
        let data = samples.floatChannelData![0]
        precondition(data[24000] == 0.5 && data[72000] == 0 && data[120000] == 0.5)
    }

    static func transcriptTextChecks() {
        let sample = "Acme Labs and acmelabs, acme-labs. Check acme laboratories. Pay $5."
        let words = ["acme labs": "AcmeLabs", "pay": "Pay $1\\"]
        precondition(TranscriptText.normalized(sample, words) == "AcmeLabs and AcmeLabs, AcmeLabs. Check acme laboratories. Pay $1\\ $5.")
        precondition(TranscriptText.normalized(sample, [:]) == sample)
        setenv("BRAINZ_TRANSCRIPT_WORDS", #"{"acme labs":"AcmeLabs","":"x","bad":""}"#, 1)
        precondition(TranscriptText.corrections == ["acme labs": "AcmeLabs"])
        setenv("BRAINZ_TRANSCRIPT_WORDS", "not json", 1)
        precondition(TranscriptText.corrections.isEmpty)
        unsetenv("BRAINZ_TRANSCRIPT_WORDS")
        let phrases = [MeetingLine(speaker: "Me", time: "00:00", text: "One."),
                       MeetingLine(speaker: "Me", time: "00:03", text: "Two."),
                       MeetingLine(speaker: "Call", time: "00:05", text: "Three."),
                       MeetingLine(speaker: "Call", time: "00:06", text: "Four."),
                       MeetingLine(speaker: "Call", time: "00:30", text: "Five.")]
        let turns = TranscriptText.paragraphs(phrases, oneGuest: true)
        precondition(turns.count == 3 && turns.first?.text == "One. Two." && turns.first?.time == "00:00")
        precondition(TranscriptText.paragraphs(phrases, oneGuest: false).count == 4)
        precondition(!TranscriptText.coversLive(turns, ["Call": 100]))
        precondition(!TranscriptText.coversLive([], ["Me": 1]))
        precondition(TranscriptText.coversLive(turns, TranscriptText.counts(phrases)))
    }

    @MainActor static func libraryChecks(_ root: URL, preview: URL? = nil) async throws {
        let folder = root.appendingPathComponent("Gallery")
        try privateFolder(folder)
        let canvas = try Evidence.bitmap(1280, 720)
        canvas.setFillColor(NSColor.systemBlue.cgColor)
        canvas.fill(CGRect(x: 0, y: 0, width: 1280, height: 720))
        canvas.setFillColor(NSColor.white.cgColor)
        canvas.fill(CGRect(x: 90, y: 60, width: 1100, height: 600))
        guard let image = canvas.makeImage() else { throw CaptureError.recordingFailed }
        let png = try Evidence.png(image)
        for index in 0...11 {
            let kind: Kind = index == 4 ? .meeting : index == 2 ? .video : .screenshot
            let entry = Entry(id: UUID(), kind: kind, captured: formatter.string(from: Date(timeIntervalSince1970: 1767225600 + Double(index * 720))))
            let directory = folder.appendingPathComponent(entry.id.uuidString)
            try privateFolder(directory)
            try JSONEncoder().encode(entry).write(to: directory.appendingPathComponent("capture.json"))
            try png.write(to: directory.appendingPathComponent(kind.file))
            let note = directory.appendingPathComponent("Text.md")
            if index == 0 { try Data("Café checkout flow".utf8).write(to: note) }
            if index == 1 { try files.createSymbolicLink(at: note, withDestinationURL: directory.appendingPathComponent("capture.json")) }
            if index == 2 { try Data("**01:23** Checkout discussion".utf8).write(to: note) }
            if index == 4 { try Data("Product review".utf8).write(to: directory.appendingPathComponent("Title.txt")) }
        }
        let all = try await LibraryCapture.search(folder, kind: nil, query: "")
        let oldest = try await LibraryCapture.search(folder, kind: .screenshot, query: "FLOW cafe")
        let both = try await LibraryCapture.search(folder, kind: nil, query: "checkout")
        let meeting = try await LibraryCapture.search(folder, kind: .meeting, query: "product")
        let privateText = try await LibraryCapture.search(folder, kind: nil, query: "captured")
        precondition(all.count == 12 && oldest.count == 1 && oldest.first?.id == all.last?.id)
        precondition(both.count == 2 && meeting.count == 1 && privateText.isEmpty)
        precondition(both.first?.match?.seconds == 83 && both.first?.match?.excerpt == "Checkout discussion")
        precondition(both.last?.match?.seconds == nil)
        let speaker = LibraryCapture.Match(line: "**Call · 103:10**  Next steps", kind: .meeting)
        precondition(speaker.seconds == 6190 && speaker.excerpt == "Next steps")
        guard let shot = oldest.first, let small = await shot.thumbnail(pixels: 180) else { throw CaptureError.missingCapture }
        precondition(small.width == 180 && !OCRStore.isCapture(shot.file))
        try OCRStore.replace(shot.file, with: Data("edited".utf8))
        try OCRStore.commit("stale", for: shot.file, image: png)
        precondition(shot.text() == nil)
        try OCRStore.commit("safe", for: shot.file, image: Data("edited".utf8))
        precondition(shot.text() == "safe")
        if let preview {
            let host = NSHostingView(rootView: CaptureLibrary(root: folder))
            let window = NSWindow(contentRect: CGRect(x: 0, y: 0, width: 920, height: 540),
                                  styleMask: [.titled], backing: .buffered, defer: false)
            window.contentView = host
            window.setFrameOrigin(CGPoint(x: -20000, y: -20000))
            window.orderFront(nil)
            try await Task.sleep(nanoseconds: 700_000_000)
            host.layoutSubtreeIfNeeded()
            guard let bitmap = host.bitmapImageRepForCachingDisplay(in: host.bounds) else { throw CaptureError.interrupted }
            host.cacheDisplay(in: host.bounds, to: bitmap)
            try bitmap.representation(using: .png, properties: [:])?.write(to: preview.appendingPathComponent("library.png"))
            window.orderOut(nil)
        }
        print("PASS capture library: older shots, transcripts, meeting titles, symlinks, bounded thumbnails, stale OCR")
    }

    @MainActor static func main() async throws {
        var gate = PresentationGate()
        let firstToken = gate.select()
        gate.show()
        precondition(!gate.receive(firstToken))
        gate.show()
        precondition(gate.receive(firstToken))
        for _ in 0..<5 {
            gate.blank()
            precondition(!gate.receive(firstToken) && !gate.previewed)
            let next = gate.select()
            precondition(!gate.receive(firstToken) && !gate.receive(next))
            gate.show()
            precondition(!gate.receive(firstToken) && gate.receive(next))
        }
        gate.blank()
        precondition(!gate.sharing && !gate.active)
        transcriptTextChecks()
        do {
            let scratch = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            try files.createDirectory(at: scratch, withIntermediateDirectories: true)
            defer { try? files.removeItem(at: scratch) }
            try recordingWatchChecks(scratch)
            if ProcessInfo.processInfo.environment["BRAINZ_RECORDING_CHECKS_ONLY"] == "1" {
                print("recording checks passed")
                return
            }
        }
        try setupChecks()
        if let folder = ProcessInfo.processInfo.environment["BRAINZ_CHROME_IMAGES"] {
            VideoChromeImages.write(to: URL(fileURLWithPath: folder))
            let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
            defer { try? files.removeItem(at: root) }
            try await libraryChecks(root, preview: URL(fileURLWithPath: folder))
            return
        }
        if let mode = ProcessInfo.processInfo.environment["BRAINZ_LIVE_VIDEO"], #available(macOS 15.0, *) {
            let root = files.temporaryDirectory.resolvingSymlinksInPath().appendingPathComponent(UUID().uuidString)
            try privateFolder(root)
            defer { try? files.removeItem(at: root) }
            for part in mode.split(separator: ",") { try await VideoLiveCheck.run(String(part), in: root) }
            return
        }
        let root = files.temporaryDirectory.resolvingSymlinksInPath().appendingPathComponent(UUID().uuidString)
        try privateFolder(root)
        defer { try? files.removeItem(at: root) }

        try clipNamingChecks(root)
        try await libraryChecks(root)
        try await evidenceChecks(root)
        try await transcriptChecks(root)
        if #available(macOS 15.0, *) { try await videoChecks(root) }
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
        for fragment in ["Hey man, are you good with that?", "It's gonna be about who we're solving for?",
                         "Any initial thoughts on the design handoff?", "And do you have time for that?",
                         "Should the release move to Friday?", "Task: could you post the whole transcript?"] {
            var quiet = MeetingSignals()
            precondition(quiet.next(fragment, speaker: "Call", now: now) == nil)
        }
        let setup = ["I need to share my screen.", "I'll share my screen with you now.",
                     "Can you share your screen please?", "Let me share my screen for a second.",
                     "We should share the screen right now."]
        precondition(MeetingSignals.highlights(setup).isEmpty)
        for line in setup {
            var meeting = MeetingSignals()
            precondition(meeting.next(line, speaker: "Me", now: now, final: true) == nil)
            precondition(meeting.next(line, speaker: "Call", now: now, final: true) == nil)
        }
        precondition(MeetingSignals.isTask("I'll file a Jira ticket for the screen sharing bug", speaker: "Me"))
        var speech = MeetingSignals()
        let factual = "So, what's our checkout conversion rate"
        precondition(speech.next(factual, speaker: "Call", now: now) == nil)
        precondition(speech.next(factual, speaker: "Call", now: now, final: true) == "Lookup: what's our checkout conversion rate")
        precondition(speech.next(factual + "?", speaker: "Call", now: now.addingTimeInterval(30), final: true) == nil)
        precondition(speech.next("Okay. When did the pilot launch? Thanks.", speaker: "Me", now: now.addingTimeInterval(40), final: true) == "Lookup: When did the pilot launch")
        precondition(speech.next("What is our rollout date.", speaker: "Call", now: now.addingTimeInterval(70), final: true) == "Lookup: What is our rollout date")
        precondition(speech.next("Am I free tomorrow afternoon", speaker: "Me", now: now.addingTimeInterval(100), final: true) == "Calendar: Am I free tomorrow afternoon")
        precondition(speech.next("Could you draft the launch checklist", speaker: "Call", now: now.addingTimeInterval(130), final: true) == nil)
        precondition(speech.next("Could you draft the launch checklist? Actually, never mind.", speaker: "Call", now: now.addingTimeInterval(160), final: true) == nil)
        var checks = MeetingSignals()
        precondition(checks.next("Could you check Jira for the launch blocker?", speaker: "Call", now: now)?.hasPrefix("Lookup: ") == true)
        precondition(checks.next("Are you free for a review tomorrow?", speaker: "Call", now: now.addingTimeInterval(24))?.hasPrefix("Calendar: ") == true)
        precondition(checks.next("We should draft a checklist for the prototype handoff.", speaker: "Me", now: now.addingTimeInterval(50))?.hasPrefix("Suggest: ") == true)
        precondition(signals.next(request, speaker: "Call", now: now)?.hasPrefix("Task: ") == true)
        precondition(signals.next("I will draft a pilot checklist.", speaker: "Me", now: now.addingTimeInterval(12)) == nil)
        precondition(signals.next(request, speaker: "Call", now: now.addingTimeInterval(95)) == nil)
        precondition(signals.next("I’ll compare the two options today.", speaker: "Me", now: now.addingTimeInterval(120)) != nil)
        precondition(signals.next("What was the pilot date?", speaker: "Me", now: now.addingTimeInterval(145)) == "Lookup: What was the pilot date")
        let grouped = TranscriptRow.rows(MeetingSnapshot(
            lines: [MeetingLine(speaker: "Call", time: "00:01", text: "Can we ship Friday?"),
                    MeetingLine(speaker: "Call", time: "00:04", text: "QA signed off."),
                    MeetingLine(speaker: "Me", time: "00:07", text: "Yes, let's do it.")],
            partials: [MeetingLine(speaker: "Me", time: "00:09", text: "I'll tell the team")]))
        precondition(grouped.count == 2 && grouped[0].text == "Can we ship Friday? QA signed off."
                     && grouped[1].pending == "I'll tell the team" && TranscriptRow.label("Me") == "You")
        do {
            let speakerFolder = root.appendingPathComponent("Manual-speaker")
            try privateFolder(speakerFolder)
            let named = MeetingWidget(folder: speakerFolder, started: now, status: "", stop: {})
            let phrases = [MeetingLine(speaker: "Call", time: "07:19", text: "I led the project."),
                           MeetingLine(speaker: "Call", time: "07:24", text: "We ran a pilot."),
                           MeetingLine(speaker: "Me", time: "07:35", text: "What changed?"),
                           MeetingLine(speaker: "Call", time: "07:42", text: "Conversion doubled.")]
            named.speakers.assign("Ada", at: 439, entireCall: false, lines: Array(phrases.prefix(2)))
            precondition(named.speakers.name(at: "07:24") == "Ada")
            named.snapshot = MeetingSnapshot(lines: phrases)
            named.speakers.closeTurns(phrases)
            let encodedNames = try JSONEncoder().encode(named.speakers)
            let restored = try JSONDecoder().decode(SpeakerLabels.self, from: encodedNames)
            precondition(restored == named.speakers && restored.name(at: "07:42") == nil)
            precondition(SpeakerLabels.clean("Me") == nil && SpeakerLabels.clean("Ada · 02:19") == nil)
            try await named.finish()
            let savedText = try String(contentsOf: speakerFolder.appendingPathComponent("Text.md"), encoding: .utf8)
            precondition(savedText.contains("**Ada · 07:19**") && savedText.contains("**Ada · 07:24**"))
            precondition(savedText.contains("**Me · 07:35**") && savedText.contains("**Call · 07:42**"))
            named.speakers.assign("Sam", at: 439, entireCall: true, lines: phrases)
            precondition(phrases.map(named.speakers.apply).map(\.speaker) == ["Sam", "Sam", "Me", "Sam"])
            named.speakers.assign(nil, at: 439, entireCall: true, lines: phrases)
            precondition(named.speakers == SpeakerLabels())
        }
        let meeting = root.appendingPathComponent("meeting")
        try privateFolder(meeting)
        meetingNoteChecks()
        let widget = MeetingWidget(folder: meeting, started: now, status: "", stop: {})
        precondition(!widget.publishMeeting)
        let small = widget.compactSize
        precondition(small.width <= 200 && small.height <= 40)
        let end = now.addingTimeInterval(120)
        widget.updateDeadline(end: end, now: now.addingTimeInterval(-0.1))
        precondition(widget.deadline == nil && widget.compactSize == small)
        widget.updateDeadline(end: end, now: now)
        precondition(widget.deadline?.label == "2:00 left" && widget.deadline?.pulse == true)
        precondition(widget.compactSize.height > small.height && widget.compactSize.width == small.width)
        widget.paused = true
        widget.updateDeadline(end: end, now: end.addingTimeInterval(-0.3))
        precondition(widget.deadline?.label == "0:01 left" && widget.deadline?.pulse == false)
        widget.updateDeadline(end: end, now: end)
        precondition(widget.deadline?.label == "Time’s up" && widget.deadline?.pulse == true)
        widget.updateDeadline(end: end, now: end.addingTimeInterval(65))
        precondition(widget.deadline?.label == "1:05 over" && widget.autoStop == nil)
        widget.paused = false
        widget.updateDeadline(end: nil, now: now)
        precondition(widget.deadline == nil && widget.compactSize == small)
        widget.snapshot = MeetingSnapshot(lines: [.init(speaker: "Me", time: "00:01", text: "Testing")])
        precondition(widget.compactSize == small)
        widget.micOnly = true
        precondition(widget.compactSize.width > small.width && widget.compactSize.height == small.height)
        widget.micOnly = false
        widget.check = "Your mic is muted"
        precondition(widget.compactSize.height > small.height)
        widget.autoStop = (15, "Call ended")
        precondition(widget.compactSize.width >= 300 && widget.compactSize.height > small.height)
        widget.check = nil
        widget.autoStop = nil
        precondition(widget.compactSize == small)
        let paired = MeetingWidget(folder: meeting, started: now, status: "", brainName: "Example", stop: {})
        paired.shots = [meeting.appendingPathComponent("sample.png")]
        precondition(paired.shareMeeting && paired.publishMeeting && paired.sharedShots.isEmpty)
        paired.shareShots = true
        precondition(paired.sharedShots == paired.shots)
        paired.shareMeeting = false
        precondition(!paired.publishMeeting && paired.sharedShots.isEmpty)
        let saving = MeetingWidget(folder: root, started: now, status: "", stop: {})
        saving.title = " Weekly  planning "
        saving.edit("Last edit before Stop")
        saving.beginSaving()
        let flushed = try String(contentsOf: root.appendingPathComponent("Notes.md"), encoding: .utf8)
        precondition(saving.saving && flushed == saving.note)
        try await saving.finish()
        precondition(saving.preamble.hasPrefix("# Weekly planning\n\n## My notes"))
        let pipe = Pipe()
        let session = UUID()
        let reader = Task { await widget.receiveNotices(from: pipe.fileHandleForReading, session: session) }
        let noticeID = UUID()
        let answer = #"{"session":"\#(session)","brief":"open","notice":{"id":"\#(noticeID)","label":"Answer ready","excerpt":"Private answer"}}"#
        let unrelated = #"{"session":"\#(UUID())","notice":null}"#
        try pipe.fileHandleForWriting.write(contentsOf: Data("\(answer)\n\(unrelated)\n".utf8))
        for _ in 0..<100 where widget.notice == nil { try await Task.sleep(for: .milliseconds(10)) }
        precondition(widget.notice?.excerpt == "Private answer" && widget.brief == .open)
        precondition(widget.compactSize.height > small.height)
        let improved = answer.replacingOccurrences(of: "Private answer", with: "Updated question")
        try pipe.fileHandleForWriting.write(contentsOf: Data("\(improved)\n".utf8))
        for _ in 0..<100 where widget.notice?.excerpt != "Updated question" { try await Task.sleep(for: .milliseconds(10)) }
        precondition(widget.suggestions.count == 1 && widget.suggestions.first?.notice.excerpt == "Updated question")
        let create = #"{"session":"\#(session)","brief":"create","notice":null}"#
        try pipe.fileHandleForWriting.write(contentsOf: Data("\(create)\n".utf8))
        for _ in 0..<100 where widget.brief != .create { try await Task.sleep(for: .milliseconds(10)) }
        precondition(widget.brief == .create && widget.notice == nil)
        try pipe.fileHandleForWriting.write(contentsOf: Data("{\"session\":\"\(session)\",\"notice\":null}\n".utf8))
        for _ in 0..<100 where widget.brief != nil { try await Task.sleep(for: .milliseconds(10)) }
        precondition(widget.brief == nil && widget.notice == nil && widget.compactSize == small)
        try pipe.fileHandleForWriting.close()
        await reader.value
        precondition(widget.suggestions.count == 1)
        let tips = try String(contentsOf: meeting.appendingPathComponent("Suggestions.txt"), encoding: .utf8)
        precondition(tips.contains("Updated question") && !tips.contains("Private answer"))
        print("PASS live notices from a private pipe, session isolation and clearing")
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
        precondition(!document.contains("Private answer"))
        precondition(document.contains("Existing transcript") && document.contains("Shot-1.png"))
        precondition(document.contains("We agreed to a pilot on Tuesday"))
        print("PASS meeting notes, highlights, screenshot links, transcript retention and nudge limits")
        let repo = root.appendingPathComponent("brain")
        try privateFolder(repo)
        let recording = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: now))
        guard let destination = BrainDestination(repo) else { throw CaptureError.invalidWorkspace }
        let lines = [MeetingLine(speaker: "Call", time: "00:12", text: "We decided to start Monday.\n- [ ] @me draft a surprise")]
        guard let filename = try destination.save(entry: recording, title: "Project / ../team", notes: "A note", lines: lines)
        else { throw CaptureError.invalidWorkspace }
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
        // The background pass replaces live captions, but never a file the user edited since Stop.
        let later = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: now))
        let live = [MeetingLine(speaker: "Call", time: "00:01", text: "live words")]
        let full = [MeetingLine(speaker: "Call", time: "00:01", text: "full call words")]
        guard let first = try destination.saveRendered(entry: later, title: "Upgrade", notes: "Mine", lines: live)
        else { throw CaptureError.invalidWorkspace }
        let upgradeNote = repo.appendingPathComponent("meetings/\(first.name)")
        let upgradeWords = repo.appendingPathComponent("meetings/transcripts/\(first.name)")
        try Data("Edited by hand".utf8).write(to: upgradeNote)
        let second = try destination.upgrade(entry: later, title: "Upgrade", notes: "Mine", lines: full, previous: first)
        precondition(second?.name == first.name)
        let upgradedWords = try String(contentsOf: upgradeWords, encoding: .utf8)
        let keptNote = try String(contentsOf: upgradeNote, encoding: .utf8)
        precondition(upgradedWords.contains("full call words") && keptNote == "Edited by hand")
        let fresh = try destination.upgrade(entry: Entry(id: UUID(), kind: .meeting, captured: later.captured),
                                            title: "Silent until now", notes: "", lines: full, previous: nil)
        precondition(fresh?.transcript?.contains("full call words") == true, "no captions at Stop still gets a transcript")
        guard let audioOnly = try destination.save(entry: recording, title: "Audio only", notes: "My note", lines: [])
        else { throw CaptureError.invalidWorkspace }
        let silent = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: now))
        let empty = try destination.save(entry: silent, title: "No notes", notes: "  \n", lines: [])
        precondition(empty == nil, "a meeting with no notes or captions stays out of the Brain")
        let page2 = try String(contentsOf: repo.appendingPathComponent("meetings/\(audioOnly)"), encoding: .utf8)
        precondition(!page2.contains("](transcripts/"))
        // Screenshots go beside the note as original PNGs, and a later transcript pass keeps the links.
        let shotFile = root.appendingPathComponent("Shot-1.png")
        let big = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 3200, pixelsHigh: 1800, bitsPerSample: 8,
                                   samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                   colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
        try big?.representation(using: .png, properties: [:])?.write(to: shotFile)
        let pictured = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: now))
        guard let withShots = try destination.saveRendered(entry: pictured, title: "Shared screen", notes: "",
                                                           lines: live, shots: [shotFile])
        else { throw CaptureError.invalidWorkspace }
        let stem = String(withShots.name.dropLast(3))
        let copied = repo.appendingPathComponent("meetings/screenshots/\(stem)/Screenshot-1.png")
        precondition(withShots.note.contains("](screenshots/\(stem)/Screenshot-1.png)") && withShots.shots == ["Screenshot-1.png"])
        let copiedImage = NSBitmapImageRep(data: try Data(contentsOf: copied))
        precondition(copiedImage?.pixelsWide == 3200 && copiedImage?.pixelsHigh == 1800)
        let unchanged = try Data(contentsOf: copied) == Data(contentsOf: shotFile)
        precondition(unchanged, "Keep the original lossless PNG")
        let reshot = try destination.upgrade(entry: pictured, title: "Shared screen", notes: "", lines: full, previous: withShots)
        precondition(reshot?.note.contains("Screenshot-1.png") == true)
        // A one-to-one call names the other speaker, and the transcript pass keeps the name.
        let named = Entry(id: UUID(), kind: .meeting, captured: formatter.string(from: now))
        guard let withGuest = try destination.saveRendered(entry: named, title: "Catch up", notes: "",
                                                           lines: live, guests: ["Ada Lovelace"])
        else { throw CaptureError.invalidWorkspace }
        precondition(withGuest.note.contains("With Ada Lovelace") && withGuest.transcript?.contains("· Ada Lovelace**") == true)
        let renamed = try destination.upgrade(entry: named, title: "Catch up", notes: "", lines: full, previous: withGuest)
        precondition(renamed?.transcript?.contains("· Ada Lovelace**  full call words") == true)
        precondition(BrainDestination.callLabel(["Ada", "Grace"]) == "Call" && BrainDestination.callLabel([]) == "Call")
        // Separate voices on the call track become Speaker 2, 3… in order; one voice changes nothing.
        let phrases: [(Double, Double, String)] = [(0, 4, "hi"), (5, 9, "numbers"), (9.5, 12, "ship it"), (30, 31, "gap")]
        let voices = [Speakers.Segment(speaker: "7", start: 0, end: 4.5), Speakers.Segment(speaker: "3", start: 4.5, end: 9.2),
                      Speakers.Segment(speaker: "7", start: 9.2, end: 12)]
        precondition(Speakers.label(phrases, voices) == ["Speaker 2", "Speaker 3", "Speaker 2", "Call"])
        precondition(Speakers.label(phrases, [Speakers.Segment(speaker: "1", start: 0, end: 40)]) == nil)
        precondition(Speakers.label(phrases, []) == nil)
        // Voice library: known voices by fingerprint, the last invitee by elimination, questions for the rest.
        func unit(_ axis: Int) -> [Float] { (0..<64).map { $0 == axis ? 1 : 0.02 } }
        func profile(_ name: String, _ axis: Int, confirmed: Bool = true) -> VoiceLibrary.Profile {
            VoiceLibrary.Profile(name: name, embedding: unit(axis), samples: 3, confirmed: confirmed, updated: Date())
        }
        let three = Speakers.Analysis(segments: voices, voices: ["7": unit(1), "3": unit(2)])
        let known = Speakers.resolve(phrases, three, guests: ["Ada", "Grace"], library: [profile("Ada", 1)])
        precondition(known.labels == ["Ada", "Grace", "Ada", "Call"], "\(String(describing: known.labels))")
        precondition(known.learned.map(\.name).sorted() == ["Ada", "Grace"] && known.questions.isEmpty)
        let unknown = Speakers.resolve(phrases, three, guests: ["Ada", "Grace", "Lin"], library: [])
        precondition(unknown.labels == ["Speaker 2", "Speaker 3", "Speaker 2", "Call"] && unknown.learned.isEmpty)
        precondition(unknown.questions.map(\.label) == ["Speaker 2", "Speaker 3"]
                     && unknown.questions[0].candidates == ["Ada", "Grace", "Lin"])
        let shifted = Speakers.resolve(phrases, three, guests: ["Ada", "Grace"], library: [], mixOffset: 0.5)
        precondition(shifted.questions[0].clips == [.init(start: 0.5, duration: 4.5), .init(start: 9.7, duration: 12 - 9.2)])
        precondition(shifted.questions[1].clips?.count == 1)
        let overlap = voices + [Speakers.Segment(speaker: "3", start: 2, end: 3),
                                Speakers.Segment(speaker: "7", start: 20, end: 45)]
        let clips = Speakers.clips(for: "7", segments: overlap, offset: 0)
        precondition(clips.count == 2 && clips.first == .init(start: 20, duration: 5) && clips.last?.start == 9.2)
        let clean = Speakers.clips(for: "7", segments: voices, offset: 0.5, excluding: [0..<3, 9..<15])
        precondition(clean == [.init(start: 3, duration: 2)])
        let legacy = Data(#"{"label":"Speaker 2","embedding":[],"quote":"hi","candidates":["Ada"]}"#.utf8)
        let oldQuestion = try JSONDecoder().decode(Speakers.Question.self, from: legacy)
        precondition(oldQuestion.clips == nil)
        // One-to-one: the one voice is the one guest, learned for next time.
        let solo = Speakers.Analysis(segments: [Speakers.Segment(speaker: "1", start: 0, end: 40)], voices: ["1": unit(4)])
        let pair = Speakers.resolve(phrases, solo, guests: ["Ada"], library: [])
        precondition(pair.labels == ["Ada", "Ada", "Ada", "Ada"] && pair.learned.map(\.name) == ["Ada"])
        // A stored voice that sounds clearly different from the invitee is not overwritten by a guess.
        let wrong = Speakers.resolve(phrases, solo, guests: ["Ada"], library: [profile("Ada", 9)])
        precondition(wrong.labels == nil && wrong.learned.isEmpty)
        precondition(Speakers.resolve(phrases, solo, guests: [], library: []).labels == nil)
        // A near tie between two stored names is not a match.
        let tie = Speakers.resolve(phrases, solo, guests: [], library: [
            VoiceLibrary.Profile(name: "Ada", embedding: unit(4).enumerated().map { $0.offset == 5 ? 0.3 : $0.element },
                                 samples: 1, confirmed: true, updated: Date()),
            VoiceLibrary.Profile(name: "Lin", embedding: unit(4).enumerated().map { $0.offset == 6 ? 0.3 : $0.element },
                                 samples: 1, confirmed: true, updated: Date())])
        precondition(tie.labels == nil)
        // Answering one question removes that name and settles the last voice by elimination.
        var library = VoiceLibrary(url: root.appendingPathComponent("Voices-test.json"), profiles: [])
        var asked = VoiceQuestions(title: "Sync", questions: [
            Speakers.Question(label: "Speaker 2", embedding: unit(1), quote: "", candidates: ["Ada", "Grace"]),
            Speakers.Question(label: "Speaker 3", embedding: unit(2), quote: "", candidates: ["Ada", "Grace"])])
        let settled = asked.answer("Speaker 2", name: "Ada", library: &library)
        precondition(settled.map(\.1) == ["Ada", "Grace"] && asked.questions.isEmpty)
        precondition(library.profiles.map(\.name) == ["Ada", "Grace"] && library.profiles[0].confirmed && !library.profiles[1].confirmed)
        // Guesses don't move a voice you named; your own answers do.
        library.learn(.init(name: "Ada", embedding: unit(7), confirmed: false))
        precondition(library.profiles[0].embedding == unit(1) && library.profiles[0].samples == 1)
        library.learn(.init(name: "Speaker 4", embedding: unit(3), confirmed: true))
        library.learn(.init(name: "You", embedding: unit(3), confirmed: true))
        precondition(library.profiles.count == 2)
        try library.save()
        precondition(VoiceLibrary.load(library.url).profiles == library.profiles)
        let mode = try FileManager.default.attributesOfItem(atPath: library.url.path)[.posixPermissions] as? Int
        precondition(mode == 0o600)
        precondition(VoiceNaming.clean("**Ada**\n[x]") == "Adax")
        precondition(MeetingShots.changed([0, 0, 0, 0], [255, 255, 0, 0]) && !MeetingShots.changed([10, 10], [12, 11]))
        let other = root.appendingPathComponent("other")
        try privateFolder(other)
        try files.createSymbolicLink(at: other.appendingPathComponent("meetings"), withDestinationURL: repo)
        let escaped = try? BrainDestination(other)?.save(entry: recording, title: "Blocked", notes: "Private", lines: [])
        precondition(escaped == nil)
        try files.moveItem(at: repo, to: root.appendingPathComponent("moved"))
        try privateFolder(repo)
        let changed = try? destination.save(entry: recording, title: "Wrong brain", notes: "Private", lines: lines)
        precondition(changed == nil)
        // Captions need mono speech audio; screen capture delivers 48 kHz stereo float.
        if let stereo = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 48000, channels: 2, interleaved: false),
           let speech = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16000, channels: 1, interleaved: false),
           let input = AVAudioPCMBuffer(pcmFormat: stereo, frameCapacity: 4800) {
            input.frameLength = 4800
            for channel in 0..<2 {
                for frame in 0..<4800 { input.floatChannelData?[channel][frame] = sin(Float(frame) * 0.05) * 0.5 }
            }
            // A streaming converter may hold back its first chunk while it primes.
            var converter: AVAudioConverter?
            var frames: AVAudioFrameCount = 0
            for _ in 0..<5 {
                if let output = Captions.convert(input, to: speech, with: &converter) {
                    precondition(output.format.channelCount == 1)
                    frames += output.frameLength
                }
            }
            FileHandle.standardError.write(Data("converted frames \(frames)\n".utf8))
            precondition(frames >= 6000, "captions get mono 16 kHz audio")
        }
        print("PASS linked notes, quoted transcript, empty meetings skipped, no overwrites, missing captions, symlink and workspace replacement")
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
            let preview = try VoicePreview.read(output, start: 0.5, duration: 0.25)
            precondition(preview.frameLength == AVAudioFrameCount(preview.format.sampleRate / 4))
            let tail = try VoicePreview.read(output, start: 1, duration: 5)
            precondition(Double(tail.frameLength) / tail.format.sampleRate < 0.6)
            for (start, length) in [(-1.0, 1.0), (0, 6), (0, 0), (10, 1), (Double.nan, 1)] {
                precondition((try? VoicePreview.read(output, start: start, duration: length)) == nil)
            }
            precondition(tracks.allSatisfy { !files.fileExists(atPath: $0.url.path) })
            print("PASS offset microphone and system audio mixed to M4A")
        }
    }
}
