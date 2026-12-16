import AppKit
import SwiftUI

private let honey = Color(red:0.99,green:0.84,blue:0.46)
private let sky = Color(red:0.53,green:0.80,blue:0.98)
private let peach = Color(red:1,green:0.57,blue:0.48)
private let mint = Color(red:0.60,green:0.91,blue:0.70)

@MainActor
final class BrainzDemo: NSObject, ObservableObject, NSWindowDelegate {
    private static var active: BrainzDemo?
    @Published var tick = -5
    @Published var paused = false
    @Published var evidence: Data?
    private var window: NSWindow?
    private var clock: Task<Void, Never>?

    static func start() {
        let demo = BrainzDemo()
        active = demo
        let panel = NSWindow(contentRect: NSRect(x:0,y:0,width:748,height:486),
                             styleMask:[.titled,.fullSizeContentView,.closable], backing:.buffered, defer:false)
        panel.titleVisibility = .hidden
        panel.title = "Brainz demo"
        panel.titlebarAppearsTransparent = true
        panel.standardWindowButton(.closeButton)?.isHidden = true
        panel.isMovableByWindowBackground = true
        panel.isReleasedWhenClosed = false
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        panel.delegate = demo
        panel.contentView = NSHostingView(rootView: DemoStage(demo:demo).ignoresSafeArea())
        demo.window = panel
        let menu = NSMenu()
        let edit = NSMenu(title:"Edit")
        let item = NSMenuItem()
        menu.addItem(item)
        item.submenu = edit
        edit.addItem(withTitle:"Copy",action:#selector(NSText.copy(_:)),keyEquivalent:"c")
        edit.addItem(withTitle:"Paste",action:#selector(NSText.paste(_:)),keyEquivalent:"v")
        edit.addItem(withTitle:"Select All",action:#selector(NSText.selectAll(_:)),keyEquivalent:"a")
        NSApp.mainMenu = menu
        panel.center()
        NSApp.activate(ignoringOtherApps:true)
        panel.makeKeyAndOrderFront(nil)
        demo.play()
    }

    func windowWillClose(_ notification: Notification) {
        clock?.cancel()
        Self.active = nil
        NSApp.terminate(nil)
    }

    func close() { window?.close() }

    func play(from start: Int = -5) {
        clock?.cancel()
        tick = start
        paused = false
        evidence = nil
        clock = Task { @MainActor in
            while !Task.isCancelled && tick != 0 && tick < 27 {
                do { try await Task.sleep(for:.seconds(1)) } catch { return }
                if !paused { advance() }
            }
        }
    }

    func advance() {
        guard tick != 0, tick < 27 else { return }
        tick += 1
        if tick == 23 {
            do {
                evidence = try Self.compare()
            } catch {
                evidence = nil
            }
        }
    }

    static func compare() throws -> Data {
        func capture(_ fixed: Bool) throws -> CGImage {
            let renderer = ImageRenderer(content: Checkout(fixed:fixed))
            renderer.scale = 2
            guard let image = renderer.cgImage else { throw CaptureError.missingCapture }
            return image
        }
        let data = try Evidence.render(before:capture(false), after:capture(true), marks:[
            ["side":"before","kind":"box","x":12,"y":175,"width":600,"height":100,"label":"Button hidden"],
            ["side":"after","kind":"box","x":24,"y":102,"width":576,"height":70,"label":"Always visible"]
        ])
        return data
    }

    #if CAPTURE_TEST
    static func checkDemo() throws {
        let demo = BrainzDemo()
        for _ in 0..<6 { demo.advance() }
        precondition(demo.tick == 0 && demo.evidence == nil)
        demo.tick = 1
        for _ in 0..<19 { demo.advance() }
        precondition(demo.tick == 20 && demo.evidence == nil)
        for _ in 0..<9 { demo.advance() }
        precondition(demo.tick == 27 && demo.evidence != nil)
        precondition(DemoStage.lines.filter { MeetingSignals.isTask($0.text, speaker:$0.speaker) }.count == 2)
    }
    #endif
}

private struct Checkout: View {
    let fixed: Bool
    var body: some View {
        ZStack(alignment:.top) {
            Color(white:0.98)
            HStack {
                Image(systemName:"bag.fill")
                Text("Checkout")
                Spacer()
                Text("$48.00").monospacedDigit()
            }.font(.system(size:14,weight:.bold)).foregroundStyle(.black).padding(14)
            Text("Pay now").font(.system(size:13,weight:.semibold)).foregroundStyle(.white)
                .frame(width:274,height:28).background(Color.indigo,in:Capsule()).offset(y:fixed ? 54 : 100)
            VStack(spacing:4) {
                ForEach(["QWERTYUIOP","ASDFGHJKL"],id:\.self) { row in
                    HStack(spacing:4) {
                        ForEach(Array(row),id:\.self) { key in
                            Text(String(key)).font(.system(size:11,weight:.medium)).foregroundStyle(.black)
                                .frame(width:25,height:20).background(.white,in:RoundedRectangle(cornerRadius:4))
                        }
                    }
                }
            }.frame(width:312,height:58).background(Color(white:0.83)).offset(y:88)
        }.frame(width:312,height:146).clipped()
    }
}

private enum Teammate { case brain, cloud, fox, owl }
private struct Buddy: View {
    var who: Teammate
    var size: CGFloat = 40
    var tick: Int
    @Environment(\.accessibilityReduceMotion) private var reduced
    var body: some View {
        let color = who == .brain ? honey : who == .cloud ? sky : who == .owl ? mint : peach
        let beat = !reduced && tick % 2 == (who == .cloud ? 1 : 0)
        Canvas { context, size in
            context.scaleBy(x:size.width/100,y:size.height/100)
            func oval(_ x:CGFloat, _ y:CGFloat, _ width:CGFloat, _ height:CGFloat, _ tint:Color) {
                context.fill(Path(ellipseIn:CGRect(x:x,y:y,width:width,height:height)), with:.color(tint))
            }
            if who == .fox {
                for x:CGFloat in [12,88] {
                    let direction:CGFloat = x < 50 ? 1 : -1
                    var ear = Path()
                    ear.move(to:CGPoint(x:x,y:7))
                    ear.addLine(to:CGPoint(x:x-6*direction,y:57))
                    ear.addLine(to:CGPoint(x:x+36*direction,y:32))
                    ear.closeSubpath()
                    context.fill(ear,with:.color(color))
                }
            } else {
                oval(13,14,46,46,color)
                oval(39,10,48,50,color)
            }
            oval(4,23,92,68,color)
            oval(24,26,15,8,.white.opacity(0.55))
            for x:CGFloat in [30,59] {
                let blink = !reduced && tick % 5 == (who == .cloud ? 2 : 4)
                oval(x,blink ? 56 : 49,11,blink ? 4 : 19,Color(white:0.16))
                oval(x == 30 ? 17 : 70,65,13,6,.pink.opacity(0.45))
            }
        }.frame(width:size,height:size)
            .rotationEffect(.degrees(beat ? 5 : 0)).offset(y:beat ? -2 : 0)
            .animation(reduced ? nil : .spring(response:0.38,dampingFraction:0.6),value:tick)
            .accessibilityHidden(true)
    }
}

struct DemoStage: View {
    @ObservedObject var demo: BrainzDemo
    @Environment(\.accessibilityReduceMotion) private var reduced
    static let lines: [(at:Int,speaker:String,text:String)] = [
        (1,"Call","People keep dropping out at payment."),
        (4,"Me","What did we learn in the last checkout test?"),
        (8,"Call","Could you prepare a PR to keep Pay now above the keyboard?"),
        (10,"Call","How many mobile checkouts did we lose last week?"),
        (13,"Me","I’ll draft a Slack update with a before and after."),
        (18,"Call","Perfect. Let’s review both before we ship.")
    ]
    private var t: Int { demo.tick }
    var body: some View {
        VStack(spacing:0) {
            HStack(spacing:9) {
                Buddy(who:.brain,size:32,tick:t)
                Text("Brainz").font(.system(size:18,weight:.semibold))
                Text("DEMO").font(.system(size:10,weight:.bold)).tracking(1.2).foregroundStyle(honey)
                    .padding(.horizontal,8).padding(.vertical,4).background(honey.opacity(0.13),in:Capsule())
                Spacer()
                if t != 0 && t < 27 {
                    control(demo.paused ? "play.fill" : "pause.fill",demo.paused ? "Resume" : "Pause") { demo.paused.toggle() }
                }
                control("gearshape","Demo settings") {
                    let wasPaused = demo.paused
                    demo.paused = true
                    DemoDelivery.settings { demo.paused = wasPaused }
                }
                control("arrow.counterclockwise","Replay") { demo.play() }
                control("xmark","Close demo") { demo.close() }.keyboardShortcut(.cancelAction)
            }.frame(height:60)
            Divider()
            Group {
                if t <= 0 { invitation }
                else if t <= 20 { call }
                else { results }
            }.frame(maxWidth:.infinity,maxHeight:.infinity)
                .animation(reduced ? nil : .easeInOut(duration:0.35),value:t)
            HStack(spacing:6) {
                ForEach([("Meeting",0),("Transcript",1),("Crew",21),("Review",26)],id:\.0) { item in
                    Text(item.0).font(.system(size:12,weight:.medium))
                        .foregroundStyle(t >= item.1 ? honey : Color.secondary)
                    if item.1 < 26 {
                        Capsule().fill(t > item.1 ? honey.opacity(0.65) : .white.opacity(0.12)).frame(height:2)
                    }
                }
            }.padding(.bottom,20)
        }.padding(.horizontal,24)
            .frame(width:748,height:486)
            .background(RadialGradient(colors:[Color(red:0.24,green:0.22,blue:0.17),Color(white:0.115)],center:.topLeading,startRadius:0,endRadius:470))
            .environment(\.colorScheme,.dark)
    }

    private func control(_ icon:String, _ name:String, action:@escaping () -> Void) -> some View {
        Button(action:action) {
            Image(systemName:icon).font(.system(size:12,weight:.medium))
                .frame(width:28,height:28).background(.white.opacity(0.075),in:Circle())
        }.buttonStyle(.plain).accessibilityLabel(name)
    }

    private var invitation: some View {
        VStack(spacing:18) {
            if t >= 0 {
                // The suggestion pops up over the avatar, the way it does in Brainz.
                Button { demo.play(from:1) } label: {
                    VStack(spacing:0) {
                        Label("Record meeting",systemImage:"record.circle").fontWeight(.semibold).foregroundStyle(.black)
                            .padding(.horizontal,16).padding(.vertical,10).background(honey,in:Capsule())
                        Triangle().fill(honey).frame(width:14,height:7)
                    }
                }.keyboardShortcut(.defaultAction).buttonStyle(.plain)
                    .transition(reduced ? .identity : .scale(scale:0.6,anchor:.bottom).combined(with:.opacity))
            }
            ZStack {
                Circle().stroke(honey.opacity(0.13),lineWidth:2)
                Circle().trim(from:0,to: CGFloat(5+t)/5).stroke(honey,style:StrokeStyle(lineWidth:3,lineCap:.round))
                    .rotationEffect(.degrees(-90))
                Buddy(who:.brain,size:72,tick:t)
            }.frame(width:102,height:102)
            if t < 0 {
                Text("Your next meeting starts in \(abs(t))").font(.system(size:24,weight:.semibold))
                Text("Mobile checkout review   ·   20 seconds").foregroundStyle(.secondary)
            } else {
                Text("Mobile checkout review").font(.system(size:24,weight:.semibold))
                Text("Now   ·   20 seconds with Maya").foregroundStyle(.secondary)
            }
        }
    }

    private var call: some View {
        HStack(alignment:.top,spacing:24) {
            VStack(alignment:.leading,spacing:13) {
                HStack {
                    Text("Mobile checkout review").font(.system(size:20,weight:.semibold))
                    Spacer()
                    HStack(spacing:2) {
                        ForEach(0..<8,id:\.self) { index in
                            Capsule().fill(peach).frame(width:2,height:CGFloat(5+(index*7+(reduced ? 0 : t*3))%13))
                        }
                    }.frame(height:18).accessibilityHidden(true)
                    Text(String(format:"00:%02d",t)).monospacedDigit().foregroundStyle(peach)
                }
                ForEach(Self.lines.filter{ $0.at <= t },id:\.at) { line in
                    VStack(alignment:.leading,spacing:3) {
                        Text(line.speaker == "Me" ? "You" : "Maya").font(.system(size:12,weight:.semibold))
                            .foregroundStyle(line.speaker == "Me" ? honey : sky)
                        Text(line.text).font(.system(size:15)).fixedSize(horizontal:false,vertical:true)
                    }.transition(reduced ? .identity : .opacity.combined(with:.offset(y:5)))
                }
            }.frame(maxWidth:.infinity,alignment:.topLeading)
            VStack(alignment:.leading,spacing:12) {
                if t < 5 {
                    HStack {
                        Buddy(who:.brain,tick:t)
                        Text("Listening for questions").foregroundStyle(.secondary)
                    }
                } else {
                    VStack(alignment:.leading,spacing:10) {
                        Label("From your Brain",systemImage:"doc.text").fontWeight(.semibold).foregroundStyle(honey)
                        Text("4 of 6 testers missed Pay now when the keyboard opened.").font(.system(size:15,weight:.medium))
                            .fixedSize(horizontal:false,vertical:true)
                        Text("Mobile research   ·   Last Tuesday").font(.callout).foregroundStyle(.secondary)
                    }.padding(12).frame(maxWidth:.infinity,alignment:.leading)
                        .background(honey.opacity(0.09),in:RoundedRectangle(cornerRadius:14))
                }
                // The crew works while the call is still going.
                if t >= 9 {
                    crewRow(.cloud,"Pull request",t < 12 ? "Reading the checkout code…" : t < 17 ? "Drafting the fix…" : "Fix drafted",done:t >= 17)
                }
                if t >= 11 {
                    crewRow(.owl,"Data question",t < 13 ? "Checking last week’s checkouts…" : "212 mobile checkouts dropped, up 18%",done:t >= 13)
                }
                if t >= 14 {
                    crewRow(.fox,"Slack update",t < 19 ? "Writing to #project-channel…" : "Waiting for the before and after",done:false)
                }
            }.frame(width:272,alignment:.leading)
        }.frame(height:340,alignment:.top)
    }

    private func crewRow(_ who: Teammate, _ role:String, _ task:String, done:Bool) -> some View {
        HStack(spacing:10) {
            Buddy(who:who,size:32,tick:t)
            VStack(alignment:.leading,spacing:3) {
                Text(role).font(.system(size:12,weight:.medium)).foregroundStyle(who == .cloud ? sky : who == .owl ? mint : peach)
                Text(task).font(.system(size:13,weight:.medium)).fixedSize(horizontal:false,vertical:true)
                    .contentTransition(.opacity)
            }
            Spacer(minLength:0)
            if done {
                Image(systemName:"checkmark.circle.fill").foregroundStyle(mint)
                    .transition(reduced ? .identity : .scale.combined(with:.opacity))
            }
        }.padding(10).frame(maxWidth:.infinity,alignment:.leading).background(.white.opacity(0.06),in:RoundedRectangle(cornerRadius:14))
            .transition(reduced ? .identity : .move(edge:.trailing).combined(with:.opacity))
    }

    private static let title = "Keep Pay now above the keyboard"
    private static let message = "Hey! The keyboard was covering Pay now on mobile. Here’s the fix for review. The button now stays visible while you type."

    private var results: some View {
        VStack(alignment:.leading,spacing:13) {
            HStack {
                Text(t < 26 ? "Call ended · Crew at work" : "Two drafts ready to review")
                    .font(.system(size:20,weight:.semibold))
                Spacer()
                if t >= 27, let bytes = demo.evidence {
                    Button {
                        DemoDelivery.present(image:bytes,message:Self.message,title:Self.title)
                    } label: {
                        Text("Create real drafts…").fontWeight(.semibold).foregroundStyle(.black)
                            .padding(.horizontal,14).padding(.vertical,7).background(honey,in:Capsule())
                    }.buttonStyle(.plain)
                } else {
                    Label("Preview",systemImage:"eye").foregroundStyle(.secondary)
                }
            }.frame(height:30)
            if let bytes = demo.evidence, let image = NSImage(data:bytes) {
                Image(nsImage:image).resizable().scaledToFit().frame(width:700,height:186)
                    .clipShape(RoundedRectangle(cornerRadius:12))
                    .accessibilityLabel("Before and after mobile checkout. Pay now moved above the keyboard.")
            } else {
                HStack(spacing:15) {
                    Buddy(who:.cloud,size:60,tick:t)
                    Text(t < 23 ? "Comparing checkout screens…" : "The comparison couldn’t render. Replay to try again.")
                        .font(.title3)
                }.frame(width:700,height:186).background(.white.opacity(0.04),in:RoundedRectangle(cornerRadius:12))
            }
            HStack(alignment:.top,spacing:12) {
                draft(.cloud,"Pull request",t >= 24 ? Self.title + ". Pin the payment action above the keyboard on small screens." : "Preparing a fix…",ready:t >= 24)
                draft(.fox,"Slack · #project-channel",t >= 26 ? Self.message : "Writing the update…",ready:t >= 26)
            }
        }
    }

    private func draft(_ who: Teammate, _ destination:String, _ text:String, ready:Bool) -> some View {
        VStack(alignment:.leading,spacing:5) {
            HStack {
                Buddy(who:who,size:28,tick:t)
                Text(destination).fontWeight(.semibold).foregroundStyle(who == .cloud ? sky : peach)
                Spacer()
                if ready, demo.evidence != nil {
                    Label("Preview",systemImage:"paperclip").font(.callout).foregroundStyle(mint)
                }
            }
            Text(text).font(.system(size:13)).lineSpacing(2).fixedSize(horizontal:false,vertical:true)
        }.padding(.horizontal,14).padding(.top,9)
            .frame(maxWidth:.infinity,minHeight:116,alignment:.topLeading)
            .background(.white.opacity(0.06),in:RoundedRectangle(cornerRadius:14))
    }
}

private struct Triangle: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to:CGPoint(x:rect.minX,y:rect.minY))
        path.addLine(to:CGPoint(x:rect.maxX,y:rect.minY))
        path.addLine(to:CGPoint(x:rect.midX,y:rect.maxY))
        path.closeSubpath()
        return path
    }
}
