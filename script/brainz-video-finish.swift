import AppKit
import AVFoundation
import CoreImage
import CoreImage.CIFilterBuiltins
import Speech

// Everything after Stop: the raw take becomes one H.264 track and one AAC
// track (pauses cut out, narration levelled), optionally framed on a
// background with click zooms. The unstyled master and the clicks stay
// beside it so the editor can re-render any time without losing quality.

/// A stretch of a recording, in seconds from its start.
struct VideoSpan: Codable, Equatable {
    var start: Double
    var end: Double
    var length: Double { max(0, end - start) }

    /// Where `time` lands once `cuts` are taken out, or nil inside a cut.
    static func shifted(_ time: Double, removing cuts: [VideoSpan]) -> Double? {
        var removed = 0.0
        for cut in cuts.sorted(by: { $0.start < $1.start }) {
            if time >= cut.end {
                removed += cut.length
            } else if time > cut.start {
                return nil
            }
        }
        return time - removed
    }

    /// Sorted, with overlapping or touching spans joined.
    static func merged(_ spans: [VideoSpan]) -> [VideoSpan] {
        var result = [VideoSpan]()
        for span in spans.filter({ $0.length > 0 }).sorted(by: { $0.start < $1.start }) {
            if let last = result.last, span.start <= last.end + 0.01 {
                result[result.count - 1].end = max(last.end, span.end)
            } else {
                result.append(span)
            }
        }
        return result
    }
}

/// One spoken word of a recording, in master time, for editing by text.
struct VideoWord: Codable, Equatable {
    var start: Double
    var end: Double
    var text: String

    /// Sounds people say while thinking, never words with meaning.
    var isFiller: Bool {
        let bare = text.lowercased().trimmingCharacters(in: .punctuationCharacters.union(.whitespaces))
        return ["um", "umm", "uh", "uhh", "uhm", "erm", "er", "ah", "hmm", "mm", "mhm"].contains(bare)
    }

    /// The stretches to cut for the chosen words, padded a little so no
    /// half-syllable is left, but never into the words either side.
    static func cuts(_ words: [VideoWord], removing chosen: Set<Int>, pad: Double = 0.06) -> [VideoSpan] {
        VideoSpan.merged(chosen.sorted().compactMap { index in
            guard let word = words[safe: index] else { return nil }
            let before = index > 0 && !chosen.contains(index - 1) ? words[index - 1].end : -Double.infinity
            let after = index + 1 < words.count && !chosen.contains(index + 1) ? words[index + 1].start : .infinity
            return VideoSpan(start: max(0, max(before, word.start - pad)), end: min(after, word.end + pad))
        })
    }

    /// Which words a saved set of cuts removed.
    static func chosen(_ words: [VideoWord], by cuts: [VideoSpan]) -> Set<Int> {
        Set(words.indices.filter { index in
            let middle = (words[index].start + words[index].end) / 2
            return cuts.contains { $0.start <= middle && middle <= $0.end }
        })
    }
}

/// Clicks inside the area, as fractions (top-left origin) and seconds.
struct VideoClick: Codable, Equatable {
    var time: Double
    var x: Double
    var y: Double
}

/// The pointer, recorded as positions instead of pixels so the finished
/// video can draw it larger and gliding instead of jittering.
struct VideoPointer: Codable, Equatable {
    /// Where the pointer was, as fractions (top-left origin) and seconds.
    var moves: [VideoClick]
    /// Drawn cursor height as a fraction of the video's height.
    var height: Double

    /// Positions eased by a critically damped spring, one per frame from
    /// the start: quick to follow, with no jitter or overshoot.
    func smoothed(fps: Double = 60, stiffness omega: Double = 20) -> [(Double, Double, Bool)] {
        let sorted = moves.sorted { $0.time < $1.time }
        guard let first = sorted.first, let last = sorted.last else { return [] }
        let dt = 1 / fps
        var x = first.x, y = first.y, vx = 0.0, vy = 0.0
        var index = 0
        var result: [(Double, Double, Bool)] = []
        for frame in 0...Int(((last.time + 1) * fps).rounded(.up)) {
            let time = Double(frame) * dt
            while index + 1 < sorted.count, sorted[index + 1].time <= time { index += 1 }
            let target = sorted[index]
            vx += (omega * omega * (target.x - x) - 2 * omega * vx) * dt
            vy += (omega * omega * (target.y - y) - 2 * omega * vy) * dt
            x += vx * dt
            y += vy * dt
            let inside = time >= first.time && (-0.02...1.02).contains(target.x) && (-0.02...1.02).contains(target.y)
            result.append((x, y, inside))
        }
        return result
    }
}

/// The microphone take that goes under the video.
struct VideoNarration {
    var url: URL
    /// Seconds after the video's first frame that the narration starts.
    var offset: Double
    /// Levels the voice: the loudest peak lands just under full scale.
    var gain: Float = 1
    /// Muted stretches, in video time.
    var mutes: [VideoSpan] = []
}

