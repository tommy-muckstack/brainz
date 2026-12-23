import AppKit
import AVFoundation
import CryptoKit
import ScreenCaptureKit
import Speech
import Vision
import SwiftUI

// Use the property wrapper on Command Line Tools without the State macro.
typealias CaptureState<Value> = SwiftUI.State<Value>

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

// Only the desktop recorder opts into this pipe. Interim speech stays out of
// capture metadata, MCP replies, and the saved transcript.
private func streamCaptions(_ snapshot: MeetingSnapshot, session: UUID, speakers: SpeakerLabels) throws {
    func fields(_ line: MeetingLine) -> [String: String] {
        ["speaker": line.speaker, "time": line.time, "text": String(line.text.suffix(1024))]
    }
    let recent = snapshot.lines.suffix(24)
    var frame: [String: Any] = ["session": session.uuidString, "start": recent.startIndex,
                                "speakers": try JSONSerialization.jsonObject(with: JSONEncoder().encode(speakers.displayed)),
                                "lines": recent.map(fields), "partials": snapshot.partials.map(fields)]
    frame["first_remote"] = snapshot.lines.first { $0.speaker == "Call" }?.time
    try emit(frame)
}

struct Entry: Codable {
    let id: UUID
    let kind: Kind
    let captured: String
    var liveCaptions: Bool?
    var durationSeconds: Int?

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

@MainActor func screenshot(_ url: URL, extractText: Bool = true, deferOCR: Bool = false) async throws -> Bool {
    guard let image = try await FrozenScreenshot.select() else { return false }
    try image.write(to: url, options: .atomic)
    if !extractText { return true }
    // A screenshot is ready to paste straight away, before text recognition.
    NSPasteboard.general.clearContents()
    NSPasteboard.general.setData(image, forType: .png)
    if !deferOCR {
        try await Task.detached(priority: .utility) {
            try OCRStore.recognize(url, image: image, registered: false)
        }.value
    }
    return true
}

protocol LiveCaptions: AnyObject {
    var partial: MeetingLine? { get }
    func append(_ buffer: AVAudioPCMBuffer)
    func finish()
}

/// Writes a spoken question for the app's live hints.
func offerQuestion(_ text: String, speaker: String, log: MeetingLog, folder: URL, final: Bool) {
    guard let question = log.signals.next(text, speaker: speaker, now: Date(), final: final) else { return }
    do {
        try Data(question.utf8).write(to: folder.appendingPathComponent("Question.txt"), options: .atomic)
    } catch {
        FileHandle.standardError.write(Data("Live hints unavailable.\n".utf8))
    }
}

/// Adds a finished caption line to the log and the transcript file.
func appendCaption(_ line: MeetingLine, log: MeetingLog, folder: URL) {
    log.lines.append(line)
    let url = folder.appendingPathComponent("Text.md")
    do {
        if !files.fileExists(atPath: url.path) {
            try Data("# Meeting transcript\n\n".utf8).write(to: url, options: .withoutOverwriting)
        }
        let handle = try FileHandle(forWritingTo: url)
        try handle.seekToEnd()
        try handle.write(contentsOf: Data("**\(line.speaker) · \(line.time)**  \(line.text)\n\n".utf8))
        try handle.close()
    } catch {
        log.warning = "Could not save captions."
        FileHandle.standardError.write(Data("Could not save captions.\n".utf8))
    }
}

// The older recognizer, for Macs before macOS 26. Never falls back to network dictation.
final class Captions: LiveCaptions {
    private let speaker: String
    private let folder: URL
    private let recognizer: SFSpeechRecognizer
    private var task: SFSpeechRecognitionTask?
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var started = Date.distantPast
    private var latest = ""
    private let log: MeetingLog
    var partial: MeetingLine? {
        latest.isEmpty ? nil : MeetingLine(speaker: speaker, time: log.time(started), text: latest)
    }
    private var generation = 0
    private let queue: DispatchQueue
    private var converter: AVAudioConverter?

    init?(_ speaker: String, folder: URL, queue: DispatchQueue, log: MeetingLog) {
        self.log = log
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
                let failed = error != nil
                let final = result?.isFinal == true
                let ended = final || failed
                self?.queue.async { [weak self] in
                    guard let self, self.generation == token else { return }
                    if let text {
                        self.log.warning = nil
                        self.latest = text
                        offerQuestion(text, speaker: self.speaker, log: self.log, folder: self.folder, final: final)
                    }
                    if failed { self.log.warning = "Captions interrupted · Retrying on this Mac" }
                    if ended { self.finish() }
                }
            }
        }
        if let request, let speech = Captions.convert(buffer, to: request.nativeAudioFormat, with: &converter) {
            request.append(speech)
        }
    }

    /// Screen capture hands over 48 kHz stereo float audio. The recognizer
    /// quietly hears nothing in that format, so downmix and resample to the
    /// format it asks for.
    static func convert(_ buffer: AVAudioPCMBuffer, to target: AVAudioFormat,
                        with converter: inout AVAudioConverter?) -> AVAudioPCMBuffer? {
        if buffer.format == target { return buffer }
        if converter?.inputFormat != buffer.format || converter?.outputFormat != target {
            converter = AVAudioConverter(from: buffer.format, to: target)
            converter?.downmix = true
        }
        guard let converter else { return nil }
        let ratio = target.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 32
        guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return nil }
        var supplied = false
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { _, state in
            if supplied {
                state.pointee = .noDataNow
                return nil
            }
            supplied = true
            state.pointee = .haveData
            return buffer
        }
        guard status != .error, error == nil, output.frameLength > 0 else { return nil }
        return output
    }

    func finish() {
        generation += 1
        request?.endAudio()
        task?.cancel()
        request = nil
        task = nil
        defer { started = .distantPast }
        guard let partial else { return }
        defer { latest = "" }
        appendCaption(partial, log: log, folder: folder)
    }
}

