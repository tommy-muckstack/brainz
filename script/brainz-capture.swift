import AppKit
import AVFoundation
import CryptoKit
import ScreenCaptureKit
import Speech
import Vision

enum CaptureError: String, Error {
    case invalidCommand, invalidWorkspace, missingCapture, recordingBusy, unsupportedMac
    case noDisplay, permissionDenied, noAudio, badAudio, interrupted, recordingFailed
}

let files = FileManager.default
let library = files.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Brainz/Captures")
let formatter = ISO8601DateFormatter()

func emit(_ object: Any) throws {
    var data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
    data.append(10)
    try FileHandle.standardOutput.write(contentsOf: data)
}

enum Kind: String, Codable {
    case screenshot, video, meeting

    var file: String {
        switch self {
        case .screenshot: return "Screenshot.png"
        case .video: return "Screen.mp4"
        case .meeting: return "Meeting.m4a"
        }
    }
}

struct Entry: Codable {
    let id: UUID
    let kind: Kind
    let captured: String

    func dictionary(in root: URL) -> [String: String] {
        let folder = root.appendingPathComponent(id.uuidString)
        var item = ["id": id.uuidString, "kind": kind.rawValue, "captured": captured,
                    "file": folder.appendingPathComponent(kind.file).path]
        let note = folder.appendingPathComponent("Text.md")
        if files.fileExists(atPath: note.path) { item["text"] = note.path }
        return item
    }
}

func privateFolder(_ url: URL) throws {
    try files.createDirectory(at: url, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    guard try url.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true else {
        throw CaptureError.invalidWorkspace
    }
}

func regular(_ file: URL) -> Bool {
    guard let values = try? file.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey]) else { return false }
    return values.isRegularFile == true && values.isSymbolicLink != true
}

func load(_ root: URL, _ id: UUID) throws -> Entry {
    let folder = root.appendingPathComponent(id.uuidString)
    let metadata = folder.appendingPathComponent("capture.json")
    guard try folder.resourceValues(forKeys: [.isSymbolicLinkKey]).isSymbolicLink != true,
          regular(metadata) else { throw CaptureError.missingCapture }
    let entry = try JSONDecoder().decode(Entry.self, from: Data(contentsOf: metadata))
    guard entry.id == id, regular(folder.appendingPathComponent(entry.kind.file)) else {
        throw CaptureError.missingCapture
    }
    return entry
}

func entries(_ root: URL) throws -> [Entry] {
    try files.contentsOfDirectory(atPath: root.path).compactMap { name in
        guard let id = UUID(uuidString: name) else { return nil }
        return try? load(root, id)
    }.sorted { $0.captured > $1.captured }
}

func screenshot(_ url: URL) throws -> Bool {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
    process.arguments = ["-i", "-x", "-t", "png", url.path]
    try process.run()
    process.waitUntilExit()
    guard regular(url) else { return false }
    let request = VNRecognizeTextRequest()
    request.recognitionLevel = .accurate
    do { try VNImageRequestHandler(url: url).perform([request]) } catch { return true }
    let text = request.results?.compactMap { $0.topCandidates(1).first?.string }.joined(separator: "\n") ?? ""
    if !text.isEmpty {
        try text.write(to: url.deletingLastPathComponent().appendingPathComponent("Text.md"),
                       atomically: true, encoding: .utf8)
    }
    return true
}

// Recognition is optional. Never fall back to network dictation.
final class Captions {
    private let speaker: String
    private let folder: URL
    private let recognizer: SFSpeechRecognizer
    private var task: SFSpeechRecognitionTask?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var started = Date.distantPast
    private var latest = ""
    private var lastQuestion = ""
    private var generation = 0
    private let queue: DispatchQueue

    init?(_ speaker: String, folder: URL, queue: DispatchQueue) {
        guard let recognizer = SFSpeechRecognizer(), recognizer.supportsOnDeviceRecognition else { return nil }
        self.recognizer = recognizer
        self.speaker = speaker
        self.folder = folder
        self.queue = queue
    }

    func append(_ buffer: AVAudioPCMBuffer) {
        if Date().timeIntervalSince(started) > 48 {
            finish()
            started = Date()
            let request = SFSpeechAudioBufferRecognitionRequest()
            request.requiresOnDeviceRecognition = true
            request.shouldReportPartialResults = true
            request.addsPunctuation = true
            self.request = request
            let token = generation
            task = recognizer.recognitionTask(with: request) { [weak self] result, error in
                let text = result?.bestTranscription.formattedString
                let ended = result?.isFinal == true || error != nil
                self?.queue.async { [weak self] in
                    guard let self, self.generation == token else { return }
                    if let text {
                        self.latest = text
                        self.offerQuestion(text)
                    }
                    if ended { self.finish() }
                }
            }
        }
        request?.append(buffer)
    }