/// What the editor needs to re-render a recording: saved beside it.
struct VideoEdit: Codable, Equatable {
    static let file = "Edit.json"
    static let master = ".master.mp4"
    var backdrop: String = VideoBackdrop.none.rawValue
    var custom: [Double] = [0.98, 0.95, 0.89]
    var zoom = false
    var trim: VideoSpan?
    var clicks: [VideoClick] = []
    /// Set when the master was recorded without the system cursor.
    var pointer: VideoPointer? = nil
    /// Stretches taken out of the master, such as filler words, in master time.
    var cuts: [VideoSpan]? = nil

    var style: VideoStyle {
        VideoStyle(backdrop: VideoBackdrop(rawValue: backdrop) ?? .none,
                   custom: NSColor(srgbRed: custom[safe: 0] ?? 1, green: custom[safe: 1] ?? 1, blue: custom[safe: 2] ?? 1, alpha: 1),
                   zoom: zoom, pointer: pointer)
    }

    static func load(beside movie: URL) -> VideoEdit {
        let url = movie.deletingLastPathComponent().appendingPathComponent(file)
        guard regular(url), let data = try? Data(contentsOf: url),
              let edit = try? JSONDecoder().decode(VideoEdit.self, from: data) else { return VideoEdit() }
        return edit
    }

    func save(beside movie: URL) throws {
        try JSONEncoder().encode(self).write(to: movie.deletingLastPathComponent().appendingPathComponent(Self.file), options: .atomic)
    }
}

extension Array {
    subscript(safe index: Int) -> Element? { indices.contains(index) ? self[index] : nil }
}

struct VideoStyle {
    var backdrop: VideoBackdrop
    var custom: NSColor
    var zoom: Bool
    /// Draws the recorded pointer; the master has none of its own.
    var pointer: VideoPointer? = nil

    func needsRendering(clicks: [VideoClick]) -> Bool {
        backdrop != .none || (zoom && !clicks.isEmpty) || pointer?.moves.isEmpty == false
    }
}

enum VideoBackdrop: String, CaseIterable, Identifiable {
    case none, honey, ocean, sunset, mint, graphite, custom
    var id: String { rawValue }

    /// Gradient stops, top-left to bottom-right. Custom uses the chosen color.
    var colors: [NSColor]? {
        switch self {
        case .none, .custom: return nil
        case .honey: return [NSColor(red: 1.0, green: 0.88, blue: 0.55, alpha: 1), NSColor(red: 0.96, green: 0.62, blue: 0.30, alpha: 1)]
        case .ocean: return [NSColor(red: 0.36, green: 0.62, blue: 0.98, alpha: 1), NSColor(red: 0.29, green: 0.25, blue: 0.80, alpha: 1)]
        case .sunset: return [NSColor(red: 1.0, green: 0.55, blue: 0.53, alpha: 1), NSColor(red: 0.69, green: 0.36, blue: 0.88, alpha: 1)]
        case .mint: return [NSColor(red: 0.62, green: 0.93, blue: 0.78, alpha: 1), NSColor(red: 0.20, green: 0.66, blue: 0.62, alpha: 1)]
        case .graphite: return [NSColor(white: 0.24, alpha: 1), NSColor(white: 0.09, alpha: 1)]
        }
    }

    var label: String {
        switch self {
        case .none: return "No background"
        case .custom: return "Custom color"
        default: return rawValue.capitalized
        }
    }
}

// MARK: - The microphone

/// The microphone, recorded by us rather than by ScreenCaptureKit: its mic
/// path echo-cancels against Mac audio, which leaves a voice thin, watery and
/// quiet. This hears the device exactly. It starts during setup, so the level
/// meter is live and the device is already warm when recording begins.
final class Narration: NSObject, AVCaptureAudioDataOutputSampleBufferDelegate, @unchecked Sendable {
    let url: URL
    private let session = AVCaptureSession()
    private let queue = DispatchQueue(label: "app.brainz.capture.narration")
    private let control = DispatchQueue(label: "app.brainz.capture.narration.control")
    private var output: AVCaptureAudioDataOutput?
    private var file: AVAudioFile?
    private var writing = false
    private var peak: Float = 0
    private var lastLevel = 0.0
    /// Host-clock seconds of the first written sample.
    private(set) var start: Double?
    /// The loudest recent sample, 0...1, delivered on the main queue.
    var onLevel: ((Float) -> Void)?

    init(url: URL) {
        self.url = url
    }

    /// Listens to `device`. Switching devices is only allowed before recording.
    @discardableResult
    func listen(to device: AVCaptureDevice) -> Bool {
        guard !queue.sync(execute: { writing }), let input = try? AVCaptureDeviceInput(device: device) else { return false }
        session.beginConfiguration()
        for old in session.inputs { session.removeInput(old) }
        guard session.canAddInput(input) else {
            session.commitConfiguration()
            return false
        }
        session.addInput(input)
        if output == nil {
            let output = AVCaptureAudioDataOutput()
            output.setSampleBufferDelegate(self, queue: queue)
            if session.canAddOutput(output) {
                session.addOutput(output)
                self.output = output
            }
        }
        session.commitConfiguration()
        let session = self.session
        control.async { if !session.isRunning { session.startRunning() } }
        return true
    }