@available(macOS 15.0, *)
final class AudioTrack {
    let url: URL
    var writer: AVAudioFile?
    var start: Double?
    var captions: (any LiveCaptions)?
    /// While paused, silence is written so the timeline stays intact.
    var silenced = false
    private(set) var level: Float = 0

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
        try append(pcm: buffer)
    }

    func append(pcm buffer: AVAudioPCMBuffer) throws {
        let format = buffer.format
        if writer == nil {
            writer = try AVAudioFile(forWriting: url, settings: format.settings,
                                     commonFormat: format.commonFormat, interleaved: format.isInterleaved)
            start = ProcessInfo.processInfo.systemUptime
        }
        if silenced, let channels = buffer.floatChannelData {
            for channel in 0..<Int(format.channelCount) {
                for frame in 0..<Int(buffer.frameLength) { channels[channel][frame] = 0 }
            }
        } else if silenced, let channels = buffer.int16ChannelData {
            for channel in 0..<Int(format.channelCount) {
                for frame in 0..<Int(buffer.frameLength) { channels[channel][frame] = 0 }
            }
        }
        level = silenced ? 0 : audioLevel(buffer)
        try writer?.write(from: buffer)
        if !silenced { captions?.append(buffer) }
    }

    func close() {
        captions?.finish()
        writer = nil
    }
}

