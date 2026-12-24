import AppKit

@MainActor private let desktop = Shelf()

@_cdecl("brainz_desktop")
@MainActor public func brainzDesktop(_ action: UInt32, _ bytes: UnsafePointer<UInt8>?, _ length: Int,
                                    _ register: @escaping @convention(c) (UInt32, UInt32, UInt32) -> Bool,
                                    _ receive: @escaping @convention(c) (UnsafePointer<UInt8>?, Int) -> Bool) -> Bool {
    guard Thread.isMainThread, (0...8192).contains(length) else { return false }
    let windows = desktop.windows
    switch action {
    case 0:
        SelectionService.shared.install(receive)
        windows.start(register)
    case 6: SelectionService.shared.returnFocus()
    case 7: return windows.presenting
    case 8:
        guard length == 2, let bytes, let source = AwakeSession.Source(rawValue: bytes[0]),
              bytes[1] <= 1 else { return false }
        desktop.awake.edit { $0.set(source, active: bytes[1] == 1) }
    case 1:
        windows.presentationVisible = false
        windows.projectVisible = false
        desktop.show()
    case 2...4:
        guard let bytes, let project = try? JSONDecoder().decode(ProjectScope.self, from: Data(bytes: bytes, count: length)),
              project.valid else { return false }
        windows.projects.handle(action, project)
    case 5:
        windows.projectVisible = false
        windows.presentationVisible = true
        desktop.tab = .windows
        desktop.show()
    case 9:
        guard let bytes, (1...128).contains(length) else { return false }
        desktop.useFont(String(decoding: UnsafeBufferPointer(start: bytes, count: length), as: UTF8.self))
    case 1000...: windows.shortcut(Int(action - 1000))
    default: return false
    }
    return true
}

@MainActor
final class SelectionService: NSObject {
    static let shared = SelectionService()
    typealias Deliver = @convention(c) (UnsafePointer<UInt8>?, Int) -> Bool
    private var deliver: Deliver?
    private var origin: NSRunningApplication?

    func install(_ callback: @escaping Deliver) {
        guard NSApp.servicesProvider == nil else { return }
        deliver = callback
        NSApp.servicesProvider = self
        NSUpdateDynamicServices()
    }

    func returnFocus() {
        if let origin, !origin.isTerminated { origin.activate(options: []) }
        origin = nil
    }

    @objc(useBrainzSelection:userData:error:)
    func useSelection(_ pasteboard: NSPasteboard, userData: String?, error: AutoreleasingUnsafeMutablePointer<NSString?>?) {
        guard let text = pasteboard.string(forType: .string),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !text.utf8.contains(0), text.utf8.count <= 32768 else {
            error?.pointee = "Select plain text up to 32 KB. Shorten the selection and try again."
            return
        }
        origin = NSWorkspace.shared.frontmostApplication
        if !Array(text.utf8).withUnsafeBufferPointer({ deliver?($0.baseAddress, $0.count) == true }) {
            error?.pointee = "Open Brainz and try Quick Actions again."
        }
    }
}

import NaturalLanguage

// Only the minimized candidate labels and the current query reach this call.
// Never request an asset download or fall back to a network provider.
@_cdecl("brainz_related_labels")
public func relatedLabels(_ bytes: UnsafePointer<UInt8>, _ count: Int) -> UInt32 {
    guard (1...8192).contains(count),
          let strings = try? JSONDecoder().decode([String].self, from: Data(bytes: bytes, count: count)),
          (2...13).contains(strings.count), let query = strings.first,
          NLLanguageRecognizer.dominantLanguage(for: query) == .english,
          let model = NLEmbedding.sentenceEmbedding(for: .english) else { return 0 }
    var result: UInt32 = 0
    for (index, label) in strings.dropFirst().enumerated() {
        let distance = model.distance(between: query, and: label, distanceType: .cosine)
        if distance.isFinite && distance >= 0 && distance < 0.23 { result |= 1 << index }
    }
    return result
}