    func beginWriting() {
        queue.sync { writing = true }
    }

    /// Closes the take. Returns it, or nil when nothing was written.
    func finish() -> (url: URL, start: Double, gain: Float)? {
        queue.sync {
            writing = false
            file = nil
            guard let start else { return nil }
            // Peak-normalise to about -1 dBFS, never more than +12 dB.
            let gain = peak > 0.001 ? min(4, 0.89 / peak) : 1
            return (url, start, gain)
        }
    }

    /// Throws the take away, keeping the microphone open for the next one.
    func reset() {
        queue.sync {
            writing = false
            file = nil
            start = nil
            peak = 0
        }
        try? files.removeItem(at: url)
    }

    func stop() {
        queue.sync {
            writing = false
            file = nil
        }
        let session = self.session
        control.async { if session.isRunning { session.stopRunning() } }
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer, from connection: AVCaptureConnection) {
        guard let buffer = Self.pcm(sample) else { return }
        let level = Self.peak(of: buffer)
        if writing {
            do {
                if file == nil {
                    file = try AVAudioFile(forWriting: url, settings: buffer.format.settings,
                                           commonFormat: buffer.format.commonFormat, interleaved: buffer.format.isInterleaved)
                    let clock = session.synchronizationClock ?? CMClockGetHostTimeClock()
                    start = CMSyncConvertTime(sample.presentationTimeStamp, from: clock, to: CMClockGetHostTimeClock()).seconds
                }
                try file?.write(from: buffer)
                peak = max(peak, level)
            } catch {
                writing = false
            }
        }
        let now = ProcessInfo.processInfo.systemUptime
        if now - lastLevel > 1.0 / 30 {
            lastLevel = now
            DispatchQueue.main.async { [weak self] in self?.onLevel?(level) }
        }
    }

    static func pcm(_ sample: CMSampleBuffer) -> AVAudioPCMBuffer? {
        guard let description = sample.formatDescription,
              let stream = CMAudioFormatDescriptionGetStreamBasicDescription(description),
              let format = AVAudioFormat(streamDescription: stream), sample.numSamples > 0,
              let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(sample.numSamples)) else { return nil }
        buffer.frameLength = buffer.frameCapacity
        guard CMSampleBufferCopyPCMDataIntoAudioBufferList(sample, at: 0, frameCount: Int32(sample.numSamples),
                                                           into: buffer.mutableAudioBufferList) == noErr else { return nil }
        return buffer
    }

    static func peak(of buffer: AVAudioPCMBuffer) -> Float {
        let frames = Int(buffer.frameLength)
        var peak: Float = 0
        if let channels = buffer.floatChannelData {
            for channel in 0..<Int(buffer.format.channelCount) {
                for index in 0..<frames { peak = max(peak, abs(channels[channel][index])) }
            }
        } else if let channels = buffer.int16ChannelData {
            for channel in 0..<Int(buffer.format.channelCount) {
                for index in 0..<frames { peak = max(peak, abs(Float(channels[channel][index]) / 32768)) }
            }
        } else if let channels = buffer.int32ChannelData {
            for channel in 0..<Int(buffer.format.channelCount) {
                for index in 0..<frames { peak = max(peak, abs(Float(channels[channel][index]) / 2_147_483_648)) }
            }
        }
        return min(1, peak)
    }
}

// MARK: - Finishing the file

enum VideoFinish {
    /// Capture.mov (+ narration) → one H.264 and one AAC track with the
    /// pauses cut out. When styled, that clean master is kept as
    /// `.master.mp4` and the framed version is written to `output`.
    static func finish(capture: URL, narration: VideoNarration?, pauses: [VideoSpan] = [], style: VideoStyle,
                       clicks: [VideoClick], to output: URL) async throws {
        let folder = output.deletingLastPathComponent()
        let renderEffects = style.needsRendering(clicks: clicks)
        let master = renderEffects ? folder.appendingPathComponent(VideoEdit.master) : output
        try await shareReady(capture, narration: narration, pauses: pauses, to: master)
        if renderEffects { try await render(master, style: style, clicks: clicks, trim: nil, to: output) }
    }