@available(macOS 15.0, *)
func mix(_ tracks: [AudioTrack], into output: URL, keepTracks: Bool = false) async throws {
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
    if keepTracks { return }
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
    /// Host-clock time of the first recorded frame.
    var videoStarted: Double?
    var failure: Error?
    var stop = false
    /// Host-clock ranges to replace with silence when saving.
    var cuts = [(Double, Double)]()
    private(set) var durationSeconds: Int?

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

    func recordingOutputDidStartRecording(_ output: SCRecordingOutput) {
        let now = hostSeconds()
        queue.async { if self.videoStarted == nil { self.videoStarted = now } }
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

    @MainActor func record(_ entry: Entry, root: URL, managed: Bool, brain: URL?, workspace: URL?) async throws -> Bool {
        let meeting = entry.kind == .meeting
        let phoneCall = meeting && ProcessInfo.processInfo.environment["BRAINZ_MEETING_TITLE"] == "Phone call"
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        app.activate(ignoringOtherApps: true)
        if !meeting { return try await recordVideo(entry, root: root, managed: managed, workspace: workspace) }
        // Asked once. Later recordings reuse the answers so the button just records.
        let defaults = UserDefaults.standard
        let destination = brain.flatMap(BrainDestination.init)
        let firstRecording = !defaults.bool(forKey: "BrainzMeeting.agreed")
        if firstRecording || (destination != nil && !defaults.bool(forKey: "BrainzMeeting.sharingNotice")) {
            let confirm = NSAlert()
            confirm.messageText = "Record calls and meetings with Brainz?"
            confirm.informativeText = "Brainz saves your microphone and Mac audio on this Mac. Meeting recordings can also save screenshots when your screen changes; phone call recordings do not. Make sure everyone agrees. Stop from the recording window, the menu bar or the avatar.\n\nFor paired calls and meetings, notes and transcripts are shared with the Brain on stop by default. Anyone with repository access can read them. Uncheck Share in the recorder to keep a recording local. Screenshots stay local unless enabled under Shots."
            if let destination {
                confirm.informativeText += "\n\nThis recording will share with \(destination.root.lastPathComponent)."
            }
            confirm.addButton(withTitle: "Start recording")
            confirm.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
            confirm.showsSuppressionButton = true
            confirm.suppressionButton?.title = "Transcribe on this Mac"
            confirm.suppressionButton?.state = (defaults.object(forKey: "BrainzMeeting.transcribe") as? Bool ?? true) ? .on : .off
            guard confirm.runModal() == .alertFirstButtonReturn else { return false }
            if destination != nil { defaults.set(true, forKey: "BrainzMeeting.sharingNotice") }
            defaults.set(true, forKey: "BrainzMeeting.agreed")
            defaults.set(confirm.suppressionButton?.state == .on, forKey: "BrainzMeeting.transcribe")
        }
        let wantsTranscript = defaults.object(forKey: "BrainzMeeting.transcribe") as? Bool ?? true
        let log = MeetingLog()
        log.corrections = TranscriptText.corrections
        var captionStatus = "Transcription off · Audio only"
        var transcribe = false
        if meeting {
            guard await AVCaptureDevice.requestAccess(for: .audio) else { throw CaptureError.permissionDenied }
            if wantsTranscript, #available(macOS 26.0, *) {
                transcribe = true
                microphone.captions = StreamingCaptions("Me", folder: folder, queue: queue, log: log)
                system.captions = StreamingCaptions("Call", folder: folder, queue: queue, log: log)
                captionStatus = ""
            } else if wantsTranscript {
                let allowed = await withCheckedContinuation { continuation in
                    SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0 == .authorized) }
                }
                captionStatus = "Local transcription unavailable · Audio only"
                if allowed {
                    microphone.captions = Captions("Me", folder: folder, queue: queue, log: log)
                    system.captions = Captions("Call", folder: folder, queue: queue, log: log)
                    if microphone.captions != nil && system.captions != nil { captionStatus = "" }
                }
            }
        }
        // Without Screen Recording, macOS gives no call audio. Record the
        // microphone on its own rather than nothing.
        let micOnly = meeting && !CGPreflightScreenCaptureAccess()
        var stream: SCStream?
        var engine: AVAudioEngine?
        var shotSource: (SCContentFilter, SCStreamConfiguration)?
        let output = folder.appendingPathComponent(entry.kind.file)
        if micOnly {
            let input = AVAudioEngine()
            let node = input.inputNode
            node.installTap(onBus: 0, bufferSize: 4096, format: node.outputFormat(forBus: 0)) { [weak self] buffer, _ in
                guard let self else { return }
                self.queue.sync {
                    guard self.failure == nil else { return }
                    do { try self.microphone.append(pcm: buffer) } catch { self.failure = error }
                }
            }
            engine = input
        } else {
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            guard let display = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) else {
                throw CaptureError.noDisplay
            }
            let filter = SCContentFilter(display: display, excludingWindows: [])
            let config = SCStreamConfiguration()
            config.capturesAudio = true
            config.captureMicrophone = true
            config.sampleRate = 48000
            config.channelCount = 2
            config.excludesCurrentProcessAudio = true
            config.showsCursor = false
            // No screen output is registered for a meeting.
            config.width = 16
            config.height = 16
            config.minimumFrameInterval = CMTime(value: 1, timescale: 1)
            let capture = SCStream(filter: filter, configuration: config, delegate: self)
            try capture.addStreamOutput(self, type: .audio, sampleHandlerQueue: queue)
            try capture.addStreamOutput(self, type: .microphone, sampleHandlerQueue: queue)
            stream = capture
            // Screenshots leave out Brainz's own windows, such as the meeting panel.
            let own = content.applications.filter {
                $0.processID == getpid() || $0.bundleIdentifier == "app.brainz.desktop"
            }
            let shotFilter = SCContentFilter(display: display, excludingApplications: own, exceptingWindows: [])
            let shots = SCStreamConfiguration()
            shots.width = Int((shotFilter.contentRect.width * CGFloat(shotFilter.pointPixelScale)).rounded())
            shots.height = Int((shotFilter.contentRect.height * CGFloat(shotFilter.pointPixelScale)).rounded())
            shots.captureResolution = .best
            shots.showsCursor = false
            shotSource = (shotFilter, shots)
        }
        let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        status.button?.title = "● Brainz · Stop"
        status.button?.target = self
        status.button?.action = #selector(stopRecording)
        defer { NSStatusBar.system.removeStatusItem(status) }
        let live = root.appendingPathComponent("active.json")
        let signal = folder.appendingPathComponent("stop")
        if let stream { try await stream.startCapture() }
        if let engine { try engine.start() }
        let widgetStatus = micOnly
            ? "Your mic only · Turn on Screen Recording for call audio"
            : captionStatus
        let widget = meeting ? MeetingWidget(folder: folder, started: Date(), status: widgetStatus,
                                             brainName: destination?.root.lastPathComponent,
                                             stop: { [weak self] in self?.stopRecording() }) : nil
        if let title = ProcessInfo.processInfo.environment["BRAINZ_MEETING_TITLE"] {
            widget?.title = String(title.prefix(120))
        }
        let scheduledEnd = ProcessInfo.processInfo.environment["BRAINZ_MEETING_END"]
            .flatMap(TimeInterval.init).map { Date(timeIntervalSince1970: $0) }
        var watch = RecordingWatch()
        if let widget {
            widget.micOnly = micOnly
            widget.togglePause = { [weak self, weak widget] in
                guard let self, let widget, !widget.saving else { return }
                widget.paused.toggle()
                let paused = widget.paused
                self.queue.sync {
                    self.microphone.silenced = paused
                    self.system.silenced = paused
                }
            }
            widget.dropRecent = { [weak self, weak widget] in
                guard let self, let widget, !widget.saving else { return }
                let now = ProcessInfo.processInfo.systemUptime
                let cutoff = Int(Date().timeIntervalSince(log.started)) - 300
                self.queue.sync {
                    self.cuts.append((now - 300, now))
                    log.lines.removeAll { (TranscriptText.seconds($0.time) ?? 0) >= cutoff }
                }
                widget.snapshot = MeetingSnapshot(lines: self.queue.sync { log.lines })
                widget.dropped = true
            }
            widget.keepRecording = { [weak widget] in
                watch.keep()
                widget?.autoStop = nil
            }
        }
        widget?.show()
        let autoShots: Task<Void, Never>? = (meeting && !phoneCall && shotSource != nil && widget != nil) ? Task { @MainActor in
            guard let (filter, config) = shotSource, let widget else { return }
            await MeetingShots.watch(filter: filter, config: config, folder: folder, widget: widget)
        } : nil
        defer { autoShots?.cancel() }
        defer {
            widget?.close()
            try? files.removeItem(at: live)
            try? files.removeItem(at: folder.appendingPathComponent("Question.txt"))
        }
        do {
            let began = Date()
            var status = Entry(id: entry.id, kind: entry.kind, captured: formatter.string(from: began))
            let streamToBrief = managed && ProcessInfo.processInfo.environment["BRAINZ_BRIEF_CAPTIONS"] == "1"
            let notices = Task { @MainActor in
                if streamToBrief, let widget {
                    await widget.receiveNotices(from: .standardInput, session: entry.id)
                }
            }
            defer {
                notices.cancel()
                widget?.notice = nil
            }
            status.liveCaptions = meeting && captionStatus.isEmpty
            try JSONEncoder().encode(status).write(to: live, options: .atomic)
            var sentSpeakers = SpeakerLabels()
            var tick = 0
            while !stop && !files.fileExists(atPath: signal.path) && !(managed && getppid() == 1) {
                if queue.sync(execute: { failure != nil || videoDone }) { break }
                if let widget {
                    let elapsed = log.time(log.started.addingTimeInterval(Date().timeIntervalSince(widget.started)))
                    if widget.elapsed != elapsed { widget.elapsed = elapsed }
                    widget.updateDeadline(end: scheduledEnd, now: Date())
                    // Every tick, so words stream in rather than arriving once a second.
                    let snapshot = queue.sync {
                        MeetingSnapshot(lines: log.lines,
                                        partials: [microphone.captions?.partial, system.captions?.partial].compactMap { $0 },
                                        warning: log.warning)
                    }
                    let listening = captionStatus.isEmpty && snapshot.warning == nil
                    if widget.snapshot != snapshot || sentSpeakers != widget.speakers {
                        if !widget.speakers.turns.isEmpty { widget.speakers.closeTurns(snapshot.lines) }
                        sentSpeakers = widget.speakers
                        widget.snapshot = snapshot
                        if streamToBrief && (listening || status.liveCaptions == true) {
                            try? streamCaptions(listening ? snapshot : MeetingSnapshot(), session: entry.id, speakers: sentSpeakers)
                        }
                    }
                    if status.liveCaptions != listening {
                        status.liveCaptions = listening
                        try? JSONEncoder().encode(status).write(to: live, options: .atomic)
                    }
                    let (mic, call) = queue.sync { (microphone.level, system.level) }
                    if abs(widget.micLevel - mic) > 0.03 { widget.micLevel = mic }
                    if abs(widget.callLevel - call) > 0.03 { widget.callLevel = call }
                    tick += 1
                    // Every 3 seconds: who's on the mic, sound problems and the auto stop.
                    if tick % 12 == 0 {
                        let apps = MicrophoneUsers.bundles()
                        let check = watch.soundCheck(mic: mic, call: call, micOnly: micOnly, paused: widget.paused,
                                                     muted: MicrophoneUsers.inputMuted())
                        if widget.check != check { widget.check = check }
                        let reason = watch.reasonToStop(callApps: apps, mic: mic, call: call, paused: widget.paused)
                        if let reason {
                            if let stop = widget.autoStop {
                                if stop.seconds <= 3 { self.stop = true }
                                else { widget.autoStop = (stop.seconds - 3, stop.reason) }
                            } else {
                                widget.autoStop = (RecordingWatch.countdown, reason)
                            }
                        } else if widget.autoStop != nil {
                            // The call came back or someone spoke.
                            widget.autoStop = nil
                        }
                    }
                }
                try await Task.sleep(for: .milliseconds(250))
            }
            if meeting {
                durationSeconds = max(0, Int(Date().timeIntervalSince(began)))
                status.durationSeconds = durationSeconds
                try? JSONEncoder().encode(status).write(to: live, options: .atomic)
            }
        } catch {
            try? await stream?.stopCapture()
            engine?.inputNode.removeTap(onBus: 0)
            engine?.stop()
            throw error
        }
        status.button?.title = "Brainz · Saving…"

        autoShots?.cancel()
        widget?.beginSaving()
        try await stream?.stopCapture()
        if let engine {
            engine.inputNode.removeTap(onBus: 0)
            engine.stop()
        }
        if meeting {
            queue.sync { microphone.close(); system.close() }
            let cuts = queue.sync { self.cuts }
            for track in [microphone, system] {
                guard let start = track.start else { continue }
                do { try silence(track.url, trackStart: start, cuts: cuts) }
                catch { FileHandle.standardError.write(Data("Could not remove part of the recording.\n".utf8)) }
            }
            await autoShots?.value
            // The full-call pass takes about as long as the call on slow Macs, so it
            // never holds up Stop. Notes and live captions are saved now; a
            // detached job swaps in the full transcript later (as My Man does).
            let now = ProcessInfo.processInfo.systemUptime
            let sources: [CallTranscript.Source] = !(transcribe && CallTranscript.available) ? [] :
                [("Me", microphone), ("Call", system)].compactMap { speaker, track in
                    guard let start = track.start, regular(track.url) else { return nil }
                    let began = Date(timeIntervalSinceNow: start - now)
                    return CallTranscript.Source(speaker: speaker, file: track.url.lastPathComponent,
                                                 offset: began.timeIntervalSince(log.started))
                }
            widget?.snapshot = MeetingSnapshot(lines: queue.sync { log.lines })
            if let widget { widget.speakers.closeTurns(widget.snapshot.lines) }
            async let mixed: Void = mix([microphone, system], into: output, keepTracks: !sources.isEmpty)
            try await widget?.finish()
            try await mixed
            var saved: BrainDestination.Rendered?
            if let widget, widget.publishMeeting, let destination {
                do {
                    saved = try destination.saveRendered(entry: entry, title: widget.title,
                                                         notes: widget.note, lines: widget.snapshot.lines.map(widget.speakers.apply),
                                                         shots: widget.sharedShots)
                    if let name = saved?.name {
                        try Data(name.utf8).write(to: folder.appendingPathComponent("BrainNote.txt"), options: .atomic)
                    }
                } catch {
                    let warning = NSAlert()
                    warning.messageText = "Saved locally. Check your Brain folder."
                    warning.informativeText = "Couldn’t finish linking this meeting in your Brain. Your recording and notes are still on this Mac."
                    warning.addButton(withTitle: "OK")
                    warning.addButton(withTitle: "Show files")
                    if warning.runModal() == .alertSecondButtonReturn { NSWorkspace.shared.open(folder) }
                }
            }
            if let widget, !sources.isEmpty {
                var job = PendingTranscript(entry: entry, sources: sources, title: widget.title, notes: widget.note,
                                            preamble: widget.preamble, saveToBrain: widget.publishMeeting, saved: saved,
                                            guests: BrainDestination.guests)
                do {
                    job.liveWords = TranscriptText.counts(widget.snapshot.lines)
                    job.speakers = widget.speakers
                    job.corrections = TranscriptText.corrections
                    try job.store(in: folder)
                    TranscriptJob.launch(entry.id, workspace: workspace)
                } catch {
                    FileHandle.standardError.write(Data("Could not queue the transcript.\n".utf8))
                }
            }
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

/// What macOS allows Brainz to use, for the app's permissions checklist:
/// "on", "off" (denied: only System Settings can change it) or "ask" (never
/// asked, so a request shows the system prompt).
enum Permissions {
    static func media(_ type: AVMediaType) -> String {
        switch AVCaptureDevice.authorizationStatus(for: type) {
        case .authorized: return "on"
        case .notDetermined: return "ask"
        default: return "off"
        }
    }

    static func speech() -> String {
        switch SFSpeechRecognizer.authorizationStatus() {
        case .authorized: return "on"
        case .notDetermined: return "ask"
        default: return "off"
        }
    }

    static func status() -> [String: String] {
        ["screen": CGPreflightScreenCaptureAccess() ? "on" : "off",
         "microphone": media(.audio), "camera": media(.video), "speech": speech()]
    }

    /// Shows the system prompt when macOS still allows one, then reports.
    static func request(_ name: String) async -> [String: String] {
        switch name {
        case "screen": _ = CGRequestScreenCaptureAccess()
        case "microphone": _ = await AVCaptureDevice.requestAccess(for: .audio)
        case "camera": _ = await AVCaptureDevice.requestAccess(for: .video)
        case "speech":
            _ = await withCheckedContinuation { continuation in
                SFSpeechRecognizer.requestAuthorization { continuation.resume(returning: $0) }
            }
        default: break
        }
        return status()
    }
}

#if !CAPTURE_TEST
@main
#endif
struct BrainzCapture {
    @MainActor static func main() {
        umask(0o077)
        #if !CAPTURE_TEST
        let arguments = Array(CommandLine.arguments.dropFirst())
        if arguments == ["present"] { runPresentation(); return }
        if arguments == ["jira-settings"] {
            NSApplication.shared.setActivationPolicy(.accessory)
            JiraAccount.configure()
            return
        }
        if arguments.count == 2, arguments[0] == "edit" {
            openEditor(URL(fileURLWithPath: arguments[1]))
            return
        }
        if arguments.count == 2, arguments[0] == "pin" {
            PinnedShot.open(URL(fileURLWithPath: arguments[1]))
            return
        }
        if arguments.count == 2, arguments[0] == "edit-video" {
            if #available(macOS 15.0, *) { VideoEditor.open(URL(fileURLWithPath: arguments[1])) }
            return
        }
        #endif
        let recording = CommandLine.arguments.dropFirst().filter { $0 != "--managed" }.last
        let hasMenu = recording == "library" || recording == "screenshot" || recording == "demo" || recording == "evidence" || recording == "video" || recording == "meeting"
        if hasMenu {
            let app = NSApplication.shared
            app.setActivationPolicy(.accessory)
            if recording == "demo" {
                BrainzDemo.start()
            } else {
                Task { @MainActor in await execute() }
            }
            app.run()
        } else {
            Task { @MainActor in await execute() }
            dispatchMain()
        }
    }

    #if !CAPTURE_TEST
    /// The screenshot editor, in its own window until it closes.
    @MainActor static func openEditor(_ file: URL) {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        guard let image = NSImage(contentsOf: file) else {
            FileHandle.standardError.write(Data("unreadableImage\n".utf8))
            exit(1)
        }
        let editor = EditorWindowController()
        editor.onClosed = { exit(0) }
        editor.open(image: image, fileURL: file)
        // Done or Cancel hide the window; its close button closes it.
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { note in
            if (note.object as? NSWindow)?.representedURL == file { exit(0) }
        }
        withExtendedLifetime(editor) { app.run() }
    }

    #endif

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
        var brain: URL?
        var workspace: URL?
        let scope: String
        if args.first == "--workspace", args.count >= 3 {
            let resolved = URL(fileURLWithPath: args[1]).standardizedFileURL.resolvingSymlinksInPath()
            guard try resolved.resourceValues(forKeys: [.isDirectoryKey]).isDirectory == true else {
                throw CaptureError.invalidWorkspace
            }
            if managed { brain = resolved }
            workspace = resolved
            scope = SHA256.hash(data: Data(resolved.path.utf8)).map { String(format: "%02x", $0) }.joined()
            args.removeFirst(2)
        } else {
            scope = "local"
        }
        let root = library.appendingPathComponent(scope)
        try privateFolder(library)
        try privateFolder(root)
        guard let command = args.first else { throw CaptureError.invalidCommand }
        switch command {
        case "library":
            await CaptureLibrary.open(root: root, name: workspace?.lastPathComponent ?? "On this Mac")
        case "ocr-shot":
            guard args.count == 2 else { throw CaptureError.invalidCommand }
            let file = URL(fileURLWithPath: args[1])
            guard OCRStore.isCapture(file) else { throw CaptureError.missingCapture }
            try await Task.detached(priority: .utility) {
                try OCRStore.recognize(file, image: Data(contentsOf: file), registered: true)
            }.value
        case "list":
            try emit(try entries(root).prefix(50).map { $0.dictionary(in: root) })
        case "read":
            guard args.count == 2, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            try emit(try readCapture(root, id))
        case "permissions": try emit(Permissions.status())
        case "request":
            guard args.count == 2 else { throw CaptureError.invalidCommand }
            try emit(await Permissions.request(args[1]))
        case "status": try emit(try recordingStatus(root, stop: nil))
        case "stop":
            guard args.count == 2, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            try emit(try recordingStatus(root, stop: id))
        case "transcribe":
            guard args.count == 2, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            try await TranscriptJob.run(root.appendingPathComponent(id.uuidString), workspace: workspace)
        case "play-voice":
            guard args.count == 4, let id = UUID(uuidString: args[1]),
                  let start = Double(args[2]), let duration = Double(args[3]),
                  try load(root, id).kind == .meeting else { throw CaptureError.invalidCommand }
            let audio = root.appendingPathComponent(id.uuidString).appendingPathComponent(Kind.meeting.file)
            try await Task.detached {
                try VoicePreview.play(VoicePreview.read(audio, start: start, duration: duration))
            }.value
        case "name-clips":
            guard args.count == 4, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            let answer = try JSONDecoder().decode(VoiceNaming.Answer.self, from: Data(args[3].utf8))
            try VoiceNaming.answer(root.appendingPathComponent(id.uuidString), label: args[2],
                                   answer: answer, workspace: workspace)
        case "name-voice":
            // name-voice <meeting id> <Speaker N> <name>; an empty name means "not sure".
            guard args.count == 4, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            try VoiceNaming.answer(root.appendingPathComponent(id.uuidString), label: args[2], name: args[3],
                                   workspace: workspace)
        case "transcribe-video":
            guard args.count == 2, let id = UUID(uuidString: args[1]) else { throw CaptureError.invalidCommand }
            let movie = root.appendingPathComponent(id.uuidString).appendingPathComponent(Kind.video.file)
            guard regular(movie) else { throw CaptureError.missingCapture }
            try await VideoTranscript.write(for: movie)
        case "evidence-tools":
            try emit(Evidence.tools)
        case "evidence":
            guard scope != "local", let data = try FileHandle.standardInput.readToEnd(), data.count <= 32000,
                  let request = try JSONSerialization.jsonObject(with:data) as? JSONObject,
                  let name = request["name"] as? String, let args = request["arguments"] as? JSONObject else {
                throw CaptureError.invalidCommand
            }
            try emit(await Evidence.perform(root,name,args))
        case "mcp":
            guard scope != "local" else { throw CaptureError.invalidWorkspace }
            try CaptureServer(workspace: CommandLine.arguments[2], root: root).serve()
        default:
            guard args.count == 1, let kind = Kind(rawValue: command) else { throw CaptureError.invalidCommand }
            let lock = open(library.appendingPathComponent("recording.lock").path, O_RDWR | O_CREAT | O_NOFOLLOW, 0o600)
            guard lock >= 0 else { throw CaptureError.recordingBusy }
            defer { close(lock) }
            if kind != .screenshot && flock(lock, LOCK_EX | LOCK_NB) != 0 { throw CaptureError.recordingBusy }
            // Finish transcripts an earlier run left behind (quit, crash or sleep).
            if kind == .meeting { TranscriptJob.resume(root, workspace: workspace) }
            var entry = Entry(id: UUID(), kind: kind, captured: formatter.string(from: Date()))
            let folder = root.appendingPathComponent(entry.id.uuidString)
            try privateFolder(folder)
            let saved: Bool
            if kind == .screenshot {
                do {
                    saved = try await screenshot(folder.appendingPathComponent(kind.file), deferOCR: managed)
                } catch {
                    // No capture was registered. Remove the empty folder on permission failures.
                    if !regular(folder.appendingPathComponent(kind.file)) { try? files.removeItem(at: folder) }
                    throw error
                }
            } else if #available(macOS 15.0, *) {
                let recorder = Recorder(folder: folder)
                saved = try await recorder.record(entry, root: root, managed: managed,
                                                  brain: brain, workspace: workspace)
                entry.durationSeconds = recorder.durationSeconds
            } else { throw CaptureError.unsupportedMac }
            if saved {
                try JSONEncoder().encode(entry).write(to: folder.appendingPathComponent("capture.json"), options: .atomic)
                if kind == .screenshot && managed {
                    OCRStore.schedule(folder.appendingPathComponent(kind.file))
                }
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
        ("capture_video", "Ask the user to select a screen area with Mac audio and optional camera and microphone."),
        ("capture_meeting", "Ask the user to record Mac audio and microphone, with optional on-device transcription."),
        ("capture_stop", "Stop and save the specified active recording. Use only when requested.")
    ]

    func call(_ name: String, _ arguments: [String: Any]) throws -> Any {
        if Evidence.tools.contains(where: { $0["name"] as? String == name }) {
            let data = try JSONSerialization.data(withJSONObject:["name":name,"arguments":arguments])
            guard data.count <= 32000 else { throw CaptureError.invalidCommand }
            let process = Process(), input = Pipe(), output = Pipe()
            process.executableURL = Bundle.main.executableURL
            process.arguments = ["--workspace",workspace,"evidence"]
            process.standardInput = input
            process.standardOutput = output
            process.standardError = FileHandle.nullDevice
            try process.run()
            try input.fileHandleForWriting.write(contentsOf:data)
            try input.fileHandleForWriting.close()
            let response = output.fileHandleForReading.readDataToEndOfFile()
            process.waitUntilExit()
            guard process.terminationStatus == 0 else { throw CaptureError.invalidCommand }
            return try JSONSerialization.jsonObject(with:response)
        }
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
                } + Evidence.tools]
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

/// Waiting full-call transcription for one meeting, stored beside its audio
/// so it survives a quit or crash.
struct PendingTranscript: Codable {
    static let file = "Transcribe.json"
    let entry: Entry
    let sources: [CallTranscript.Source]
    let title: String
    let notes: String
    let preamble: String
    let saveToBrain: Bool
    var saved: BrainDestination.Rendered?
    var liveWords: [String: Int]?
    var speakers: SpeakerLabels?
    /// Your spellings from brainz.toml, kept for jobs that resume later.
    var corrections: [String: String]?
    var attempts = 0
    /// Who was on the invite, to name voices. Optional for jobs queued
    /// before this was saved.
    var guests: [String]?

    func store(in folder: URL) throws {
        try JSONEncoder().encode(self).write(to: folder.appendingPathComponent(Self.file), options: .atomic)
    }
}

enum VoicePreview {
    // Only hand the player the requested frames, even if playback stalls.
    static func read(_ url: URL, start: Double, duration: Double) throws -> AVAudioPCMBuffer {
        guard start.isFinite, start >= 0, duration > 0, duration <= 5 else { throw CaptureError.badAudio }
        let file = try AVAudioFile(forReading: url)
        let format = file.processingFormat
        let rate = format.sampleRate
        guard rate > 0, rate <= 384000, start * rate < Double(file.length),
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(duration * rate))
        else { throw CaptureError.badAudio }
        file.framePosition = AVAudioFramePosition(start * rate)
        try file.read(into: buffer)
        guard buffer.frameLength > 0 else { throw CaptureError.noAudio }
        return buffer
    }

    static func play(_ buffer: AVAudioPCMBuffer) throws {
        let engine = AVAudioEngine()
        let player = AVAudioPlayerNode()
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: buffer.format)
        try engine.start()
        defer { engine.stop() }
        let finished = DispatchSemaphore(value: 0)
        player.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { _ in finished.signal() }
        player.play()
        guard finished.wait(timeout: .now() + 8) == .success else { throw CaptureError.interrupted }
    }
}

