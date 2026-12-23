// Brainz calendar helper. Prints the next N days of events as JSON so the
// Calendar tab can render them. Plain EventKit reading:
// a fresh EKEventStore per read (cached stores go stale), timed and all-day
// events, every account macOS Calendar knows about.
import AppKit
import EventKit
import Foundation

// Some calendars list the organizer as the only attendee, or return a
// second copy of the current user without setting isCurrentUser on it.
struct InviteParticipant {
    let id: String?
    let isMe: Bool
    let isResource: Bool

    static func read(_ person: EKParticipant) -> Self {
        let url = person.url as URL?
        return Self(id: url?.absoluteString.removingPercentEncoding?.lowercased(),
                    isMe: person.isCurrentUser,
                    isResource: person.participantType == .room || person.participantType == .resource)
    }
}

func guestIndices(_ attendees: [InviteParticipant], organizer: InviteParticipant?) -> [Int] {
    var mine = Set(attendees.filter { $0.isMe }.compactMap { $0.id })
    if let organizer, organizer.isMe, let id = organizer.id { mine.insert(id) }
    let onInvite = attendees.contains { $0.isMe }
    return attendees.indices.filter { index in
        let person = attendees[index]
        if person.isMe || person.isResource { return false }
        if let id = person.id {
            if mine.contains(id) { return false }
            if !onInvite && id == organizer?.id { return false }
        }
        return true
    }
}

#if CALENDAR_TEST
let me = InviteParticipant(id: "me", isMe: true, isResource: false)
let copy = InviteParticipant(id: "me", isMe: false, isResource: false)
let other = InviteParticipant(id: "other", isMe: false, isResource: false)
let room = InviteParticipant(id: "room", isMe: false, isResource: true)
precondition(guestIndices([], organizer: me).isEmpty)
precondition(guestIndices([me], organizer: other).isEmpty)
precondition(guestIndices([copy, room], organizer: me).isEmpty)
precondition(guestIndices([copy, me], organizer: nil).isEmpty)
precondition(guestIndices([other], organizer: other).isEmpty)
precondition(guestIndices([other], organizer: me) == [0])
precondition(guestIndices([me, other, room], organizer: other) == [1])
print("Calendar guest checks passed")
#else
func emit(_ status: String, _ events: [[String: Any]]) -> Never {
    let payload: [String: Any] = ["status": status, "events": events]
    let data = try! JSONSerialization.data(withJSONObject: payload)
    FileHandle.standardOutput.write(data)
    exit(0)
}

let days = Int(CommandLine.arguments.dropFirst().first ?? "7") ?? 7

// Only show the macOS permission sheet after the user chooses Allow in Brainz.
// Background refreshes must never trigger it repeatedly.
if CommandLine.arguments.contains("--request-access") &&
    EKEventStore.authorizationStatus(for: .event) == .notDetermined {
    let gate = DispatchSemaphore(value: 0)
    EKEventStore().requestFullAccessToEvents { _, _ in gate.signal() }
    gate.wait()
}
switch EKEventStore.authorizationStatus(for: .event) {
case .fullAccess: break
case .denied: emit("denied", [])
case .restricted: emit("restricted", [])
case .writeOnly: emit("write-only", [])
case .notDetermined: emit("not-determined", [])
@unknown default: emit("unknown", [])
}

let calendar = Calendar.current
// `--past N` also reads the last N days, for views built from past meetings.
let past = CommandLine.arguments.firstIndex(of: "--past")
    .flatMap { CommandLine.arguments.indices.contains($0 + 1) ? Int(CommandLine.arguments[$0 + 1]) : nil }
    .map { min(max($0, 0), 400) } ?? 0
let today = calendar.startOfDay(for: Date())
let start = calendar.date(byAdding: .day, value: -past, to: today)!
let end = calendar.date(byAdding: .day, value: days, to: today)!
let store = EKEventStore()
// Ask macOS to pull fresh changes from Google/Exchange accounts, so an edit
// made on the web reaches the next read sooner.
store.refreshSourcesIfNecessary()
let iso = ISO8601DateFormatter()
iso.formatOptions = [.withInternetDateTime]