    static func shareReady(_ movieURL: URL, narration: VideoNarration?, pauses: [VideoSpan] = [], to output: URL) async throws {
        let movie = AVURLAsset(url: movieURL)
        let duration = try await movie.load(.duration)
        guard duration.seconds.isFinite, duration.seconds > 0,
              let video = try await movie.loadTracks(withMediaType: .video).first else { throw CaptureError.recordingFailed }
        let folder = output.deletingLastPathComponent()
        let audioTracks = try await movie.loadTracks(withMediaType: .audio)
        let extra = narration.flatMap { regular($0.url) ? $0 : nil }
        var mixed: URL?
        defer { if let mixed { try? files.removeItem(at: mixed) } }
        if !audioTracks.isEmpty || extra != nil {
            let url = folder.appendingPathComponent(".mix-\(UUID().uuidString).m4a")
            try await mixAudio(movie, duration: duration, extra: extra, to: url)
            mixed = url
        }
        let composition = AVMutableComposition()
        guard let videoTarget = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
        else { throw CaptureError.recordingFailed }
        let range = try await video.load(.timeRange)
        try videoTarget.insertTimeRange(CMTimeRangeGetIntersection(range, otherRange: CMTimeRange(start: .zero, duration: duration)),
                                        of: video, at: range.start)
        videoTarget.preferredTransform = try await video.load(.preferredTransform)
        let audio = mixed.map { AVURLAsset(url: $0) }
        if let audio, let source = try await audio.loadTracks(withMediaType: .audio).first,
           let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
            let length = CMTimeMinimum(try await audio.load(.duration), duration)
            try target.insertTimeRange(CMTimeRange(start: .zero, duration: length), of: source, at: .zero)
        }
        // Latest first, so earlier times don't move under the later cuts.
        let cuts = pauses.filter { $0.length > 0.01 }.sorted { $0.start > $1.start }
        for cut in cuts {
            composition.removeTimeRange(CMTimeRange(start: CMTime(seconds: cut.start, preferredTimescale: 600),
                                                    end: CMTime(seconds: min(cut.end, duration.seconds), preferredTimescale: 600)))
        }
        // Passthrough can only cut on keyframes; a cut take is re-encoded so
        // every edit is frame-exact.
        let preset = cuts.isEmpty ? AVAssetExportPresetPassthrough : AVAssetExportPresetHighestQuality
        guard let export = AVAssetExportSession(asset: composition, presetName: preset) else {
            throw CaptureError.recordingFailed
        }
        try? files.removeItem(at: output)
        export.shouldOptimizeForNetworkUse = true
        try await export.export(to: output, as: .mp4)
        // The composition's audio track references this asset weakly.
        withExtendedLifetime(audio) {}
    }

    /// Every audio source summed into stereo 48 kHz AAC.
    private static func mixAudio(_ movie: AVURLAsset, duration: CMTime, extra: VideoNarration?, to url: URL) async throws {
        let composition = AVMutableComposition()
        var parameters = [AVMutableAudioMixInputParameters]()
        for track in try await movie.loadTracks(withMediaType: .audio) {
            let range = CMTimeRangeGetIntersection(try await track.load(.timeRange), otherRange: CMTimeRange(start: .zero, duration: duration))
            guard range.duration.seconds > 0,
                  let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) else { continue }
            try target.insertTimeRange(range, of: track, at: range.start)
            parameters.append(AVMutableAudioMixInputParameters(track: target))
        }
        // A track holds its asset weakly; keep the file's asset alive until the insert is done.
        let extraAsset = extra.map { AVURLAsset(url: $0.url) }
        if let extra, let extraAsset, let source = try await extraAsset.loadTracks(withMediaType: .audio).first,
           let target = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
            // Narration that began before the first frame is trimmed to it.
            let skip = CMTime(seconds: max(0, -extra.offset), preferredTimescale: 48_000)
            let start = CMTime(seconds: max(0, extra.offset), preferredTimescale: 48_000)
            let available = CMTimeSubtract(duration, start)
            let sourceLength = CMTimeSubtract(try await extraAsset.load(.duration), skip)
            if available.seconds > 0, sourceLength.seconds > 0 {
                let length = CMTimeMinimum(sourceLength, available)
                try target.insertTimeRange(CMTimeRange(start: skip, duration: length), of: source, at: start)
                let levels = AVMutableAudioMixInputParameters(track: target)
                levels.setVolume(extra.gain, at: .zero)
                for mute in extra.mutes where mute.length > 0 {
                    levels.setVolume(0, at: CMTime(seconds: mute.start, preferredTimescale: 600))
                    levels.setVolume(extra.gain, at: CMTime(seconds: mute.end, preferredTimescale: 600))
                }
                parameters.append(levels)
            }
        }
        guard !parameters.isEmpty else { throw CaptureError.noAudio }
        let mix = AVMutableAudioMix()
        mix.inputParameters = parameters
        let tracks = try await composition.loadTracks(withMediaType: .audio)
        let reader = try AVAssetReader(asset: composition)
        let readerOutput = AVAssetReaderAudioMixOutput(audioTracks: tracks, audioSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: 2,
            AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true, AVLinearPCMIsNonInterleaved: false,
        ])
        readerOutput.audioMix = mix
        guard reader.canAdd(readerOutput) else { throw CaptureError.badAudio }
        reader.add(readerOutput)
        try? files.removeItem(at: url)
        let writer = try AVAssetWriter(url: url, fileType: .m4a)
        let input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC, AVSampleRateKey: 48_000, AVNumberOfChannelsKey: 2, AVEncoderBitRateKey: 256_000,
        ])
        input.expectsMediaDataInRealTime = false
        guard writer.canAdd(input) else { throw CaptureError.badAudio }
        writer.add(input)
        guard reader.startReading(), writer.startWriting() else { throw CaptureError.badAudio }
        writer.startSession(atSourceTime: .zero)
        let pump = DispatchQueue(label: "app.brainz.capture.mix")
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            input.requestMediaDataWhenReady(on: pump) {
                while input.isReadyForMoreMediaData {
                    if let sample = readerOutput.copyNextSampleBuffer() {
                        input.append(sample)
                    } else {
                        input.markAsFinished()
                        continuation.resume()
                        return
                    }
                }
            }
        }
        await writer.finishWriting()
        withExtendedLifetime(extraAsset) {}
        guard reader.status != .failed, writer.status == .completed else { throw CaptureError.badAudio }
    }

    /// The styled frames for a master: background, rounded corners, shadow
    /// and click zooms. Used for export and for the editor's live preview.
    static func composition(for asset: AVAsset, style: VideoStyle, clicks: [VideoClick]) async throws -> AVVideoComposition? {
        guard style.needsRendering(clicks: clicks), let track = try await asset.loadTracks(withMediaType: .video).first else { return nil }
        let natural = try await track.load(.naturalSize)
        let styler = VideoStyler(size: natural, style: style, clicks: clicks)
        let composition = try await AVMutableVideoComposition.videoComposition(with: asset) { request in
            request.finish(with: styler.render(request.sourceImage, at: request.compositionTime.seconds), context: nil)
        }
        composition.renderSize = styler.canvasSize
        composition.frameDuration = CMTime(value: 1, timescale: 60)
        return composition
    }

    /// Writes `source` styled and trimmed to `output`. With no style and no
    /// trim it is a straight copy, so quality never drops for nothing.
    /// The master with `cuts` taken out, and the clicks and pointer moved to
    /// match. Trims then apply to the cut timeline.
    static func cut(_ asset: AVAsset, style: VideoStyle, clicks: [VideoClick],
                    removing cuts: [VideoSpan]) async throws -> (AVAsset, VideoStyle, [VideoClick]) {
        let cuts = VideoSpan.merged(cuts)
        guard !cuts.isEmpty else { return (asset, style, clicks) }
        let length = try await asset.load(.duration).seconds
        let composition = AVMutableComposition()
        var start = 0.0
        var at = CMTime.zero
        for span in cuts + [VideoSpan(start: length, end: length)] {
            let end = min(span.start, length)
            if end - start > 0.01 {
                let range = CMTimeRange(start: CMTime(seconds: start, preferredTimescale: 600),
                                        end: CMTime(seconds: end, preferredTimescale: 600))
                try await composition.insertTimeRange(range, of: asset, at: at)
                at = composition.duration
            }
            start = max(start, span.end)
        }
        func shift(_ points: [VideoClick]) -> [VideoClick] {
            points.compactMap { point in
                VideoSpan.shifted(point.time, removing: cuts).map { VideoClick(time: $0, x: point.x, y: point.y) }
            }
        }
        var style = style
        style.pointer = style.pointer.map { VideoPointer(moves: shift($0.moves), height: $0.height) }
        return (composition, style, shift(clicks))
    }

    static func render(_ source: URL, style: VideoStyle, clicks: [VideoClick], trim: VideoSpan?,
                       cuts: [VideoSpan] = [], to output: URL) async throws {
        let (asset, style, clicks) = try await cut(AVURLAsset(url: source), style: style, clicks: clicks, removing: cuts)
        let staging = output.deletingLastPathComponent().appendingPathComponent(".render-\(UUID().uuidString).mp4")
        defer { try? files.removeItem(at: staging) }
        if !style.needsRendering(clicks: clicks) && trim == nil && cuts.isEmpty {
            try files.copyItem(at: source, to: staging)
        } else {
            guard let export = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetHighestQuality) else {
                throw CaptureError.recordingFailed
            }
            export.videoComposition = try await composition(for: asset, style: style, clicks: clicks)
            if let trim, trim.length > 0.1 {
                export.timeRange = CMTimeRange(start: CMTime(seconds: trim.start, preferredTimescale: 600),
                                               end: CMTime(seconds: trim.end, preferredTimescale: 600))
            }
            export.shouldOptimizeForNetworkUse = true
            try await export.export(to: staging, as: .mp4)
        }
        _ = try files.replaceItemAt(output, withItemAt: staging)
    }

    static func poster(for movie: URL, to url: URL) {
        let generator = AVAssetImageGenerator(asset: AVURLAsset(url: movie))
        generator.appliesPreferredTrackTransform = true
        generator.maximumSize = CGSize(width: 720, height: 720)
        let semaphore = DispatchSemaphore(value: 0)
        generator.generateCGImageAsynchronously(for: CMTime(seconds: 0.5, preferredTimescale: 600)) { image, _, _ in
            if let image, let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) {
                try? data.write(to: url, options: .atomic)
            }
            semaphore.signal()
        }
        _ = semaphore.wait(timeout: .now() + 10)
    }
}