/// Your answer to "Who was Speaker 2?": remembers the voice and puts the
/// name in this meeting's transcripts, here and in the Brain.
enum VoiceNaming {
    static func clean(_ name: String) -> String {
        String(name.filter { !"*\n\r[]<>`|#".contains($0) }.trimmingCharacters(in: .whitespaces).prefix(80))
    }

    private static func heading(_ line: String, brain: Bool)
        -> (speaker: String, time: String, second: Double, suffix: Substring)? {
        let prefix = brain ? "> **" : "**"
        guard line.hasPrefix(prefix), let end = line.range(of: "**  ") else { return nil }
        let parts = line[..<end.lowerBound].dropFirst(prefix.count).components(separatedBy: " · ")
        guard parts.count == 2 else { return nil }
        let (speaker, time) = brain ? (parts[1], parts[0]) : (parts[0], parts[1])
        guard let second = TranscriptText.seconds(time) else { return nil }
        return (speaker, time, Double(second), line[end.lowerBound...])
    }

    struct Answer: Decodable {
        let clips: [Speakers.Clip]
        let names: [String]
    }

    static func answer(_ folder: URL, label: String, name: String, workspace: URL?,
                       library url: URL = VoiceLibrary.standard) throws {
        try answer(folder, label: label, answer: Answer(clips: [], names: name.isEmpty ? [] : [name]),
                   workspace: workspace, library: url)
    }