// Only the paired Brainz process invokes this path, after connector review.
// Match occurrence, calendar, title, old times and revision again before saving.
func calendarAction(_ operation: String) -> Never {
    guard let parent = NSRunningApplication(processIdentifier: getppid())?.executableURL,
          let binary = Bundle.main.executableURL,
          parent.resolvingSymlinksInPath() == binary.deletingLastPathComponent().appendingPathComponent("brainz").resolvingSymlinksInPath(),
          let data = try? FileHandle.standardInput.read(upToCount: 16385), data.count <= 16384,
          let input = try? JSONDecoder().decode([String:String].self, from: data),
          let start = iso.date(from: input["start"] ?? ""), let end = iso.date(from: input["end"] ?? ""),
          start < end, end.timeIntervalSince(start) <= 31 * 86400 else { exit(1) }
    func find(_ begin: Date, _ finish: Date) -> [EKEvent] {
        store.events(matching: store.predicateForEvents(withStart: begin, end: finish, calendars: nil))
    }
    func details(_ item: EKEvent) -> [String:String]? {
        guard let id = item.eventIdentifier, let title = item.title, let version = item.lastModifiedDate,
              !item.isAllDay, item.status != .canceled, item.calendar.allowsContentModifications,
              item.organizer?.isCurrentUser == true || (item.organizer == nil && !item.hasAttendees)
        else { return nil }
        return ["id":id, "title":title, "calendar":item.calendar.title,
                "original_start":iso.string(from: item.startDate), "original_end":iso.string(from: item.endDate),
                "version":String(version.timeIntervalSince1970)]
    }
    if operation == "find_events" {
        guard let query = input["query"]?.trimmingCharacters(in: .whitespacesAndNewlines), !query.isEmpty else { exit(1) }
        let found = find(start, end).compactMap(details).filter { $0["title"]?.localizedCaseInsensitiveContains(query) == true }
        emit(found.count > 20 ? "partial" : "ok", Array(found.prefix(20)))
    }
    guard operation == "move_event", start > Date(), end.timeIntervalSince(start) <= 86400,
          let old = iso.date(from: input["original_start"] ?? ""), old != start else { exit(1) }
    let matches = find(old, old.addingTimeInterval(1)).filter { item in
        guard let fields = details(item) else { return false }
        return fields.allSatisfy { input[$0.key] == $0.value }
    }
    guard matches.count == 1, let item = matches.first else { emit("Invite changed. Look it up again.", []) }
    let calendarID = item.calendar.calendarIdentifier
    if find(start, end).contains(where: { other in
        other.calendar.calendarIdentifier == calendarID && other.status != .canceled && other.availability != .free &&
            (other.eventIdentifier != item.eventIdentifier || other.startDate != old)
    }) { emit("This time overlaps another event on the calendar. Nothing moved.", []) }
    item.startDate = start
    item.endDate = end
    do { try store.save(item, span: .thisEvent, commit: true) }
    catch { emit("Calendar did not confirm this move. Check the invite before retrying.", []) }
    let savedID = item.eventIdentifier
    store.reset()
    let verified = find(start,end).filter { event in
        event.eventIdentifier == savedID && event.calendar.calendarIdentifier == calendarID &&
        event.startDate == start && event.endDate == end && event.title == input["title"]
    }
    guard verified.count == 1, let saved = verified.first, let fields = details(saved) else {
        emit("Move unconfirmed. Check Calendar before retrying.", [])
    }
    emit("Moved in Mac Calendar. Server sync and guest delivery are not verified.", [fields])
}

if CommandLine.arguments.count == 3 && CommandLine.arguments[1] == "--reviewed-action" {
    calendarAction(CommandLine.arguments[2])
}

let events = store
    .events(matching: store.predicateForEvents(withStart: start, end: end, calendars: nil))
    .sorted { $0.startDate < $1.startDate }

func hex(_ color: CGColor?) -> String? {
    guard let color,
          let rgb = color.converted(to: CGColorSpaceCreateDeviceRGB(), intent: .defaultIntent, options: nil),
          let parts = rgb.components, parts.count >= 3 else { return nil }
    return String(format: "#%02x%02x%02x", Int(parts[0] * 255), Int(parts[1] * 255), Int(parts[2] * 255))
}

let list: [[String: Any]] = events.map { event in
    // Calendar can include the owner and booked rooms in the attendee count.
    let participants = event.attendees ?? []
    let guests = guestIndices(participants.map(InviteParticipant.read),
                              organizer: event.organizer.map(InviteParticipant.read))
    var item: [String: Any] = [
        "id": event.eventIdentifier ?? "",
        "title": event.title ?? "Untitled",
        "start": iso.string(from: event.startDate),
        "end": iso.string(from: event.endDate),
        "all_day": event.isAllDay,
        "skip_auto_prep": event.status == .canceled || event.availability == .free ||
            participants.contains { $0.isCurrentUser && $0.participantStatus == .declined },
        "calendar": event.calendar.title,
        "attendees": participants.count,
        "has_other_attendees": !guests.isEmpty,
    ]
    if let uid = event.calendarItemExternalIdentifier, !uid.isEmpty { item["external_uid"] = uid }
    if let location = event.location, !location.isEmpty { item["location"] = location }
    if let notes = event.notes, !notes.isEmpty { item["notes"] = String(notes.prefix(2000)) }
    let names = participants.compactMap { $0.name }.filter { !$0.isEmpty }
    if !names.isEmpty { item["attendee_names"] = Array(names.prefix(30)) }
    // The other people, for naming speakers and owners in meeting notes.
    let guestNames = guests.compactMap { participants[$0].name }.filter { !$0.isEmpty }
    if !guestNames.isEmpty { item["guest_names"] = Array(guestNames.prefix(30)) }
    if let organizer = event.organizer?.name, !organizer.isEmpty { item["organizer"] = organizer }
    // Brainz matches attendees to the brain by email domain, so the mailto
    // addresses travel too (same cap as the names).
    let emails = participants.compactMap { participant -> String? in
        guard let url = participant.url as URL?, url.scheme?.lowercased() == "mailto" else { return nil }
        let address = url.absoluteString.dropFirst("mailto:".count)
        return address.isEmpty ? nil : String(address).lowercased()
    }
    if !emails.isEmpty { item["attendee_emails"] = Array(emails.prefix(30)) }
    // Your own address on the invite, so "colleague" means your email domain.
    if let me = participants.first(where: { $0.isCurrentUser }), let url = me.url as URL?,
       url.scheme?.lowercased() == "mailto" {
        let address = String(url.absoluteString.dropFirst("mailto:".count)).lowercased()
        if !address.isEmpty { item["self_email"] = address }
    }
    if let color = hex(event.calendar.cgColor) { item["color"] = color }
    if let url = event.url?.absoluteString { item["url"] = url }
    return item
}
emit("ok", list)
#endif
