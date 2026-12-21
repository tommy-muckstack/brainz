import Foundation

enum DemoGitHub {
    private enum Failure: LocalizedError {
        case invalid, unavailable, unconfirmed
        var errorDescription: String? {
            switch self {
            case .invalid: return "Choose a GitHub owner/repository with a default branch and push access."
            case .unavailable: return "Sign in to the GitHub CLI on this Mac first."
            case .unconfirmed: return "Check the repository for a demo branch or draft before retrying."
            }
        }
    }

    private static func request(_ path: String, _ body: JSONObject?) throws -> JSONObject {
        guard let executable = ["/opt/homebrew/bin/gh","/usr/local/bin/gh"]
            .first(where: FileManager.default.isExecutableFile(atPath:)) else { throw Failure.unavailable }
        let process = Process()
        process.executableURL = URL(fileURLWithPath:executable)
        process.arguments = ["api","--hostname","github.com",path] + (body == nil ? [] : ["--method","POST","--input","-"])
        process.environment = ProcessInfo.processInfo.environment.merging(["GH_PROMPT_DISABLED":"1"]) { _, new in new }
        process.currentDirectoryURL = URL(fileURLWithPath:"/")
        let output = Pipe()
        let input = Pipe()
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        let payload = try body.map { try JSONSerialization.data(withJSONObject:$0) }
        try process.run()
        defer { if process.isRunning { process.terminate() } }
        if let payload { try input.fileHandleForWriting.write(contentsOf:payload) }
        try input.fileHandleForWriting.close()
        let response = try output.fileHandleForReading.readToEnd()
        process.waitUntilExit()
        guard process.terminationStatus == 0, let response,
              !response.isEmpty else {
            throw body == nil ? Failure.invalid : Failure.unconfirmed
        }
        let value = try JSONSerialization.jsonObject(with:response)
        if let repos = value as? [JSONObject] { return ["repos":repos] }
        guard let object = value as? JSONObject else { throw Failure.invalid }
        return object
    }

    struct Target: Equatable {
        let repository: String
        let branch: String
        let visibility: String
        let id: Int

        init?(_ data: JSONObject) {
            guard let name = data["full_name"] as? String, let id = data["id"] as? Int,
                  let branch = data["default_branch"] as? String,
                  branch.range(of:#"^[a-zA-Z0-9._/-]+\z"#,options:.regularExpression) != nil,
                  !branch.contains(".."), !branch.hasPrefix("/"), !branch.hasSuffix("/"),
                  let visibility = data["visibility"] as? String, data["archived"] as? Bool != true,
                  data["disabled"] as? Bool != true,
                  (data["permissions"] as? JSONObject)?["push"] as? Bool == true else { return nil }
            self.repository = name
            self.branch = branch
            self.visibility = visibility
            self.id = id
        }
    }

    static func account() async throws -> String {
        guard let login = try request("/user",nil)["login"] as? String else { throw Failure.unavailable }
        return login
    }

    static func choices() async throws -> [Target] {
        let result = try request("/user/repos?per_page=100&sort=pushed&direction=desc",nil)
        return (result["repos"] as? [JSONObject] ?? []).compactMap(Target.init)
    }

    static func target(_ repository:String) async throws -> Target {
        guard let target = try Target(request("/repos/"+repository,nil)),
              target.repository.lowercased() == repository.lowercased() else { throw Failure.invalid }
        return target
    }

    static func create(target:Target, account:String, image:Data, title:String) async throws -> URL {
        guard try await self.account() == account else { throw Failure.invalid }
        return try build(repository:target.repository,image:image,title:title,reviewed:target,send:request)
    }