    static func answer(_ folder: URL, label: String, answer: Answer, workspace: URL?,
                       library url: URL = VoiceLibrary.standard) throws {
        guard label.hasPrefix("Speaker "), var pending = VoiceQuestions.load(folder),
              let question = pending.questions.first(where: { $0.label == label }) else {
            throw CaptureError.invalidCommand
        }
        if answer.names.isEmpty {
            pending.questions.removeAll { $0.label == label }
            try pending.store(in: folder)
            return
        }
        guard answer.clips.count <= 2, answer.names.count == max(1, answer.clips.count) else {
            throw CaptureError.invalidCommand
        }
        let names = try answer.names.map { raw -> String in
            if raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "" }
            guard let name = SpeakerLabels.clean(raw) else { throw CaptureError.invalidCommand }
            return name
        }
        guard names.contains(where: { !$0.isEmpty }) else { throw CaptureError.invalidCommand }
        let clips = try answer.clips.map { clip -> Speakers.Clip in
            guard (0...6_000_000).contains(clip.start), (1...5).contains(clip.duration) else {
                throw CaptureError.invalidCommand
            }
            guard let stored = question.clips else { return clip }
            guard let match = stored.first(where: {
                abs($0.start - clip.start) < 0.0001 && abs($0.duration - clip.duration) < 0.0001
            }) else { throw CaptureError.invalidCommand }
            return match
        }
        let text = folder.appendingPathComponent("Text.md")
        let document = regular(text) ? try String(contentsOf: text, encoding: .utf8) : ""
        var library = VoiceLibrary.load(url)
        var renamed = [(String, String)]()
        var turns = [String: String]()
        var credits = [String]()
        if let first = names.first, names.allSatisfy({ $0 == first }) {
            renamed = pending.answer(label, name: first, library: &library)
        } else {
            // The fingerprint describes the whole cluster. Neither person owns it.
            pending.questions.removeAll { $0.label == label }
            let headings = document.components(separatedBy: "\n").compactMap { heading($0, brain: false) }
            let times = headings.filter { $0.speaker == label }.map(\.time)
            let matches = clips.map { clip -> [String] in
                if let turns = clip.turns { return turns }
                // Older questions only have the audio clock and whole-second paragraphs.
                if let nearby = headings.first(where: {
                    $0.speaker == label && $0.second >= floor(clip.start) && $0.second < clip.start + clip.duration
                }) { return [nearby.time] }
                if let previous = headings.last(where: { $0.second < clip.start }),
                   previous.speaker == label, clip.start - previous.second <= 24 {
                    return [previous.time]
                }
                return []
            }
            for index in clips.indices where !names[index].isEmpty {
                let unique = matches[index].filter { time in
                    matches.filter { $0.contains(time) }.count == 1 && times.filter { $0 == time }.count == 1
                }
                for time in unique { turns[time] = names[index] }
                if unique.isEmpty {
                    // A merged paragraph cannot safely be assigned to either person.
                    credits.append("- Clip \(index + 1) · \(CallTranscript.clock(clips[index].start)) · \(names[index])")
                }
            }
        }
        func apply(_ input: String, brain: Bool) -> String {
            var result = input.components(separatedBy: "\n").map { line -> String in
                guard let row = heading(line, brain: brain),
                      let name = renamed.first(where: { $0.0 == row.speaker })?.1 ?? (row.speaker == label ? turns[row.time] : nil)
                else { return line }
                return (brain ? "> **\(row.time) · \(name)" : "**\(name) · \(row.time)") + row.suffix
            }.joined(separator: "\n")
            if !credits.isEmpty {
                let section = "\n\n### Clip speakers · \(label)\n\n" + credits.joined(separator: "\n") + "\n"
                if !result.contains(section) { result += section }
            }
            return result
        }
        let next = apply(document, brain: false)
        let note = folder.appendingPathComponent("BrainNote.txt")
        if let workspace, regular(note), let destination = BrainDestination(workspace) {
            let name = try String(contentsOf: note, encoding: .utf8)
            try destination.renameSpeakers(note: name.trimmingCharacters(in: .whitespacesAndNewlines)) {
                apply($0, brain: true)
            }
        }
        if !renamed.isEmpty { try library.save() }
        if next != document { try Data(next.utf8).write(to: text, options: .atomic) }
        try pending.store(in: folder)
    }

}