/// Zoom windows from clicks: clicks close together share one window.
enum VideoZoom {
    struct Window: Equatable { var start: Double; var end: Double; var x: Double; var y: Double }

    static func windows(_ clicks: [VideoClick], hold: Double = 1.8, gap: Double = 1.2, lead: Double = 0.35) -> [Window] {
        var result = [Window]()
        var cluster = [VideoClick]()
        func flush() {
            guard let first = cluster.first, let last = cluster.last else { return }
            result.append(Window(start: max(0, first.time - lead), end: last.time + hold,
                                 x: cluster.map(\.x).reduce(0, +) / Double(cluster.count),
                                 y: cluster.map(\.y).reduce(0, +) / Double(cluster.count)))
            cluster = []
        }
        for click in clicks.sorted(by: { $0.time < $1.time }) {
            if let last = cluster.last, click.time - last.time > gap { flush() }
            cluster.append(click)
        }
        flush()
        return result
    }

    /// Scale and centre (top-left fractions) at a moment; 1 means no zoom.
    /// Between windows less than `glide` seconds apart the view stays zoomed
    /// and pans across, as a camera would, instead of popping out and in.
    static func zoom(at time: Double, _ windows: [Window], scale: Double = 1.7, ease: Double = 0.4,
                     glide: Double = 2.2) -> (Double, Double, Double) {
        func smooth(_ value: Double) -> Double { let clamped = min(1, max(0, value)); return clamped * clamped * (3 - 2 * clamped) }
        // windows(_:) already builds these in chronological order.
        for (index, window) in windows.enumerated() {
            let previous = index > 0 ? windows[index - 1] : nil
            let next = index + 1 < windows.count ? windows[index + 1] : nil
            let joinedBefore = previous.map { window.start - $0.end < glide } ?? false
            let joinedAfter = next.map { $0.start - window.end < glide } ?? false
            if let next, joinedAfter, time > window.end, time < next.start {
                let amount = smooth((time - window.end) / max(0.001, next.start - window.end))
                return (scale, window.x + (next.x - window.x) * amount, window.y + (next.y - window.y) * amount)
            }
            guard time >= window.start - (joinedBefore ? 0 : ease), time <= window.end + (joinedAfter ? 0 : ease) else { continue }
            let rise = joinedBefore ? 1 : smooth((time - window.start) / ease)
            let fall = joinedAfter ? 1 : smooth((window.end - time) / ease)
            let amount = min(rise, fall)
            if amount > 0 { return (1 + (scale - 1) * amount, window.x, window.y) }
        }
        return (1.0, 0.5, 0.5)
    }
}

