import AppKit

@MainActor
enum DemoDelivery {
    private static var running = false
    private static var pull: URL?
    private static var slack: URL?

    private static let defaults = UserDefaults(suiteName:"app.brainz.desktop.demo")
    private static func slackKey(_ id:String) -> String { "slack." + Evidence.digest(Data(id.utf8)) }
    private static func repoKey(_ login:String) -> String { "repository." + login.lowercased() }
    private static var progress: NSPanel?

    static func working(_ text:String?) {
        progress?.orderOut(nil)
        progress = nil
        guard let text else { return }
        let panel = NSPanel(contentRect:NSRect(x:0,y:0,width:328,height:72),styleMask:[.titled,.fullSizeContentView],backing:.buffered,defer:false)
        panel.titlebarAppearsTransparent = true
        panel.titleVisibility = .hidden
        panel.level = .modalPanel
        let spinner = NSProgressIndicator(frame:NSRect(x:20,y:24,width:24,height:24))
        spinner.style = .spinning
        spinner.startAnimation(nil)
        panel.contentView?.addSubview(spinner)
        let label = NSTextField(labelWithString:text)
        label.font = .systemFont(ofSize:14, weight:.medium)
        label.frame = NSRect(x:58,y:24,width:265,height:22)
        panel.contentView?.addSubview(label)
        panel.center()
        panel.orderFrontRegardless()
        progress = panel
    }

    static func settings(done:@escaping () -> Void) {
        guard !running else { done(); return }
        running = true
        Task { @MainActor in
            defer { running = false; done() }
            let choose = NSAlert()
            choose.window.level = .modalPanel
            choose.messageText = "Demo settings"
            choose.informativeText = "Choose where to save real drafts. Each destination stays on this Mac and is reviewed before use."
            choose.addButton(withTitle:"GitHub")
            choose.addButton(withTitle:"Slack")
            choose.addButton(withTitle:"Cancel")
            let choice = choose.runModal()
            if choice == .alertThirdButtonReturn { return }
            let github = choice == .alertFirstButtonReturn
            let alert = NSAlert()
            alert.window.level = .modalPanel
            let field = NSComboBox(frame:NSRect(x:0,y:0,width:390,height:28))
            let key:String
            working(github ? "Checking GitHub access…" : "Checking your Slack profile…")
            do {
                if github {
                    let login = try await DemoGitHub.account()
                    key = repoKey(login)
                    let repos = try await DemoGitHub.choices()
                    field.addItems(withObjectValues:repos.map(\.repository))
                    field.completes = true
                    field.placeholderString = "Choose or enter owner/repository"
                    alert.messageText = "GitHub  ·  @\(login)"
                    alert.informativeText = "Recent writable repositories. A new branch starts from the repository’s default branch. Clear the field to forget it."
                } else {
                    let profile = try await exchange(["step":"profile","settings":true])
                    guard let id = profile["id"] as? String, let name = profile["name"] as? String else { throw CaptureError.interrupted }
                    key = slackKey(id)
                    field.placeholderString = "Leave blank for your own DM"
                    alert.messageText = "Slack  ·  @\(name)"
                    alert.informativeText = "Paste a direct message link ending in /archives/D… or leave blank for this account’s own DM. Drafts are never sent."
                }
                working(nil)
                field.stringValue = defaults?.string(forKey:key) ?? ""
                alert.accessoryView = field
                alert.addButton(withTitle:"Save on this Mac")
                alert.addButton(withTitle:"Cancel")
                guard alert.runModal() == .alertFirstButtonReturn else { return }
                let value = field.stringValue.trimmingCharacters(in:.whitespacesAndNewlines)
                if value.isEmpty { defaults?.removeObject(forKey:key); return }
                if github {
                    guard validRepo(value) else { throw CaptureError.invalidCommand }
                    working("Checking repository…")
                    _ = try await DemoGitHub.target(value)
                    working(nil)
                } else if !validDM(value) { throw CaptureError.invalidCommand }
                defaults?.set(value,forKey:key)
            } catch {
                working(nil)
                let error = NSAlert()
                error.window.level = .modalPanel
                error.messageText = github ? "Check your GitHub CLI login and repository access." : "Check your Codex Slack connection and DM link."
                error.runModal()
            }
        }
    }