/// Runs in its own session after the recorder exits, one job per meeting.
enum TranscriptJob {
    static let maxAttempts = 3

    static func resume(_ root: URL, workspace: URL?) {
        let folders = (try? files.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)) ?? []
        for folder in folders where regular(folder.appendingPathComponent(PendingTranscript.file)) {
            if let id = UUID(uuidString: folder.lastPathComponent) { launch(id, workspace: workspace) }
        }
    }

    /// A new session, so quitting Brainz or the recorder doesn't stop it, and
    /// no inherited descriptors, so the caller's pipes and recording lock close.
    static func launch(_ id: UUID, workspace: URL?) {
        spawn((workspace.map { ["--workspace", $0.path] } ?? []) + ["transcribe", id.uuidString])
    }

    /// Runs this helper again in its own session, so the work outlives us.
    static func spawn(_ command: [String]) {
        let executable = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath().path
        let arguments = [executable] + command
        var attributes: posix_spawnattr_t?
        posix_spawnattr_init(&attributes)
        defer { posix_spawnattr_destroy(&attributes) }
        posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETSID | POSIX_SPAWN_CLOEXEC_DEFAULT))
        var actions: posix_spawn_file_actions_t?
        posix_spawn_file_actions_init(&actions)
        defer { posix_spawn_file_actions_destroy(&actions) }
        posix_spawn_file_actions_addopen(&actions, 0, "/dev/null", O_RDONLY, 0)
        posix_spawn_file_actions_addopen(&actions, 1, "/dev/null", O_WRONLY, 0)
        posix_spawn_file_actions_addopen(&actions, 2, "/dev/null", O_WRONLY, 0)
        let argv = arguments.map { strdup($0) } + [nil]
        defer { argv.forEach { free($0) } }
        var pid = pid_t()
        if posix_spawn(&pid, executable, &actions, &attributes, argv, environ) != 0 {
            FileHandle.standardError.write(Data("Could not start background processing.\n".utf8))
        }
    }

    static func run(_ folder: URL, workspace: URL?) async throws {
        let marker = folder.appendingPathComponent(PendingTranscript.file)
        guard regular(marker) else { return }
        let lock = open(folder.appendingPathComponent("transcribe.lock").path,
                        O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard lock >= 0 else { return }
        defer { close(lock) }
        // Another job already has this meeting.
        guard flock(lock, LOCK_EX | LOCK_NB) == 0 else { return }
        var job = try JSONDecoder().decode(PendingTranscript.self, from: Data(contentsOf: marker))
        var lines: [MeetingLine]?
        while lines == nil {
            guard job.attempts < maxAttempts else {
                // Keep the audio and the live captions; stop retrying.
                try? files.moveItem(at: marker, to: folder.appendingPathComponent("Transcribe.failed.json"))
                return
            }
            job.attempts += 1
            try job.store(in: folder)
            if job.attempts > 1 { try await Task.sleep(for: .seconds(2 * (job.attempts - 1))) }
            if let candidate = try? await CallTranscript.lines(job.sources, in: folder, guests: job.guests ?? job.saved?.guests ?? [],
                                                               title: job.title, voices: VoiceLibrary.load(),
                                                               corrections: job.corrections ?? [:], speakers: job.speakers ?? SpeakerLabels()),
               TranscriptText.coversLive(candidate, job.liveWords ?? [:]) {
                lines = candidate
            }
        }
        guard let lines else { return }
        if !lines.isEmpty {
            let turns = TranscriptText.paragraphs(lines, oneGuest: job.saved?.guests?.count == 1)
            try Data((job.preamble + CallTranscript.document(turns)).utf8)
                .write(to: folder.appendingPathComponent("Text.md"), options: .atomic)
            if job.saveToBrain, let workspace, let destination = BrainDestination(workspace),
               let saved = try destination.upgrade(entry: job.entry, title: job.title, notes: job.notes,
                                                   lines: lines, previous: job.saved) {
                try Data(saved.name.utf8).write(to: folder.appendingPathComponent("BrainNote.txt"), options: .atomic)
            }
        }
        for source in job.sources where !source.file.contains("/") {
            try? files.removeItem(at: folder.appendingPathComponent(source.file))
        }
        try files.removeItem(at: marker)
        try? files.removeItem(at: folder.appendingPathComponent("transcribe.lock"))
    }
}

