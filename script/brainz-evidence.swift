import AppKit
import CryptoKit
import Security
import ScreenCaptureKit

typealias JSONObject = [String: Any]

enum Evidence {
    static let tools: [JSONObject] = {
        func choice(_ values: [String]) -> JSONObject { ["type":"string", "enum":values] }
        func object(_ properties: JSONObject, _ required: [String]) -> JSONObject {
            ["type":"object", "additionalProperties":false, "properties":properties, "required":required]
        }
        func tool(_ name: String, _ description: String, _ schema: JSONObject) -> JSONObject {
            ["name":name, "description":description, "inputSchema":schema]
        }
        let id = ["type":"string","format":"uuid"]
        let coordinate: JSONObject = ["type":"integer","minimum":0,"maximum":8192]
        let mark = object(["side":choice(["before","after"]), "kind":choice(["box","arrow","redact"]),
                           "x":coordinate, "y":coordinate, "width":coordinate, "height":coordinate,
                           "label":["type":"string","maxLength":48]],
                          ["side","kind","x","y","width","height"])
        return [
            tool("evidence_capture", "Capture one selected region, or supply bundle for a confirmed single app window. Returns local screenshot ID and pixel dimensions. Wait for each result.",
                 object(["phase":choice(["before","after"]), "bundle":["type":"string","maxLength":160]], ["phase"])),
            tool("evidence_markup", "Render a new PNG from screenshot IDs. Optional before for side-by-side. Coordinates in original pixels from top left. Arrows point to bottom right of the rectangle. Redactions are opaque. Without marks, a matching pair highlights changed bounds.",
                 object(["before":id,"after":id,"marks":["type":"array","maxItems":16,"items":mark]], ["after"])),
            tool("evidence_copy", "Preview and copy a rendered PNG for manual paste into a PR or Slack draft. Never sends or uploads.",
                 object(["id":id], ["id"])),
            tool("evidence_attach", "Preview and ask the user to upload one rendered PNG to an existing Jira Cloud or Linear issue. Use evidence_markup first. Jira setup opens locally if needed. Requires exact issue key. Never ask for credentials or retry an uncertain upload.",
                 object(["id":id, "destination":choice(["jira","linear"]), "issue":["type":"string","pattern":"^[A-Z][A-Z0-9_]{0,30}-[1-9][0-9]{0,10}$"]], ["id","destination","issue"]))
        ]
    }()

    static func valid(_ input: JSONObject, _ schema: JSONObject) -> Bool {
        guard let properties = schema["properties"] as? JSONObject, let required = schema["required"] as? [String],
              required.allSatisfy({ input[$0] != nil }) else { return false }
        for (name, value) in input {
            guard let rule = properties[name] as? JSONObject else { return false }
            switch rule["type"] as? String {
            case "array":
                guard let marks = value as? [JSONObject], marks.count <= 16,
                      let item = rule["items"] as? JSONObject, marks.allSatisfy({ valid($0, item) }) else { return false }
            case "integer":
                guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID(),
                      let integer = value as? Int, (0...8192).contains(integer) else { return false }
            case "string":
                guard let text = value as? String, text.rangeOfCharacter(from: .controlCharacters) == nil else { return false }
                if let choices = rule["enum"] as? [String], !choices.contains(text) { return false }
                if let length = rule["maxLength"] as? Int, text.count > length || text.utf8.count > length * 4 { return false }
                if let pattern = rule["pattern"] as? String, text.range(of: pattern, options: .regularExpression) == nil { return false }
                if rule["format"] as? String == "uuid", UUID(uuidString: text) == nil { return false }
            default: return false
            }
        }
        return true
    }

