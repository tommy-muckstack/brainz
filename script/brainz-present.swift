import AppKit
import SwiftUI

enum PresentationFit {
    static func frame(in area: CGRect) -> CGRect {
        let scale = min(area.width / 16, area.height / 9)
        let w = (16 * scale).rounded(.down), h = (9 * scale).rounded(.down)
        return CGRect(x: floor(area.midX - w / 2), y: floor(area.midY - h / 2), width: w, height: h)
    }
}

@MainActor
final class PresentationSession: ObservableObject {
    @Published var message = ""
    @Published var name = ""
    @Published var confirming = false
    @Published var live = false
    @Published var plan: Move<WindowTarget>?
    private var recovery: Move<WindowTarget>?
    private var worker: Process?
    private var channel: Pipe?
    weak var manager: WindowManager?

    func preview() {
        guard let manager, let target = manager.target, let frame = target.bounds,
              let area = WindowLayout.display(for: frame, in: manager.areas) else {
            cancel()
            return
        }
        let rect = PresentationFit.frame(in: area)
        name = [target.app.localizedName ?? "Window", target.window.title].filter { !$0.isEmpty }.joined(separator: " — ")
        plan = Move(target: target, before: frame, after: rect)
        manager.showOutline(rect)
    }

    func cancel() {
        manager?.outline(nil)
        plan = nil
    }

    func start() {
        guard let manager, !manager.presenting, let plan else { return }
        cancel()
        guard plan.target.bounds == plan.before, manager.target == plan.target,
              let area = WindowLayout.display(for: plan.before, in: manager.areas),
              PresentationFit.frame(in: area) == plan.after else {
            message = "Window changed. Choose it again."
            return
        }
        let missed = manager.perform([plan], remember: false, focus: plan.target)
        guard let actual = plan.target.bounds, actual != plan.before || Placement.close(actual, plan.after) else {
            message = "Couldn’t resize this window. Check access or try a different window."
            return
        }
        recovery = Move(target: plan.target, before: plan.before, after: actual)
        manager.presenting = true
        message = missed == 0 && Placement.close(actual, plan.after) ? "" : "This app limited the size. Check the fit before sharing."
    }

    func multiple() {
        guard let manager, !manager.presenting, let executable = Bundle.main.executableURL else { return }
        cancel()
        let child = Process(), pipe = Pipe()
        child.executableURL = executable.deletingLastPathComponent().appendingPathComponent("brainz-capture")
        child.arguments = ["present"]
        child.standardInput = pipe
        // Only regular document IDs may be offered from this Brainz process.
        let documents = NSApp.windows.filter { LiveWindow.document($0).bounds != nil }.prefix(64)
        child.environment = ["BRAINZ_DOCUMENTS": documents.map { String($0.windowNumber) }.joined(separator: ",")]
        child.terminationHandler = { [weak self] process in
            DispatchQueue.main.async {
                guard let self, self.worker === process else { return }
                self.worker = nil
                self.channel = nil
                self.live = false
                self.manager?.presenting = false
                self.message = process.terminationStatus == 0 ? "Presentation ended." :
                    "Presentation interrupted. Stop sharing in Meet or Zoom. You can still present one window."
            }
        }
        do {
            try child.run()
            worker = child
            channel = pipe
            live = true
            manager.presenting = true
            manager.shelf?.hide()
        } catch { message = "Couldn’t open the presentation controls. Try one window." }
    }

    func end() {
        guard let manager else { return }
        confirming = false
        if live {
            // Closing the sole writer also stops the helper if Brainz exits.
            try? channel?.fileHandleForWriting.close()
            return
        }
        defer { recovery = nil; manager.presenting = false }
        guard let recovery, let current = recovery.target.bounds, Placement.close(current, recovery.after) else {
            message = "Kept your changes. The window moved or closed."
            return
        }
        let frame = Placement.fit(recovery.before, in: manager.areas)
        let move = Move(target: recovery.target, before: current, after: frame)
        message = manager.perform([move], remember: false, focus: move.target) == 0
            ? "Previous layout restored." : "Couldn’t restore this window. Check access."
    }
}

struct PresentView: View {
    @ObservedObject var manager: WindowManager
    @ObservedObject var session: PresentationSession

    private func select(_ app: NSRunningApplication) {
        session.cancel()
        if let issue = manager.requestAccess([app]) {
            manager.select(app, automatic: true)
            session.message = issue
            return
        }
        manager.select(app)
        session.message = manager.titles.isEmpty ? "No resizable window. Exit full screen and try again." : ""
        session.preview()
    }

    var body: some View {
        VStack(spacing: 14) {
            if manager.presenting {
                Image(systemName: "display").font(.largeTitle).foregroundStyle(Color.accentColor)
                Text(session.live ? "Brainz Presentation" : "Choose this window in Meet or Zoom").font(Brand.font(13, .semibold))
                Text(session.live ? "Use the separate controls to preview, show or pause a window." : session.name)
                    .lineLimit(3).textSelection(.enabled)
                Text("Stop sharing in your meeting app before ending the presentation.").foregroundStyle(.secondary)
                if session.confirming {
                    Button("I stopped sharing · Restore layout") { session.end() }
                    Button("Cancel") { session.confirming = false }
                } else {
                    Button("End presentation") {
                        if session.live { session.end() } else { session.confirming = true }
                    }
                }
            } else {
                HStack {
                    Button("Back") { manager.presentationVisible = false }
                    Spacer()
                    Label("Present a window", systemImage: "display").font(Brand.font(13, .semibold))
                    Spacer()
                    Button("Retry") {
                        manager.refresh()
                        if let app = manager.selected { select(app) }
                    }
                }
                HStack {
                    Menu(manager.selected?.localizedName ?? "Choose app") {
                        ForEach(manager.apps, id: \.processIdentifier) { app in
                            Button(app.localizedName ?? "App") { select(app) }
                        }
                    }.frame(maxWidth: 145)
                    Menu(manager.selectedIndex.map { manager.titles[$0] } ?? "Choose window") {
                        ForEach(manager.titles.indices, id: \.self) { i in
                            Button(manager.titles[i]) { manager.chooseWindow(i); session.message = ""; session.preview() }
                        }
                    }.lineLimit(1)
                }
                ZStack {
                    RoundedRectangle(cornerRadius: 8).fill(Color.secondary.opacity(0.10))
                    RoundedRectangle(cornerRadius: 6).fill(Color.accentColor.opacity(0.16))
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(Color.accentColor, lineWidth: 1.5))
                        .frame(width: 128, height: 72)
                    Text("16:9").font(Brand.font(13, .semibold)).monospacedDigit()
                }.frame(width: 256, height: 80).accessibilityHidden(true)
                Text("Center at 16:9, then share this window in Meet or Zoom.").foregroundStyle(.secondary)
                Button("Fit window for sharing") { session.start() }
                    .buttonStyle(.borderedProminent).disabled(session.plan == nil)
                Divider()
                Button("Present multiple windows") { session.multiple() }
                Text("Preview and switch windows with Screen Recording access.")
                    .font(Brand.font(12)).foregroundStyle(.secondary)
            }
            if !session.message.isEmpty {
                Text(session.message).font(Brand.font(12))
                if session.message.hasPrefix("Allow access") { Button("Open Settings") { WindowAccess.settings() } }
            }
        }.multilineTextAlignment(.center)
            .onAppear { if !manager.presenting { manager.refresh(); session.preview() } }
            .onDisappear { session.cancel() }
            .onExitCommand { session.cancel(); manager.shelf?.hide() }
    }
}