    static func present(image:Data,message:String,title:String) {
        guard !running, let preview = NSImage(data:image) else { return }
        running = true
        Task { @MainActor in
            defer { running = false }
            let options = NSAlert()
            options.window.level = .modalPanel
            options.messageText = "Choose your drafts"
            options.informativeText = "Check the connected accounts and review each draft before upload."
            let form = NSStackView()
            form.orientation = .vertical
            form.alignment = .leading
            form.spacing = 8
            let github = NSButton(checkboxWithTitle:"GitHub draft PR",target:nil,action:nil)
            github.state = pull == nil ? .on : .off
            github.isEnabled = pull == nil

            let dm = NSButton(checkboxWithTitle:"Unsent Slack draft with image",target:nil,action:nil)
            dm.state = slack == nil ? .on : .off
            dm.isEnabled = slack == nil
            for view in [github,dm] { form.addArrangedSubview(view) }
            form.addArrangedSubview(NSTextField(labelWithString:"Set defaults in Demo settings ⚙"))
            form.setFrameSize(form.fittingSize)
            options.accessoryView = form
            options.addButton(withTitle:"Review")
            options.addButton(withTitle:"Cancel")
            if pull == nil || slack == nil {
                guard options.runModal() == .alertFirstButtonReturn else { return }
            }
            var results: [String] = []
            if github.state == .on, pull == nil {
                do {
                    working("Checking GitHub…")
                    let login = try await DemoGitHub.account()
                    var repo = defaults?.string(forKey:repoKey(login)) ?? ""
                    if repo.isEmpty {
                        let chooser = NSAlert()
                        chooser.window.level = .modalPanel
                        chooser.messageText = "Select a repository · @\(login)"
                        let field = NSComboBox(frame:NSRect(x:0,y:0,width:360,height:28))
                        field.placeholderString = "Choose or enter owner/repository"
                        field.addItems(withObjectValues:try await DemoGitHub.choices().map(\.repository))
                        chooser.accessoryView = field
                        chooser.addButton(withTitle:"Review")
                        chooser.addButton(withTitle:"Skip GitHub")
                        working(nil)
                        if chooser.runModal() == .alertFirstButtonReturn { repo = field.stringValue }
                    }
                    if !repo.isEmpty {
                        guard validRepo(repo) else { throw CaptureError.invalidCommand }
                        working("Verifying permissions…")
                        let target = try await DemoGitHub.target(repo)
                        working(nil)
                        if Evidence.confirm("Create a draft PR in \(repo)?",
                            "@\(login) · \(target.visibility) · base \(target.branch)\n[Brainz demo] \(title)\nCreate a new branch with a sample checkout.html and this PNG under examples/brainz-demo/. Repository readers can see them. CI may run.",
                            "Create draft PR", image:preview) {
                            working("Creating GitHub draft…")
                            pull = try await DemoGitHub.create(target:target,account:login,image:image,title:title)
                            working(nil)
                        }
                    }
                } catch {
                    working(nil)
                    results.append("PR unconfirmed. Check GitHub access and look for a brainz-demo branch or PR before retrying.")
                }
            }
            if dm.state == .on, slack == nil {
                do {
                    working("Checking your Slack profile…")
                    let profile = try await exchange(["step":"profile"])
                    guard let id = profile["id"] as? String, let name = profile["name"] as? String else { throw CaptureError.interrupted }
                    working(nil)
                    let link = defaults?.string(forKey:slackKey(id)) ?? ""
                    guard validDM(link) else { throw CaptureError.invalidCommand }
                    let target = link.isEmpty ? "Your DM · @\(name) (\(id))" : "\(link)\nSigned in as @\(name)"
                    let body = "[Brainz demo] " + message + (pull.map { "\n\($0.absoluteString)" } ?? "")
                    if Evidence.confirm("Save an unsent Slack draft?", "\(target)\n\n\(body)\n\nUpload this PNG privately and attach it to the draft.", "Save draft",image:preview) {
                        working("Saving your unsent draft…")
                        let response = try await exchange(["step":"upload","size":image.count,"dm":link])
                        guard let address = response["url"] as? String, let url = URL(string:address),
                              url.scheme == "https", url.host == "files.slack.com", url.user == nil,
                              url.password == nil, url.port == nil else { throw CaptureError.interrupted }
                        var request = URLRequest(url:url)
                        request.httpMethod = "POST"
                        request.httpBody = image
                        request.setValue("application/octet-stream",forHTTPHeaderField:"Content-Type")
                        _ = try await EvidenceUpload().transfer(request)
                        let result = try await exchange(["step":"draft","message":body])
                        if result["exists"] as? Bool == true {
                            results.append("A draft already exists. It was left in place. The image may remain in your private files.")
                        } else if let text = result["link"] as? String, let url = URL(string:text), url.scheme == "slack" {
                            slack = url
                        } else { throw CaptureError.interrupted }
                    }
                } catch {
                    results.append("Slack draft unconfirmed. Check your Codex Slack connection, private files and Drafts & Sent before retrying.")
                }
                working(nil)
            }
            if let pull { results.append("Draft PR · \(pull.absoluteString)") }
            if slack != nil { results.append("Slack draft saved with its image. Nothing sent.") }
            guard !results.isEmpty else { return }
            let summary = NSAlert()
            summary.window.level = .modalPanel
            summary.messageText = "Draft review"
            summary.informativeText = results.joined(separator:"\n\n")
            summary.addButton(withTitle:"Done")
            var links: [URL] = []
            if let pull { summary.addButton(withTitle:"Open PR"); links.append(pull) }
            if let slack { summary.addButton(withTitle:"Open Slack"); links.append(slack) }
            let index = summary.runModal().rawValue - NSApplication.ModalResponse.alertSecondButtonReturn.rawValue
            if links.indices.contains(index) { NSWorkspace.shared.open(links[index]) }
        }
    }