    static func png(_ image: CGImage) throws -> Data {
        guard let bytes = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]),
              bytes.count <= 32_000_000 else { throw CaptureError.invalidCommand }
        return bytes
    }

    static func digest(_ bytes: Data) -> String {
        SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
    }

    static func read(_ url: URL) throws -> Data {
        // Darwin exposes temporary folders through the system /var symlink.
        let path = url.path.hasPrefix("/var/") ? "/private" + url.path : url.path
        let descriptor = open(path, O_RDONLY | O_NOFOLLOW_ANY | O_NONBLOCK)
        guard descriptor >= 0 else { throw CaptureError.missingCapture }
        let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        defer { try? file.close() }
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG, info.st_nlink == 1,
              (1...32_000_000).contains(info.st_size),
              let data = try file.read(upToCount: Int(info.st_size)), data.count == info.st_size else {
            throw CaptureError.missingCapture
        }
        return data
    }

    static func image(_ bytes: Data) throws -> CGImage {
        guard let source = CGImageSourceCreateWithData(bytes as CFData, nil),
              CGImageSourceGetType(source) as String? == "public.png",
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? JSONObject,
              let width = properties[kCGImagePropertyPixelWidth as String] as? Int,
              let height = properties[kCGImagePropertyPixelHeight as String] as? Int,
              (1...8192).contains(width), (1...8192).contains(height), width * height <= 24_000_000,
              let result = CGImageSourceCreateImageAtIndex(source, 0, nil) else { throw CaptureError.invalidCommand }
        return result
    }

    static func source(_ root: URL, _ id: UUID, rendered: Bool = false) throws -> Data {
        guard try load(root, id).kind == .screenshot else { throw CaptureError.invalidCommand }
        let folder = root.appendingPathComponent(id.uuidString)
        let bytes = try read(folder.appendingPathComponent(Kind.screenshot.file))
        if rendered {
            guard try read(folder.appendingPathComponent("Rendered.sha256")) == Data(digest(bytes).utf8) else {
                throw CaptureError.missingCapture
            }
        }
        return bytes
    }

    static func save(_ root: URL, _ bytes: Data, phase: String) throws -> JSONObject {
        let size = try image(bytes)
        let entry = Entry(id: UUID(), kind: .screenshot, captured: formatter.string(from: Date()))
        let folder = root.appendingPathComponent(entry.id.uuidString)
        try privateFolder(folder)
        try bytes.write(to: folder.appendingPathComponent(entry.kind.file), options: .withoutOverwriting)
        if phase == "rendered" {
            try Data(digest(bytes).utf8).write(to: folder.appendingPathComponent("Rendered.sha256"), options: .withoutOverwriting)
        }
        try JSONEncoder().encode(entry).write(to: folder.appendingPathComponent("capture.json"), options: .withoutOverwriting)
        return ["id":entry.id.uuidString, "width":size.width, "height":size.height, "sha256":digest(bytes),"status":phase]
    }

    @MainActor static func confirm(_ title: String, _ message: String, _ action: String, image: NSImage? = nil) -> Bool {
        let alert = NSAlert()
        alert.window.level = .modalPanel
        alert.messageText = title
        alert.informativeText = message
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\r"
        alert.addButton(withTitle: action).keyEquivalent = ""
        if let image {
            let scroll = NSScrollView(frame: NSRect(x: 0, y: 0, width: 580, height: 350))
            scroll.hasVerticalScroller = true
            scroll.hasHorizontalScroller = true
            scroll.allowsMagnification = true
            let view = NSImageView(frame: NSRect(origin:.zero, size:image.size))
            view.image = image
            scroll.documentView = view
            scroll.minMagnification = min(1, 560/image.size.width, 330/image.size.height)
            scroll.maxMagnification = 4
            scroll.magnification = scroll.minMagnification
            alert.accessoryView = scroll
        }
        NSApp.activate(ignoringOtherApps: true)
        return alert.runModal() == .alertSecondButtonReturn
    }

    @MainActor static func capture(_ bundle: String?, phase: String) async throws -> Data? {
        if let bundle {
            guard #available(macOS 14.0, *) else { throw CaptureError.unsupportedMac }
            let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
            let windows = content.windows.filter { $0.windowLayer == 0 && $0.owningApplication?.bundleIdentifier == bundle }
            guard windows.count == 1, let window = windows.first, let owner = window.owningApplication else { return nil }
            guard confirm("Capture \(owner.applicationName)?", "\(phase.capitalized) · \(window.title ?? bundle)\nOnly this window will be saved locally.", "Capture window") else { return nil }
            let filter = SCContentFilter(desktopIndependentWindow: window)
            let config = SCStreamConfiguration()
            config.width = Int(window.frame.width * CGFloat(filter.pointPixelScale))
            config.height = Int(window.frame.height * CGFloat(filter.pointPixelScale))
            config.showsCursor = false
            return try png(await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config))
        }
        let directory = files.temporaryDirectory.resolvingSymlinksInPath().appendingPathComponent(UUID().uuidString)
        try privateFolder(directory)
        defer { try? files.removeItem(at: directory) }
        let url = directory.appendingPathComponent("Region.png")
        guard try await screenshot(url, extractText:false) else { return nil }
        return try read(url)
    }

    static func bitmap(_ width: Int, _ height: Int) throws -> CGContext {
        guard width <= 8192, height <= 8192, width * height <= 24_000_000,
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data:nil, width:width, height:height, bitsPerComponent:8,
                                      bytesPerRow:width*4, space:space, bitmapInfo:CGImageAlphaInfo.noneSkipLast.rawValue)
        else { throw CaptureError.invalidCommand }
        context.setFillColor(CGColor(gray:1, alpha:1))
        context.fill(CGRect(x:0, y:0, width:width, height:height))
        return context
    }

    static func difference(_ a: CGImage, _ b: CGImage) throws -> CGRect? {
        guard a.width == b.width, a.height == b.height else { return nil }
        let left = try bitmap(a.width,a.height), right = try bitmap(a.width,a.height)
        let bounds = CGRect(x:0,y:0,width:a.width,height:a.height)
        left.draw(a,in:bounds)
        right.draw(b,in:bounds)
        guard let lhs = left.data?.assumingMemoryBound(to: UInt32.self),
              let rhs = right.data?.assumingMemoryBound(to: UInt32.self) else { return nil }
        return withExtendedLifetime((left,right)) {
            var minX = a.width, minY = a.height, maxX = -1, maxY = -1
            for i in 0..<(a.width*a.height) where lhs[i] != rhs[i] {
                let x = i % a.width, y = i / a.width
                minX = min(minX,x)
                minY = min(minY,y)
                maxX = max(maxX,x)
                maxY = max(maxY,y)
            }
            guard maxX >= minX else { return nil }
            let rect = CGRect(x:minX,y:minY,width:maxX-minX+1,height:maxY-minY+1)
            return rect.insetBy(dx:-6,dy:-6).intersection(bounds)
        }
    }

    @MainActor static func render(before: CGImage?, after: CGImage, marks: [JSONObject]) throws -> Data {
        let gap = 16, header = 52
        let offset = before.map { $0.width + gap } ?? 0
        let width = offset + after.width
        let height = max(before?.height ?? 0, after.height)
        let context = try bitmap(width, height + header)
        context.setFillColor(CGColor(gray:0.11, alpha:1))
        context.fill(CGRect(x:0,y:0,width:width,height:height + header))
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext:context, flipped:false)
        let coral = NSColor(srgbRed:1, green:0.34, blue:0.23, alpha:1)
        func label(_ text: String, _ rect: CGRect, _ color: NSColor) {
            let style = NSMutableParagraphStyle()
            style.lineBreakMode = .byTruncatingTail
            (text as NSString).draw(in:rect, withAttributes:[.foregroundColor:color,
                .font:NSFont.systemFont(ofSize:18,weight:.semibold),.paragraphStyle:style])
        }
        func draw(_ image: CGImage, _ side: String, _ origin: Int) throws {
            context.saveGState()
            defer { context.restoreGState() }
            context.translateBy(x:CGFloat(origin),y:CGFloat(height-image.height))
            let bounds = CGRect(x:0,y:0,width:image.width,height:image.height)
            context.draw(image,in:bounds)
            label(side.capitalized, CGRect(x:14,y:bounds.height+11,width:max(1,bounds.width-20),height:28),
                  side == "before" ? .white : NSColor(srgbRed:0.98,green:0.82,blue:0.41,alpha:1))
            context.clip(to:bounds)
            context.setStrokeColor(coral.cgColor)
            context.setLineWidth(4)
            context.setLineJoin(.round)
            if let before, marks.isEmpty, side == "after", let diff = try difference(before,after) {
                let rect = CGRect(x:diff.minX,y:bounds.height-diff.maxY,width:diff.width,height:diff.height)
                context.stroke(rect)
            }
            for redact in [true,false] {
                for mark in marks where mark["side"] as? String == side && ((mark["kind"] as? String == "redact") == redact) {
                    guard let x = mark["x"] as? Int, let y = mark["y"] as? Int, let w = mark["width"] as? Int,
                          let h = mark["height"] as? Int, w > 0, h > 0, x >= 0, y >= 0,
                          x+w <= image.width, y+h <= image.height else { throw CaptureError.invalidCommand }
                    let rect = CGRect(x:x,y:image.height-y-h,width:w,height:h)
                    if redact {
                        context.setFillColor(CGColor(gray:0, alpha:1))
                        context.fill(rect)
                        continue
                    }
                    if mark["kind"] as? String == "arrow" {
                        let angle = atan2(rect.height,rect.width)
                        let tip = CGPoint(x:rect.maxX,y:rect.minY)
                        context.move(to:CGPoint(x:rect.minX,y:rect.maxY))
                        context.addLine(to:tip)
                        for delta: CGFloat in [-0.52,0.52] {
                            context.move(to:tip)
                            context.addLine(to:CGPoint(x:tip.x-16*cos(angle+delta),y:tip.y+16*sin(angle+delta)))
                        }
                        context.strokePath()
                    } else {
                        context.stroke(rect)
                    }
                    if let text = mark["label"] as? String, !text.isEmpty {
                        let size = (text as NSString).size(withAttributes:[.font:NSFont.systemFont(ofSize:18,weight:.semibold)])
                        let tagWidth = min(bounds.width,ceil(size.width)+22)
                        let tag = CGRect(x:min(rect.minX,bounds.width-tagWidth),y:min(rect.maxY,bounds.height-31),width:tagWidth,height:31)
                        context.setFillColor(coral.cgColor)
                        context.fill(tag)
                        label(text,tag.insetBy(dx:8,dy:4),.black)
                    }
                }
            }
        }
        if let before { try draw(before,"before",0) }
        else if marks.contains(where: { $0["side"] as? String == "before" }) { throw CaptureError.invalidCommand }
        try draw(after,"after",offset)
        guard let output = context.makeImage() else { throw CaptureError.invalidCommand }
        return try png(output)
    }

    @MainActor static func perform(_ root: URL, _ name: String, _ args: JSONObject) async throws -> JSONObject {
        guard let schema = tools.first(where: { $0["name"] as? String == name })?["inputSchema"] as? JSONObject,
              valid(args,schema) else { throw CaptureError.invalidCommand }
        func identifier(_ key: String) throws -> UUID {
            guard let value = args[key] as? String, let id = UUID(uuidString:value) else { throw CaptureError.invalidCommand }
            return id
        }
        if name == "evidence_capture", let phase = args["phase"] as? String {
            guard let data = try await capture(args["bundle"] as? String, phase:phase) else {
                return ["status":"cancelled_or_ambiguous"]
            }
            return try save(root,data,phase:phase)
        }
        if name == "evidence_markup" {
            let after = try identifier("after")
            let before = args["before"] == nil ? nil : try identifier("before")
            guard before != after else { throw CaptureError.invalidCommand }
            let result = try render(before: before.map { try image(source(root,$0)) },
                after:image(source(root,after)),marks:args["marks"] as? [JSONObject] ?? [])
            return try save(root,result,phase:"rendered")
        }
        let data = try source(root,identifier("id"),rendered:true)
        if name == "evidence_copy" {
            let preview = NSImage(cgImage:try image(data),size:.zero)
            guard confirm("Copy this image?", "Paste it into a draft or pull request yourself. Nothing will be sent.", "Copy image", image:preview) else { return ["status":"cancelled"] }
            NSPasteboard.general.clearContents()
            guard NSPasteboard.general.setData(data,forType:.png) else { throw CaptureError.interrupted }
            return ["status":"copied_for_manual_paste"]
        }
        guard name == "evidence_attach", let issue = args["issue"] as? String,
              let destination = args["destination"] as? String else { throw CaptureError.invalidCommand }
        return await EvidenceUpload().submit(data, destination, issue)
    }
}


