import AVFoundation
import FluidAudio
import Foundation

// brainz-speakers <audio file>
// Prints the voices in a recording as JSON:
//   {"segments":[{"speaker":"1","start":0.0,"end":4.2}, …], "voices":{"1":[256 floats], …}}
// Times are in seconds; each voice is its fingerprint, the duration-weighted
// mean of its segments' embeddings, normalized, for matching across calls.
// Runs on this Mac; the models download once, the audio never leaves.
// Prints empty lists when there is too little audio or the models can't load.

func samples(_ url: URL) throws -> [Float] {
    let file = try AVAudioFile(forReading: url)
    guard let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: 16_000, channels: 1, interleaved: false),
          let converter = AVAudioConverter(from: file.processingFormat, to: target) else { return [] }
    var result = [Float]()
    result.reserveCapacity(Int(Double(file.length) / file.processingFormat.sampleRate * 16_000))
    let chunk: AVAudioFrameCount = 32_768
    var done = false
    while !done {
        guard let output = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: chunk) else { break }
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { count, state in
            guard let input = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: count),
                  (try? file.read(into: input, frameCount: count)) != nil, input.frameLength > 0 else {
                state.pointee = .endOfStream
                return nil
            }
            state.pointee = .haveData
            return input
        }
        if let error { throw error }
        if let data = output.floatChannelData, output.frameLength > 0 {
            result.append(contentsOf: UnsafeBufferPointer(start: data[0], count: Int(output.frameLength)))
        }
        done = status == .endOfStream || status == .error || output.frameLength == 0
    }
    return result
}

struct Segment: Encodable { let speaker: String; let start: Double; let end: Double }
struct Output: Encodable { let segments: [Segment]; let voices: [String: [Float]] }

func emit(_ segments: [Segment], _ voices: [String: [Float]] = [:]) {
    let data = (try? JSONEncoder().encode(Output(segments: segments, voices: voices)))
        ?? Data(#"{"segments":[],"voices":{}}"#.utf8)
    FileHandle.standardOutput.write(data)
}

func fingerprints(_ segments: [TimedSpeakerSegment]) -> [String: [Float]] {
    var sums = [String: [Float]]()
    for segment in segments where !segment.embedding.isEmpty && segment.embedding.allSatisfy(\.isFinite) {
        let weight = max(0.1, segment.endTimeSeconds - segment.startTimeSeconds) * max(0.1, segment.qualityScore)
        var sum = sums[segment.speakerId] ?? [Float](repeating: 0, count: segment.embedding.count)
        guard sum.count == segment.embedding.count else { continue }
        for index in sum.indices { sum[index] += segment.embedding[index] * weight }
        sums[segment.speakerId] = sum
    }
    return sums.compactMapValues { sum in
        let length = sum.reduce(0) { $0 + $1 * $1 }.squareRoot()
        return length > 0 ? sum.map { $0 / length } : nil
    }
}

let arguments = CommandLine.arguments.dropFirst()
guard arguments.count == 1, let path = arguments.first else {
    FileHandle.standardError.write(Data("usage: brainz-speakers <audio file>\n".utf8))
    exit(2)
}
do {
    let audio = try samples(URL(fileURLWithPath: path))
    guard audio.count > 16_000 * 3 else { emit([]); exit(0) }
    let models = try await DiarizerModels.downloadIfNeeded()
    let manager = DiarizerManager()
    manager.initialize(models: models)
    let result = try manager.performCompleteDiarization(audio, sampleRate: 16_000)
    emit(result.segments.map {
        Segment(speaker: String($0.speakerId), start: Double($0.startTimeSeconds), end: Double($0.endTimeSeconds))
    }, fingerprints(result.segments))
} catch {
    FileHandle.standardError.write(Data("Speaker separation failed: \(error.localizedDescription)\n".utf8))
    emit([])
}