    #if CAPTURE_TEST
    static func checkSettings() {
        precondition(slackKey("U12345678") != slackKey("U98765432"))
        precondition(repoKey("first") != repoKey("second"))
        precondition(repoKey("DEMO") == repoKey("demo"))
        precondition(validDM(""))
        let name = "app.brainz.test." + UUID().uuidString
        let settings = UserDefaults(suiteName:name)
        defer { settings?.removePersistentDomain(forName:name) }
        settings?.set("example/checkout",forKey:repoKey("first"))
        let reopened = UserDefaults(suiteName:name)
        precondition(reopened?.string(forKey:repoKey("first")) == "example/checkout")
        precondition(reopened?.string(forKey:repoKey("second")) == nil)
    }
    #endif

    static func validRepo(_ repo:String) -> Bool {
        repo.range(of:#"^[a-zA-Z0-9][a-zA-Z0-9-]{0,38}/[a-zA-Z0-9_-][a-zA-Z0-9._-]{0,99}\z"#,options:.regularExpression) != nil
    }

    static func validDM(_ link:String) -> Bool {
        link.isEmpty || link.range(of:#"^https://[A-Za-z0-9-]+\.slack\.com/archives/D[A-Z0-9]{8,19}/?\z"#,options:.regularExpression) != nil
    }

    private static func exchange(_ request:JSONObject) async throws -> JSONObject {
        guard ProcessInfo.processInfo.environment["BRAINZ_DEMO_PIPE"] == "1" else { throw CaptureError.interrupted }
        let bytes = try JSONSerialization.data(withJSONObject:request)
        let reply = try await Task.detached {
            try FileHandle.standardOutput.write(contentsOf:bytes + Data([10]))
            guard let line = readLine() else { throw CaptureError.interrupted }
            return Data(line.utf8)
        }.value
        guard let response = try JSONSerialization.jsonObject(with:reply) as? JSONObject, response["error"] == nil else { throw CaptureError.interrupted }
        return response
    }
}