struct JiraAccount: Codable {
    let host: String
    let email: String
    let token: String

    static func site(_ input: String) -> String? {
        var host = input.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if host.hasPrefix("https://") { host.removeFirst(8) }
        if host.hasSuffix("/") { host.removeLast() }
        guard host.range(of: #"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.atlassian\.net\z"#,
                         options: .regularExpression) != nil else { return nil }
        return host
    }

    private static var key: [String:Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.brainz.desktop.capture.jira",
         kSecAttrAccount as String: "attachments",
         kSecAttrSynchronizable as String: false]
    }

    static func load() throws -> JiraAccount? {
        var query = key
        query[kSecReturnData as String] = true
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = item as? Data else { throw CaptureError.permissionDenied }
        return try JSONDecoder().decode(Self.self, from: data)
    }

    private func save() throws {
        let value: [String:Any] = [kSecValueData as String: try JSONEncoder().encode(self),
                                   kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
        var status = SecItemUpdate(Self.key as CFDictionary, value as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(Self.key.merging(value) { _, new in new } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw CaptureError.permissionDenied }
    }

    @MainActor static func settings(existing: JiraAccount?) throws -> JiraAccount? {
        // The accessory helper has no Edit menu, so standard paste shortcuts
        // would otherwise be unavailable in the secure token field.
        let menu = NSMenu()
        let edit = NSMenu(title: "Edit")
        for (title, selector, key) in [("Cut", #selector(NSText.cut(_:)), "x"),
                                       ("Copy", #selector(NSText.copy(_:)), "c"),
                                       ("Paste", #selector(NSText.paste(_:)), "v"),
                                       ("Select All", #selector(NSText.selectAll(_:)), "a")] {
            edit.addItem(withTitle: title, action: selector, keyEquivalent: key)
        }
        menu.addItem(withTitle: "Edit", action: nil, keyEquivalent: "").submenu = edit
        NSApp.mainMenu = menu
        let alert = NSAlert()
        alert.messageText = "Jira screenshot attachments"
        alert.informativeText = "Create a Jira token with write:attachment:jira, read:attachment:jira, read:user:jira and read:avatar:jira. It stays in Keychain on this Mac. Review every image before upload."
        let site = NSTextField(string: existing?.host ?? "")
        let email = NSTextField(string: existing?.email ?? "")
        let token = NSSecureTextField()
        site.placeholderString = "your-team.atlassian.net"
        email.placeholderString = "Atlassian account email"
        token.placeholderString = existing == nil ? "Scoped API token" : "New API token to replace saved settings"
        let fields = NSStackView()
        fields.orientation = .vertical
        fields.alignment = .leading
        fields.spacing = 8
        for field in [site, email, token] {
            field.bezelStyle = .roundedBezel
            fields.addArrangedSubview(field)
            field.widthAnchor.constraint(equalToConstant: 364).isActive = true
        }
        let link = NSTextField(labelWithString: "")
        link.allowsEditingTextAttributes = true
        link.isSelectable = true
        link.attributedStringValue = NSAttributedString(string: "Manage Atlassian API tokens ↗",
            attributes: [.link: "https://id.atlassian.com/manage-profile/security/api-tokens"])
        fields.addArrangedSubview(link)
        fields.frame.size = fields.fittingSize
        alert.accessoryView = fields
        alert.addButton(withTitle: "Cancel").keyEquivalent = "\u{1b}"
        alert.addButton(withTitle: "Save").keyEquivalent = "\r"
        if existing != nil { alert.addButton(withTitle: "Remove").hasDestructiveAction = true }
        alert.window.initialFirstResponder = site
        NSApp.activate(ignoringOtherApps: true)
        while true {
            switch alert.runModal() {
            case .alertSecondButtonReturn:
                let address = email.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                let secret = token.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
                guard let host = Self.site(site.stringValue),
                      address.range(of: #"^[^\s@:]+@[^\s@:]+\z"#, options: .regularExpression) != nil,
                      !secret.isEmpty else {
                    alert.informativeText = "Enter a site such as team.atlassian.net, your email and an API token."
                    continue
                }
                let account = JiraAccount(host: host, email: address, token: secret)
                try account.save()
                return account
            case .alertThirdButtonReturn where existing != nil:
                guard SecItemDelete(key as CFDictionary) == errSecSuccess else { throw CaptureError.permissionDenied }
                return nil
            default: return nil
            }
        }
    }

    @MainActor static func configure() {
        do { _ = try settings(existing: load()) }
        catch {
            let alert = NSAlert()
            alert.messageText = "Can’t access Jira settings"
            alert.informativeText = "Unlock your login keychain and try again."
            alert.runModal()
        }
    }
}

final class EvidenceUpload: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func transfer(_ request: URLRequest) async throws -> Data {
        let config = URLSessionConfiguration.ephemeral
        config.httpCookieStorage = nil
        config.urlCredentialStorage = nil
        config.timeoutIntervalForResource = 45
        let session = URLSession(configuration:config,delegate:self,delegateQueue:nil)
        defer { session.finishTasksAndInvalidate() }
        let (data,response) = try await session.data(for:request)
        guard let http = response as? HTTPURLResponse else { throw CaptureError.interrupted }
        if http.statusCode == 401 || http.statusCode == 403 { throw CaptureError.permissionDenied }
        guard (200..<300).contains(http.statusCode) else { throw CaptureError.interrupted }
        return data
    }

    static func jira(host:String, issue:String, email:String, token:String, image:Data, cloudID: UUID? = nil) throws -> URLRequest {
        let base = cloudID.map { "https://api.atlassian.com/ex/jira/\($0.uuidString.lowercased())" } ?? "https://\(host)"
        guard JiraAccount.site(host) == host,
              issue.range(of:#"^[A-Z][A-Z0-9_]{0,30}-[1-9][0-9]{0,10}\z"#,options:.regularExpression) != nil,
              let url = URL(string:"\(base)/rest/api/3/issue/\(issue)/attachments"),
              !email.isEmpty, !token.isEmpty else { throw CaptureError.invalidCommand }
        var request = URLRequest(url:url)
        request.httpMethod = "POST"
        let boundary = UUID().uuidString
        request.setValue("Basic " + Data("\(email):\(token)".utf8).base64EncodedString(), forHTTPHeaderField:"Authorization")
        request.setValue("no-check",forHTTPHeaderField:"X-Atlassian-Token")
        request.setValue("multipart/form-data; boundary=\(boundary)",forHTTPHeaderField:"Content-Type")
        var body = Data("--\(boundary)\r\nContent-Disposition: form-data; name=\"file\"; filename=\"Brainz-review.png\"\r\nContent-Type: image/png\r\n\r\n".utf8)
        body.append(image)
        body.append(Data("\r\n--\(boundary)--\r\n".utf8))
        request.httpBody = body
        return request
    }

    func linear(_ query:String, _ variables:JSONObject, _ key:String) async throws -> JSONObject {
        guard let url = URL(string:"https://api.linear.app/graphql") else { throw CaptureError.invalidCommand }
        var request = URLRequest(url:url)
        request.httpMethod = "POST"
        request.setValue("application/json",forHTTPHeaderField:"Content-Type")
        request.setValue(key,forHTTPHeaderField:"Authorization")
        request.httpBody = try JSONSerialization.data(withJSONObject:["query":query,"variables":variables])
        let response = try await transfer(request)
        guard let json = try JSONSerialization.jsonObject(with:response) as? JSONObject, json["errors"] == nil,
              let data = json["data"] as? JSONObject else { throw CaptureError.interrupted }
        return data
    }

    func sendLinear(_ data:Data, _ key:String, _ id:String) async throws {
        let result = try await linear(#"mutation($size:Int!) { fileUpload(contentType:"image/png",name:"Brainz-review.png",size:$size) { success uploadFile { uploadUrl assetUrl headers { key value } } } }"#, ["size":data.count],key)
        guard let upload = result["fileUpload"] as? JSONObject, upload["success"] as? Bool == true,
              let file = upload["uploadFile"] as? JSONObject, let address = file["uploadUrl"] as? String,
              let url = URL(string:address), url.scheme == "https", let host = url.host,
              (host == "storage.googleapis.com" || host.hasSuffix(".storage.googleapis.com") || host.hasSuffix(".linear.app")),
              let asset = file["assetUrl"] as? String, URL(string:asset)?.scheme == "https",
              let headers = file["headers"] as? [[String:String]] else { throw CaptureError.interrupted }
        var request = URLRequest(url:url)
        request.httpMethod = "PUT"
        request.httpBody = data
        request.setValue("image/png", forHTTPHeaderField:"Content-Type")
        request.setValue("public, max-age=31536000",forHTTPHeaderField:"Cache-Control")
        for header in headers {
            guard let name = header["key"], let value = header["value"],
                  !["authorization","cookie","host"].contains(name.lowercased()) else { throw CaptureError.interrupted }
            request.setValue(value,forHTTPHeaderField:name)
        }
        _ = try await transfer(request)
        let linked = try await linear(#"mutation($input:AttachmentCreateInput!) { attachmentCreate(input:$input) { success } }"#,
                                      ["input":["issueId":id,"url":asset,"title":"Brainz review"]],key)
        guard (linked["attachmentCreate"] as? JSONObject)?["success"] as? Bool == true else { throw CaptureError.interrupted }
    }

    @MainActor static func submitJira(
        data: Data, issue: String, account: JiraAccount, scoped: Bool,
        approve: (String, String, NSImage) -> Bool,
        send: (URLRequest) async throws -> Data
    ) async -> JSONObject {
        var attempted = false
        do {
            guard JiraAccount.site(account.host) == account.host,
                  issue.range(of: #"^[A-Z][A-Z0-9_]{0,30}-[1-9][0-9]{0,10}\z"#, options: .regularExpression) != nil,
                  !account.email.isEmpty, !account.token.isEmpty else { return ["status":"configure_jira"] }
            let preview = NSImage(cgImage: try Evidence.image(data), size: .zero)
            let message = "\(account.host) · \(account.email)\nAnyone with ticket access may see this image. Zoom to check redactions."
            guard approve("Attach screenshot to \(issue)?", message, preview) else { return ["status":"cancelled"] }
            var cloudID: UUID?
            if scoped {
                guard let url = URL(string: "https://\(account.host)/_edge/tenant_info") else { throw CaptureError.invalidCommand }
                let tenant = try await send(URLRequest(url: url))
                guard let result = try JSONSerialization.jsonObject(with: tenant) as? JSONObject,
                      let raw = result["cloudId"] as? String, let id = UUID(uuidString: raw) else { throw CaptureError.interrupted }
                cloudID = id
            }
            let request = try jira(host: account.host, issue: issue, email: account.email, token: account.token,
                                   image: data, cloudID: cloudID)
            attempted = true
            let response = try await send(request)
            guard let files = try JSONSerialization.jsonObject(with: response) as? [JSONObject], files.count == 1,
                  let raw = files.first?["id"], CFGetTypeID(raw as CFTypeRef) != CFBooleanGetTypeID(),
                  let id = (raw as? String) ?? (raw as? Int).map(String.init),
                  id.range(of: #"^[0-9]+\z"#, options: .regularExpression) != nil
            else { throw CaptureError.interrupted }
            return ["status":"attached","destination":"jira","issue":issue,"sha256":Evidence.digest(data),"attachmentId":id]
        } catch CaptureError.permissionDenied {
            return ["status":"jira_access_denied","message":"Check issue permissions and the API token in Connectors > Jira > Screenshot attachments."]
        } catch {
            return ["status":attempted ? "unconfirmed_check_issue_before_retry" : "issue_or_account_unavailable"]
        }
    }

    @MainActor func attachJira(_ data: Data, issue: String, environment: [String:String]) async -> JSONObject {
        let account: JiraAccount
        let scoped: Bool
        do {
            if let saved = try JiraAccount.load() {
                account = saved
                scoped = true
            } else if let host = environment["BRAINZ_JIRA_SITE"], let email = environment["BRAINZ_JIRA_EMAIL"],
                      let token = environment["BRAINZ_JIRA_TOKEN"] {
                account = JiraAccount(host: host, email: email, token: token)
                scoped = false
            } else {
                guard let saved = try JiraAccount.settings(existing: nil) else { return ["status":"cancelled"] }
                account = saved
                scoped = true
            }
        } catch { return ["status":"jira_keychain_unavailable"] }
        return await Self.submitJira(data: data, issue: issue, account: account, scoped: scoped, approve: {
            Evidence.confirm($0, $1, "Upload PNG", image: $2)
        }, send: transfer)
    }

    @MainActor func submit(_ data:Data, _ destination:String, _ issue:String) async -> JSONObject {
        let env = ProcessInfo.processInfo.environment
        if destination == "jira" { return await attachJira(data, issue: issue, environment: env) }
        guard destination == "linear" else { return ["status":"invalid_destination"] }
        var attempted = false
        do {
            let preview = NSImage(cgImage: try Evidence.image(data), size: .zero)
            guard let key = env["LINEAR_API_KEY"], !key.isEmpty else { return ["status":"configure_linear"] }
            let resolved = try await linear("query($key:String!) { issue(id:$key) { id identifier url } }",["key":issue],key)
            guard let item = resolved["issue"] as? JSONObject, let id = item["id"] as? String, UUID(uuidString:id) != nil,
                  item["identifier"] as? String == issue, let url = item["url"] as? String, URL(string:url)?.host == "linear.app"
            else { throw CaptureError.invalidCommand }
            guard Evidence.confirm("Attach to Linear?", "\(issue) · \(url)\nUpload one PNG and link it to this issue. Zoom to check redactions.", "Upload PNG",image:preview)
            else { return ["status":"cancelled"] }
            attempted = true
            try await sendLinear(data,key,id)
            return ["status":"attached","destination":destination,"issue":issue,"sha256":Evidence.digest(data)]
        } catch {
            return ["status":attempted ? "unconfirmed_check_issue_before_retry" : "issue_or_account_unavailable"]
        }
    }
}