    private static func build(repository: String, image: Data, title: String,
                              reviewed:Target? = nil, send: (String, JSONObject?) throws -> JSONObject) throws -> URL {
        guard repository.range(of:#"\A[A-Za-z0-9][A-Za-z0-9-]{0,38}/[A-Za-z0-9_.-]{1,100}\z"#,options:.regularExpression) != nil,
              !repository.hasSuffix("/."), !repository.hasSuffix("/.."),
              image.starts(with:[137,80,78,71,13,10,26,10]), image.count < 4_000_000 else { throw Failure.invalid }
        let root = "/repos/\(repository)"
        let metadata = try send(root,nil)
        guard let target = Target(metadata), target.repository == repository,
              reviewed == nil || reviewed == target else { throw Failure.invalid }
        func sha(_ object: JSONObject?) throws -> String {
            guard let value = object?["sha"] as? String,
                  value.range(of:#"\A[0-9a-f]{40}\z"#,options:.regularExpression) != nil else { throw Failure.unconfirmed }
            return value
        }
        let head = try sha(send(root+"/git/ref/heads/"+target.branch,nil)["object"] as? JSONObject)
        let base = try sha(send(root+"/git/commits/"+head,nil)["tree"] as? JSONObject)
        let id = UUID().uuidString.lowercased()
        let branch = "brainz-demo-" + id
        let folder = "examples/brainz-demo/" + id
        let blob = try sha(send(root+"/git/blobs",["content":image.base64EncodedString(),"encoding":"base64"]))
        let entries = [
            ["path":folder+"/checkout.html","mode":"100644","type":"blob","content":checkout],
            ["path":folder+"/review.png","mode":"100644","type":"blob","sha":blob]
        ]
        let tree = try sha(send(root+"/git/trees",["base_tree":base,"tree":entries]))
        let label = "[Brainz demo] " + title
        let commit = try sha(send(root+"/git/commits",["message":label,"parents":[head],"tree":tree]))
        let ref = "refs/heads/" + branch
        let created = try send(root+"/git/refs",["ref":ref,"sha":commit])
        guard created["ref"] as? String == ref else { throw Failure.unconfirmed }
        let link = "https://github.com/\(repository)/blob/\(commit)/\(folder)/review.png?raw=true"
        let description = """
        ## Mobile checkout review

        This scripted Brainz walkthrough adds a standalone example under \u{60}\(folder)\u{60}.
        Open checkout.html locally and toggle the sample keyboard. The payment action stays visible.
        The comparison comes from the simulated Brainz checkout screens. No production checkout changed.

        ![Annotated checkout before and after](\(link))

        Release Notes:

        - Added a mobile checkout example for the Brainz demo.
        """
        let pr = try send(root+"/pulls",["head":branch,"base":target.branch,"title":label,"draft":true,"body":description])
        guard pr["draft"] as? Bool == true, let number = pr["number"] as? Int, number > 0,
              let url = URL(string:"https://github.com/\(repository)/pull/\(number)") else { throw Failure.unconfirmed }
        return url
    }

    private static let checkout = """
    <!doctype html>
    <html lang="en">
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>Brainz demo · Mobile checkout</title>
    <style>
      body { font: 16px system-ui; margin: 8vh auto; max-width: 312px; background: #eee; color: #212125 }
      section { display: grid; gap: 12px; background: white; border-radius: 16px; overflow: hidden; margin-top: 16px }
      strong { display: flex; justify-content: space-between; padding: 14px }
      button { margin: 0 18px 8px; border: none; border-radius: 99px; padding: 9px; background: #5856ee; color: white }
      aside { background: #ddd; text-align: center; font: 14px/2 monospace; letter-spacing: .8em; padding: 8px }
      input:not(:checked) ~ section aside { display: none }
    </style>
    <h1>Checkout demo</h1>
    <input type="checkbox" id="keyboard" checked><label for="keyboard">Show sample keyboard</label>
    <section>
      <strong>Checkout <span>$48.00</span></strong>
      <button disabled>Pay now</button>
      <aside aria-hidden="true">QWERTYUIOP<br>ASDFGHJKL</aside>
    </section>
    <p>Preview only. Payments disabled.</p>
    </html>
    """

    #if CAPTURE_TEST
    static func checkDemoGitHub() throws {
        let hash = String(repeating:"a",count:40)
        let image = Data([137,80,78,71,13,10,26,10])
        var requests = 0
        func fake(_ path:String,_ body:JSONObject?) throws -> JSONObject {
            requests += 1
            switch requests {
            case 1: return ["full_name":"example/demo","id":7,"default_branch":"trunk","visibility":"private","permissions":["push":true]]
            case 2: precondition(path.hasSuffix("/git/ref/heads/trunk")); return ["object":["sha":hash]]
            case 3: return ["tree":["sha":hash]]
            case 4: precondition(body?["content"] as? String == image.base64EncodedString()); return ["sha":hash]
            case 5: precondition((body?["tree"] as? [JSONObject])?.count == 2); return ["sha":hash]
            case 6: return ["sha":hash]
            case 7:
                guard let ref = body?["ref"] as? String, ref.hasPrefix("refs/heads/brainz-demo-") else { throw Failure.invalid }
                return ["ref":ref]
            case 8:
                precondition(body?["draft"] as? Bool == true && body?["base"] as? String == "trunk")
                precondition((body?["body"] as? String)?.contains("review.png?raw=true") == true)
                return ["draft":true,"number":42]
            default: throw Failure.invalid
            }
        }
        let url = try build(repository:"example/demo",image:image,title:"Example",send:fake)
        precondition(url.absoluteString == "https://github.com/example/demo/pull/42" && requests == 8)
        let invalid = try? build(repository:"example/..",image:image,title:"Example",send:fake)
        precondition(invalid == nil && requests == 8)
    }
    #endif
}