#if !CAPTURE_TEST
/// A screenshot floating above every window, as CleanShot and Shottr pin
/// them. Drag to move, scroll or pinch to resize, double-click to edit,
/// Esc or the close button to put it away. Lives until closed.
@MainActor
enum PinnedShot {
    static func open(_ file: URL) {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        guard regular(file), let image = NSImage(contentsOf: file) else {
            FileHandle.standardError.write(Data("unreadableImage\n".utf8))
            exit(1)
        }
        let screen = NSScreen.main?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        let fit = min(1, min(screen.width * 0.4 / image.size.width, screen.height * 0.5 / image.size.height))
        let size = NSSize(width: max(80, image.size.width * fit), height: max(60, image.size.height * fit))
        let panel = PinPanel(contentRect: NSRect(x: screen.maxX - size.width - 24, y: screen.minY + 24,
                                                 width: size.width, height: size.height),
                             styleMask: [.borderless, .nonactivatingPanel, .resizable], backing: .buffered, defer: false)
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.isMovableByWindowBackground = true
        panel.hasShadow = true
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.contentAspectRatio = size
        let view = PinView(image: image, file: file)
        view.frame = NSRect(origin: .zero, size: size)
        panel.contentView = view
        panel.orderFrontRegardless()
        withExtendedLifetime(panel) { app.run() }
    }
}