final class VideoStyler: @unchecked Sendable {
    let size: CGSize
    let canvasSize: CGSize
    private let windows: [VideoZoom.Window]
    private let track: [(Double, Double, Bool)]
    private let cursor: CIImage?
    private let hotSpot: CGPoint
    private let backdrop: CIImage?
    private let mask: CIImage?
    private let card: CGRect

    init(size: CGSize, style: VideoStyle, clicks: [VideoClick]) {
        self.size = size
        windows = style.zoom ? VideoZoom.windows(clicks) : []
        track = style.pointer?.smoothed() ?? []
        if let pointer = style.pointer {
            let arrow = NSCursor.arrow
            let image = arrow.image
            let height = max(16, size.height * pointer.height)
            let scale = height / max(1, image.size.height)
            let drawn = NSImage(size: CGSize(width: image.size.width * scale, height: height), flipped: false) { rect in
                NSGraphicsContext.current?.imageInterpolation = .high
                image.draw(in: rect)
                return true
            }
            cursor = drawn.cgImage(forProposedRect: nil, context: nil, hints: nil).map { bitmap in
                let factor = height / CGFloat(bitmap.height)
                return CIImage(cgImage: bitmap).transformed(by: CGAffineTransform(scaleX: factor, y: factor))
            }
            hotSpot = CGPoint(x: arrow.hotSpot.x * scale, y: arrow.hotSpot.y * scale)
        } else {
            cursor = nil
            hotSpot = .zero
        }
        guard style.backdrop != .none else {
            canvasSize = size
            backdrop = nil; mask = nil; card = CGRect(origin: .zero, size: size)
            return
        }
        // Give the margin its own pixels so fine text stays on the source
        // pixel grid. Near the encoder limit, fit the frame within 4K.
        let pad = max(24, (min(size.width, size.height) * 0.07).rounded())
        let limit = size.width >= size.height ? CGSize(width: 3840, height: 2160) : CGSize(width: 2160, height: 3840)
        let fit = min(1, (limit.width - 2 * pad) / size.width, (limit.height - 2 * pad) / size.height)
        let width = (size.width * fit / 2).rounded(.down) * 2
        let height = (size.height * fit / 2).rounded(.down) * 2
        card = CGRect(x: pad, y: pad, width: max(2, width), height: max(2, height))
        canvasSize = CGSize(width: card.width + 2 * pad, height: card.height + 2 * pad)
        let canvas = CGRect(origin: .zero, size: canvasSize)
        let background: CIImage?
        if let colors = style.backdrop.colors {
            let gradient = CIFilter.linearGradient()
            gradient.color0 = CIColor(color: colors[0]) ?? .white
            gradient.color1 = CIColor(color: colors[1]) ?? .black
            gradient.point0 = CGPoint(x: 0, y: canvas.height)
            gradient.point1 = CGPoint(x: canvas.width, y: 0)
            background = gradient.outputImage?.cropped(to: canvas)
        } else {
            background = CIImage(color: CIColor(color: style.custom.usingColorSpace(.sRGB) ?? style.custom) ?? .white).cropped(to: canvas)
        }
        let radius = max(10, min(size.width, size.height) * 0.018)
        mask = Self.rounded(card, radius: radius, canvas: canvas)
        let shadow = Self.rounded(card.offsetBy(dx: 0, dy: -size.height * 0.006), radius: radius, canvas: canvas)
            .applyingFilter("CIGaussianBlur", parameters: [kCIInputRadiusKey: max(12, size.width * 0.008)])
            .applyingFilter("CIColorMatrix", parameters: [
                "inputRVector": CIVector(x: 0, y: 0, z: 0, w: 0), "inputGVector": CIVector(x: 0, y: 0, z: 0, w: 0),
                "inputBVector": CIVector(x: 0, y: 0, z: 0, w: 0), "inputAVector": CIVector(x: 0, y: 0, z: 0, w: 0.4),
            ])
            .cropped(to: canvas)
        backdrop = background.map { Self.flatten(shadow.composited(over: $0), in: canvas) }
    }