    private func offerQuestion(_ text: String) {
        guard speaker == "Me", text.hasSuffix("?"),
              let question = text.split(whereSeparator: { ".!?".contains($0) }).last,
              question.count >= 18, question.count <= 260, String(question) != lastQuestion else { return }
        lastQuestion = String(question)
        do {
            try Data(question.utf8).write(to: folder.appendingPathComponent("Question.txt"), options: .atomic)
        } catch {
            FileHandle.standardError.write(Data("Live hints unavailable.\n".utf8))
        }
    }

    func finish() {
        generation += 1
        request?.endAudio()
        task?.cancel()
        request = nil
        task = nil
        started = .distantPast
        guard !latest.isEmpty else { return }
        defer { latest = "" }
        let url = folder.appendingPathComponent("Text.md")
        let line = "**\(speaker)**  \(latest)\n\n"
        do {
            if !files.fileExists(atPath: url.path) {
                try Data("# Meeting transcript\n\n".utf8).write(to: url, options: .withoutOverwriting)
            }
            let handle = try FileHandle(forWritingTo: url)
            try handle.seekToEnd()
            try handle.write(contentsOf: Data(line.utf8))
            try handle.close()
        } catch {
            FileHandle.standardError.write(Data("Could not save captions.\n".utf8))
        }
    }
}

@available(macOS 15.0, *)
final class AudioTrack {
    let url: URL
    var writer: AVAudioFile?
    var start: Double?
    var captions: Captions?

    init(_ url: URL) { self.url = url }

    func append(_ sample: CMSampleBuffer) throws {
        guard let description = sample.formatDescription else { throw CaptureError.badAudio }
        guard let streamDescription = CMAudioFormatDescriptionGetStreamBasicDescription(description),
              let format = AVAudioFormat(streamDescription: streamDescription) else { throw CaptureError.badAudio }
        guard sample.numSamples > 0,
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(sample.numSamples))
        else { throw CaptureError.badAudio }
        buffer.frameLength = buffer.frameCapacity
        guard CMSampleBufferCopyPCMDataIntoAudioBufferList(sample, at: 0,
                frameCount: Int32(sample.numSamples), into: buffer.mutableAudioBufferList) == noErr
        else { throw CaptureError.badAudio }
        if writer == nil {
            writer = try AVAudioFile(forWriting: url, settings: format.settings,
                                     commonFormat: format.commonFormat, interleaved: format.isInterleaved)
            start = ProcessInfo.processInfo.systemUptime
        }
        try writer?.write(from: buffer)
        captions?.append(buffer)
    }

    func close() {
        captions?.finish()
        writer = nil
    }
}

@available(macOS 15.0, *)
func mix(_ tracks: [AudioTrack], into output: URL) async throws {
    let composition = AVMutableComposition()
    guard let first = tracks.compactMap(\.start).min() else { throw CaptureError.noAudio }
    for track in tracks {
        guard let start = track.start else { continue }
        let asset = AVURLAsset(url: track.url)
        guard let source = try await asset.loadTracks(withMediaType: .audio).first,
              let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { throw CaptureError.badAudio }
        try target.insertTimeRange(try await source.load(.timeRange), of: source,
                                   at: CMTime(seconds: start - first, preferredTimescale: 48000))
    }
    guard let export = AVAssetExportSession(asset: composition, presetName: AVAssetExportPresetAppleM4A)
    else { throw CaptureError.badAudio }
    try await export.export(to: output, as: .m4a)
    for track in tracks where track.start != nil { try files.removeItem(at: track.url) }
}

@available(macOS 15.0, *)
final class Recorder: NSObject, SCStreamOutput, SCStreamDelegate, SCRecordingOutputDelegate {
    let queue = DispatchQueue(label: "app.brainz.capture.audio")
    let folder: URL
    let microphone: AudioTrack
    let system: AudioTrack
    var video: SCRecordingOutput?
    var videoDone = false
    var failure: Error?
    var stop = false

    init(folder: URL) {
        self.folder = folder
        microphone = AudioTrack(folder.appendingPathComponent("Microphone.caf"))
        system = AudioTrack(folder.appendingPathComponent("System.caf"))
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        queue.async { self.failure = error }
    }