final class PinPanel: NSPanel {
    override var canBecomeKey: Bool { true }
    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { exit(0) }
        if event.modifierFlags.contains(.command), event.charactersIgnoringModifiers == "c",
           let view = contentView as? PinView {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.writeObjects([view.image])
            return
        }
        super.keyDown(with: event)
    }
}

final class PinView: NSView {
    let image: NSImage
    let file: URL
    private let close = NSButton()
    private var tracking: NSTrackingArea?

    init(image: NSImage, file: URL) {
        self.image = image
        self.file = file
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = 8
        layer?.masksToBounds = true
        layer?.borderWidth = 1
        layer?.borderColor = NSColor.white.withAlphaComponent(0.25).cgColor
        close.image = NSImage(systemSymbolName: "xmark.circle.fill", accessibilityDescription: "Close pinned screenshot")
        close.isBordered = false
        close.contentTintColor = .white
        close.target = self
        close.action = #selector(dismiss)
        close.isHidden = true
        close.autoresizingMask = [.minYMargin, .maxXMargin]
        addSubview(close)
        setAccessibilityLabel("Pinned screenshot")
    }

    required init?(coder: NSCoder) { nil }

    override func layout() {
        super.layout()
        close.frame = NSRect(x: 6, y: bounds.height - 26, width: 20, height: 20)
    }

    override func draw(_ dirtyRect: NSRect) {
        NSGraphicsContext.current?.imageInterpolation = .high
        image.draw(in: bounds)
    }

    override func updateTrackingAreas() {
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(rect: bounds, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) { close.isHidden = false }
    override func mouseExited(with event: NSEvent) { close.isHidden = true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    override func mouseDown(with event: NSEvent) {
        window?.makeKey()
        if event.clickCount == 2 {
            let helper = URL(fileURLWithPath: CommandLine.arguments[0]).resolvingSymlinksInPath()
            let editor = Process()
            editor.executableURL = helper
            editor.arguments = ["edit", file.path]
            try? editor.run()
            exit(0)
        }
        super.mouseDown(with: event)
    }

    override func scrollWheel(with event: NSEvent) { resize(by: 1 + event.scrollingDeltaY / 200) }
    override func magnify(with event: NSEvent) { resize(by: 1 + event.magnification) }

    private func resize(by factor: CGFloat) {
        guard let window else { return }
        var frame = window.frame
        let width = min(max(80, frame.width * factor), (window.screen?.visibleFrame.width ?? 3000))
        let height = width * image.size.height / max(1, image.size.width)
        frame.origin.y += frame.height - height
        frame.size = NSSize(width: width, height: height)
        window.setFrame(frame, display: true)
    }

    @objc private func dismiss() { exit(0) }
}
#endif