    // CIImage is lazy. Materialize the static layers once so the blur doesn't
    // run on every frame. Keep linear half-float precision through compositing.
    private static let backdropContext = CIContext(options: [.cacheIntermediates: false])

    private static func flatten(_ image: CIImage, in canvas: CGRect) -> CIImage {
        guard let linear = CGColorSpace(name: CGColorSpace.extendedLinearSRGB),
              let bitmap = backdropContext.createCGImage(image, from: canvas, format: .RGBAh,
                                                          colorSpace: linear, deferred: false) else { return image }
        return CIImage(cgImage: bitmap)
    }

    func render(_ image: CIImage, at time: Double) -> CIImage {
        let bounds = CGRect(origin: .zero, size: size)
        var frame = image.transformed(by: CGAffineTransform(translationX: -image.extent.minX, y: -image.extent.minY))
        // The pointer goes on before the zoom, so it sits on what it points at.
        if let cursor, !track.isEmpty {
            let (x, y, shown) = track[min(track.count - 1, max(0, Int((time * 60).rounded())))]
            if shown {
                // The hot spot is top-left based; Core Image is bottom-left.
                let placed = cursor.transformed(by: CGAffineTransform(
                    translationX: size.width * x - hotSpot.x,
                    y: size.height * (1 - y) - (cursor.extent.height - hotSpot.y)))
                frame = placed.composited(over: frame).cropped(to: bounds)
            }
        }
        let (scale, x, y) = VideoZoom.zoom(at: time, windows)
        if scale > 1.001 {
            let width = size.width / scale, height = size.height / scale
            // Fractions are top-left; Core Image is bottom-left.
            let crop = CGRect(x: min(max(0, size.width * x - width / 2), size.width - width),
                              y: min(max(0, size.height * (1 - y) - height / 2), size.height - height),
                              width: width, height: height)
            frame = frame.cropped(to: crop)
                .transformed(by: CGAffineTransform(translationX: -crop.minX, y: -crop.minY))
                .transformed(by: CGAffineTransform(scaleX: scale, y: scale))
                .cropped(to: bounds)
        }
        guard let backdrop, let mask else { return frame }
        if card.size != size {
            let scale = card.height / size.height
            frame = frame.applyingFilter("CILanczosScaleTransform", parameters: [
                kCIInputScaleKey: scale, kCIInputAspectRatioKey: card.width / size.width / scale
            ])
        }
        let placed = frame
            .transformed(by: CGAffineTransform(translationX: card.minX, y: card.minY))
            .applyingFilter("CIBlendWithAlphaMask", parameters: [kCIInputBackgroundImageKey: CIImage.empty(), kCIInputMaskImageKey: mask])
        return placed.composited(over: backdrop).cropped(to: CGRect(origin: .zero, size: canvasSize))
    }

    private static func rounded(_ rect: CGRect, radius: CGFloat, canvas: CGRect) -> CIImage {
        // NSImage rasterization follows display scale. The mask must instead
        // share the exact pixel coordinates of the encoded video.
        let shape = CIFilter.roundedRectangleGenerator()
        shape.extent = rect
        shape.radius = Float(radius)
        shape.color = .white
        return shape.outputImage?.cropped(to: canvas) ?? CIImage.empty()
    }
}

// MARK: - Transcript and captions

/// On-device transcript of a saved video: Text.md (which `capture_read`
/// returns, so agents can search what was said) and Captions.srt for
/// players and uploads. Runs in a detached job after the video is saved.
enum VideoTranscript {
    struct Cue: Equatable { var start: Double; var end: Double; var text: String }