    func recordingOutput(_ output: SCRecordingOutput, didFailWithError error: Error) {
        queue.async { self.failure = error }
    }

    func recordingOutputDidFinishRecording(_ output: SCRecordingOutput) {
        queue.async { self.videoDone = true }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard sample.isValid, failure == nil else { return }
        do {
            if type == .microphone { try microphone.append(sample) }
            if type == .audio { try system.append(sample) }
        } catch { failure = error }
    }

    @MainActor @objc func stopRecording() { stop = true }

    @MainActor func record(_ entry: Entry, root: URL, managed: Bool) async throws -> Bool {
        let meeting = entry.kind == .meeting
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.activate(ignoringOtherApps: true)
        let confirm = NSAlert()
        confirm.messageText = meeting ? "Record meeting audio?" : "Record your main display?"
        confirm.informativeText = meeting
            ? "Brainz saves your microphone and all Mac audio locally. Make sure everyone agrees. Stop from the menu bar or avatar."
            : "Brainz saves the entire main display and all Mac audio locally. The microphone stays off. Stop from the menu bar or avatar."
        confirm.addButton(withTitle: "Start recording")
        confirm.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        if meeting {
            confirm.showsSuppressionButton = true
            confirm.suppressionButton?.title = "Transcribe on this Mac when available"
            confirm.suppressionButton?.state = .on
        }
        guard confirm.runModal() == .alertFirstButtonReturn else { return false }
        if meeting {
            guard await AVCaptureDevice.requestAccess(for: .audio) else { throw CaptureError.permissionDenied }
            if confirm.suppressionButton?.state == .on {
                let allowed = await withCheckedContinuation { continuation in
                    SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0 == .authorized) }
                }
                if allowed {
                    microphone.captions = Captions("Me", folder: folder, queue: queue)
                    system.captions = Captions("Call", folder: folder, queue: queue)
                }
            }
        }
        let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        guard let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) else {
            throw CaptureError.noDisplay
        }
        let filter = SCContentFilter(display: display, excludingWindows: [])
        let config = SCStreamConfiguration()
        config.capturesAudio = true
        config.captureMicrophone = meeting
        config.sampleRate = 48000
        config.channelCount = 2
        config.excludesCurrentProcessAudio = true
        config.showsCursor = !meeting
        if meeting {
            // No screen output is registered for a meeting.
            config.width = 16
            config.height = 16
            config.minimumFrameInterval = CMTime(value: 1, timescale: 1)
        } else {
            let scale = min(1.0, 3840 / Double(display.width), 2160 / Double(display.height))
            config.width = Int(Double(display.width) * scale) / 2 * 2
            config.height = Int(Double(display.height) * scale) / 2 * 2
            config.minimumFrameInterval = CMTime(value: 1, timescale: 30)
        }
        let stream = SCStream(filter: filter, configuration: config, delegate: self)
        let output = folder.appendingPathComponent(entry.kind.file)
        if meeting {
            try stream.addStreamOutput(self, type: .audio, sampleHandlerQueue: queue)
            try stream.addStreamOutput(self, type: .microphone, sampleHandlerQueue: queue)
        } else {
            let settings = SCRecordingOutputConfiguration()
            settings.outputURL = output
            settings.outputFileType = .mp4
            settings.videoCodecType = .h264
            let recording = SCRecordingOutput(configuration: settings, delegate: self)
            video = recording
            try stream.addRecordingOutput(recording)
        }
        let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        status.button?.title = "● Brainz · Stop"
        status.button?.target = self
        status.button?.action = #selector(stopRecording)
        defer { NSStatusBar.system.removeStatusItem(status) }
        let live = root.appendingPathComponent("active.json")
        let signal = folder.appendingPathComponent("stop")
        try await stream.startCapture()
        defer {
            try? files.removeItem(at: live)
            try? files.removeItem(at: folder.appendingPathComponent("Question.txt"))
        }
        do {
            try JSONEncoder().encode(entry).write(to: live, options: .atomic)
            while !stop && !files.fileExists(atPath: signal.path) && !(managed && getppid() == 1) {
                if queue.sync(execute: { failure != nil || videoDone }) { break }
                try await Task.sleep(for: .milliseconds(250))
            }
        } catch {
            try? await stream.stopCapture()
            throw error
        }
        status.button?.title = "Brainz · Saving…"

        try await stream.stopCapture()
        if meeting {
            queue.sync { microphone.close(); system.close() }
            try await mix([microphone, system], into: output)
        } else {
            for _ in 0..<150 {
                if queue.sync(execute: { videoDone || failure != nil }) { break }
                try await Task.sleep(for: .milliseconds(100))
            }
            guard queue.sync(execute: { videoDone }) else { throw CaptureError.recordingFailed }
        }
        if let error = queue.sync(execute: { failure }) { throw error }
        return true
    }
}

