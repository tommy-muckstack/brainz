import AppKit

@MainActor private let desktop = Shelf()

@_cdecl("brainz_desktop")
@MainActor public func brainzDesktop(_ action: UInt32, _ bytes: UnsafePointer<UInt8>?, _ length: Int,
                                    _ register: @escaping @convention(c) (UInt32, UInt32, UInt32) -> Bool) -> Bool {
    guard Thread.isMainThread, (0...8192).contains(length) else { return false }
    let windows = desktop.windows
    switch action {
    case 0: windows.start(register)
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
    case 1000...: windows.shortcut(Int(action - 1000))
    default: return false
    }
    return true
}