    static func write(for movie: URL) async throws {
        guard #available(macOS 26.0, *) else { return }
        let folder = movie.deletingLastPathComponent()
        guard let cues = try await cues(for: movie) else { return }
        try text(cues).write(to: folder.appendingPathComponent("Text.md"), atomically: true, encoding: .utf8)
        try srt(cues).write(to: folder.appendingPathComponent("Captions.srt"), atomically: true, encoding: .utf8)
    }

    @available(macOS 26.0, *)
    static func cues(for movie: URL) async throws -> [Cue]? {
        guard movie.isFileURL, regular(movie) else { throw CaptureError.missingCapture }
        let asset = AVURLAsset(url: movie)
        guard try await !asset.loadTracks(withMediaType: .video).isEmpty else { throw CaptureError.invalidCommand }
        guard try await !asset.loadTracks(withMediaType: .audio).isEmpty else { return nil }
        guard let export = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetAppleM4A) else {
            throw CaptureError.badAudio
        }
        // A picked video may live in a read-only or shared folder.
        let scratch = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try privateFolder(scratch)
        defer { try? files.removeItem(at: scratch) }
        let audio = scratch.appendingPathComponent("audio.m4a")
        try await export.export(to: audio, as: .m4a)
        try Task.checkCancellation()
        return try await transcribe(audio)
    }

    /// Every word with its time, for editing a video by its text. Nil
    /// before macOS 26 or when nothing was said.
    static func words(in movie: URL) async throws -> [VideoWord]? {
        guard #available(macOS 26.0, *) else { return nil }
        let audio = movie.deletingLastPathComponent().appendingPathComponent(".words-\(UUID().uuidString).m4a")
        defer { try? files.removeItem(at: audio) }
        let asset = AVURLAsset(url: movie)
        guard try await !asset.loadTracks(withMediaType: .audio).isEmpty,
              let export = AVAssetExportSession(asset: asset, presetName: AVAssetExportPresetAppleM4A) else { return nil }
        try await export.export(to: audio, as: .m4a)
        var words = [VideoWord]()
        try await analyze(audio) { result in
            for run in result.text.runs {
                guard let range = run.audioTimeRange else { continue }
                let text = String(result.text[run.range].characters).trimmingCharacters(in: .whitespacesAndNewlines)
                if !text.isEmpty { words.append(VideoWord(start: range.start.seconds, end: range.end.seconds, text: text)) }
            }
        }
        return words.isEmpty ? nil : words.sorted { $0.start < $1.start }
    }

    @available(macOS 26.0, *)
    static func transcribe(_ url: URL) async throws -> [Cue] {
        var cues = [Cue]()
        try await analyze(url) { result in
            let text = String(result.text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
            if !text.isEmpty { cues.append(Cue(start: result.range.start.seconds, end: result.range.end.seconds, text: text)) }
        }
        return cues
    }

    @available(macOS 26.0, *)
    private static func analyze(_ url: URL, _ each: @escaping (SpeechTranscriber.Result) -> Void) async throws {
        var locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale.current)
        if locale == nil { locale = await SpeechTranscriber.supportedLocale(equivalentTo: Locale(identifier: "en-US")) }
        guard let locale else { throw CaptureError.unsupportedMac }
        let transcriber = SpeechTranscriber(locale: locale, transcriptionOptions: [], reportingOptions: [],
                                            attributeOptions: [.audioTimeRange])
        if let install = try await AssetInventory.assetInstallationRequest(supporting: [transcriber]) {
            try await install.downloadAndInstall()
        }
        let analyzer = SpeechAnalyzer(modules: [transcriber])
        let file = try AVAudioFile(forReading: url)
        let collected = Task {
            for try await result in transcriber.results { each(result) }
        }
        try await withTaskCancellationHandler {
            do {
                try Task.checkCancellation()
                if let end = try await analyzer.analyzeSequence(from: file) {
                    try await analyzer.finalizeAndFinish(through: end)
                } else {
                    await analyzer.cancelAndFinishNow()
                }
                try await collected.value
            } catch {
                collected.cancel()
                await analyzer.cancelAndFinishNow()
                throw error
            }
        } onCancel: {
            collected.cancel()
            Task { await analyzer.cancelAndFinishNow() }
        }
    }

    static func text(_ cues: [Cue], title: String = "Screen recording") -> String {
        guard !cues.isEmpty else { return "# Screen recording\n\nNo speech was heard.\n" }
        return "# \(title)\n\n" + cues.map { "**\(CallTranscript.clock($0.start))** \($0.text)" }.joined(separator: "\n\n") + "\n"
    }

    static func srt(_ cues: [Cue]) -> String {
        func stamp(_ seconds: Double) -> String {
            let millis = max(0, Int((seconds * 1000).rounded()))
            return String(format: "%02d:%02d:%02d,%03d", millis / 3_600_000, millis / 60_000 % 60, millis / 1000 % 60, millis % 1000)
        }
        return cues.enumerated().map { index, cue in
            "\(index + 1)\n\(stamp(cue.start)) --> \(stamp(max(cue.end, cue.start + 0.5)))\n\(cue.text)\n"
        }.joined(separator: "\n")
    }
}