#if !CAPTURE_TEST
@main
#endif
struct BrainzCapture {
    @MainActor static func main() {
        umask(0o077)
        let recording = CommandLine.arguments.dropFirst().filter { $0 != "--managed" }.last
        let hasMenu = recording == "video" || recording == "meeting"
        if hasMenu {
            let app = NSApplication.shared
            app.setActivationPolicy(.accessory)
            Task { @MainActor in await execute() }
            app.run()
        } else {
            Task { @MainActor in await execute() }
            dispatchMain()
        }
    }

    @MainActor static func execute() async {

        do {
            try await run()
            exit(0)
        } catch {
            let message = (error as? CaptureError)?.rawValue ?? "captureFailed"
            FileHandle.standardError.write(Data("\(message)\n".utf8))
            exit(1)
        }
    }

    @MainActor static func run() async throws {
        var args = Array(CommandLine.arguments.dropFirst())
        let managed = args.last == "--managed"
        if managed { args.removeLast() }
        let scope: String
        if args.first == "--workspace", args.count >= 3 {
            let workspace = URL(fileURLWithPath: args[1]).standardizedFileURL.resolvingSymlinksInPath()
            guard try workspace.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else {
                throw CaptureError.invalidWorkspace
            }
            scope = SHA256.hash(data: Data(workspace.path.utf8)).map { String(format: "%02x", $0) }.joined()
            args.removeFirst(2)
        } else {
            scope = "local"
        }
        let root = library.appendingPathComponent(scope)
        try privateFolder(library)
        try privateFolder(root)
        guard let command = args.first else { throw CaptureError.invalidCommand }
        switch command {
        case "list":
            try emit(try entries(root).prefix(50).map { $0.dictionary(in: root) })
        case "read":
            guard args.count == 2, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            try emit(try readCapture(root, id))
        case "status": try emit(try recordingStatus(root, stop: nil))
        case "stop":
            guard args.count == 2, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            try emit(try recordingStatus(root, stop: id))
        case "mcp":
            guard scope != "local" else { throw CaptureError.invalidWorkspace }
            try CaptureServer(workspace: CommandLine.arguments[2], root: root).serve()
        default:
            guard args.count == 1, let kind = Kind(rawValue: command) else { throw CaptureError.invalidCommand }
            let lock = open(library.appendingPathComponent("recording.lock").path, O_RDWR | O_CREAT | O_NOFOLLOW, 0o600)
            guard lock >= 0 else { throw CaptureError.recordingBusy }
            defer { close(lock) }
            if kind != .screenshot && flock(lock, LOCK_EX | LOCK_NB) != 0 { throw CaptureError.recordingBusy }
            let entry = Entry(id: UUID(), kind: kind, captured: formatter.string(from: Date()))
            let folder = root.appendingPathComponent(entry.id.uuidString)
            try privateFolder(folder)
            let saved: Bool
            if kind == .screenshot {
                saved = try screenshot(folder.appendingPathComponent(kind.file))
            } else if #available(macOS 15.0, *) {
                saved = try await Recorder(folder: folder).record(entry, root: root, managed: managed)
            } else { throw CaptureError.unsupportedMac }
            if saved {
                try JSONEncoder().encode(entry).write(to: folder.appendingPathComponent("capture.json"), options: .atomic)
                try emit(entry.dictionary(in: root))
            } else {
                try files.removeItem(at: folder)
                try emit(["status":"cancelled"])
            }
        }
    }
}

// The transport never accepts a path from the model. Its workspace is fixed at launch.
struct CaptureServer {
    let workspace: String
    let root: URL

    static let tools = [
        ("capture_list", "List up to 50 recent captures for this Brain."),
        ("capture_read", "Get a capture's file path and local OCR or transcript by ID."),
        ("capture_status", "Check for an active recording in this Brain."),
        ("capture_screenshot", "Ask the user to select a region or window on their Mac."),
        ("capture_video", "Ask the user to record the main display with Mac audio."),
        ("capture_meeting", "Ask the user to record Mac audio and microphone, with optional on-device transcription."),
        ("capture_stop", "Stop and save the specified active recording. Use only when requested.")
    ]

    func call(_ name: String, _ arguments: [String: Any]) throws -> Any {
        let id = (arguments["id"] as? String).flatMap(UUID.init(uuidString:))
        let needsID = name == "capture_read" || name == "capture_stop"
        guard arguments.count == (needsID ? 1 : 0), !needsID || id != nil else {
            throw CaptureError.invalidCommand
        }
        switch name {
        case "capture_list":
            return try entries(root).prefix(50).map { $0.dictionary(in: root) }
        case "capture_read":
            guard let id else { throw CaptureError.invalidCommand }
            return try readCapture(root, id)
        case "capture_status":
            return try recordingStatus(root, stop: nil)
        case "capture_stop":
            guard let id else { throw CaptureError.invalidCommand }
            return try recordingStatus(root, stop: id)
        case "capture_screenshot", "capture_video", "capture_meeting":
            let process = Process()
            process.executableURL = Bundle.main.executableURL
            process.arguments = ["--workspace", workspace, String(name.dropFirst("capture_".count))]
            process.standardInput = FileHandle.nullDevice
            process.standardOutput = FileHandle.nullDevice
            process.standardError = FileHandle.nullDevice
            try process.run()
            return ["status": "requested", "message": "Wait for the user. Check capture_status or capture_list to verify."]
        default: throw CaptureError.invalidCommand
        }
    }

    func serve() throws {
        while let line = readLine() {
            guard let message = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any],
                  let id = message["id"], let method = message["method"] as? String else { continue }
            let params = message["params"] as? [String: Any] ?? [:]
            var response: [String: Any] = ["jsonrpc":"2.0", "id":id]
            switch method {
            case "initialize":
                response["result"] = ["protocolVersion":"2025-06-18", "capabilities":["tools":[:]],
                                      "serverInfo":["name":"brainz-capture", "version":"1.0"]]
            case "ping": response["result"] = [String: Any]()
            case "tools/list":
                response["result"] = ["tools": Self.tools.map { name, description -> [String:Any] in
                    let required = name == "capture_read" || name == "capture_stop"
                    let properties: [String:Any] = required ? ["id":["type":"string","format":"uuid"]] : [:]
                    return ["name":name, "description":description,
                            "annotations":["readOnlyHint":["capture_list","capture_read","capture_status"].contains(name)],
                            "inputSchema":["type":"object","additionalProperties":false,"properties":properties,
                                           "required":required ? ["id"] : []]]
                }]
            case "tools/call":
                do {
                    guard let name = params["name"] as? String else { throw CaptureError.invalidCommand }
                    let value = try call(name, params["arguments"] as? [String:Any] ?? [:])
                    let data = try JSONSerialization.data(withJSONObject: value)
                    response["result"] = ["content":[["type":"text","text":String(decoding:data, as: UTF8.self)]]]
                } catch {
                    response["result"] = ["isError":true, "content":[["type":"text","text":"Capture unavailable or invalid request."]]]
                }
            default: response["error"] = ["code":-32601,"message":"Unknown method"]
            }
            try emit(response)
        }
    }
}

func readCapture(_ root: URL, _ id: UUID) throws -> [String:String] {
    var info = try load(root, id).dictionary(in: root)
    let note = root.appendingPathComponent(id.uuidString).appendingPathComponent("Text.md")
    if regular(note) {
        info["content"] = try String(contentsOf: note, encoding: .utf8)
    }
    return info
}

func recordingStatus(_ root: URL, stop: UUID?) throws -> [String:String] {
    let active = root.appendingPathComponent("active.json")
    guard regular(active) else { return ["status":"idle"] }
    let lock = open(library.appendingPathComponent("recording.lock").path, O_RDONLY | O_NOFOLLOW)
    guard lock >= 0 else { return ["status":"idle"] }
    defer { close(lock) }
    guard flock(lock, LOCK_SH | LOCK_NB) != 0, errno == EWOULDBLOCK else { return ["status":"idle"] }
    let entry = try JSONDecoder().decode(Entry.self, from: Data(contentsOf: active))
    if let stop {
        guard stop == entry.id else { throw CaptureError.invalidCommand }
        let folder = root.appendingPathComponent(entry.id.uuidString)
        try privateFolder(folder)
        try Data().write(to: folder.appendingPathComponent("stop"), options: .atomic)
    }
    return ["status": stop == nil ? "recording" : "stopping", "id": entry.id.uuidString, "kind": entry.kind.rawValue]
}
