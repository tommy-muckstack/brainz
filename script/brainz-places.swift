import Foundation

/// Offline place lookup for the time zone converter: countries, US, Canadian and
/// Australian regions, and cities of 15,000 people or more. Data: GeoNames, CC BY 4.0.
struct Places {
    struct Region {
        let code: String
        let name: String
        let zone: String
        let zones: [String]
    }
    struct City {
        let name: String
        let region: String
        let zone: String
    }

    static let shared = Places()
    private(set) var countries: [String: Region] = [:]
    private(set) var states: [String: Region] = [:]
    private var postal: [String: Region] = [:]
    private var regions: [String: Region] = [:]
    /// Every zone in the data.
    var identifiers: [String] { zones }
    private var zones: [String] = []
    private var cities: [City] = []
    private var named: [String: [Int]] = [:]
    private var labels: [String: String] = [:]

    /// Regional names people use that aren't a country's formal name.
    private static let nicknames = [
        "uk": "GB", "england": "GB", "scotland": "GB", "wales": "GB", "northern ireland": "GB", "britain": "GB",
        "great britain": "GB", "us": "US", "usa": "US", "america": "US", "united states of america": "US",
        "uae": "AE", "emirates": "AE", "holland": "NL", "czech republic": "CZ", "ivory coast": "CI", "burma": "MM",
        "korea": "KR", "south korea": "KR", "north korea": "KP", "turkey": "TR", "turkiye": "TR", "drc": "CD",
        "congo": "CD", "dr congo": "CD", "vatican": "VA", "swaziland": "SZ", "cape verde": "CV", "macedonia": "MK",
        "east timor": "TL", "hk": "HK", "nz": "NZ", "ksa": "SA", "saudi": "SA", "eire": "IE", "republic of ireland": "IE",
        "myanmar": "MM", "macau": "MO", "palestine": "PS", "bosnia": "BA", "trinidad": "TT", "st lucia": "LC",
        "antigua": "AG", "st kitts": "KN", "st vincent": "VC", "virgin islands": "VI", "falklands": "FK", "gambia": "GM",
        "the bahamas": "BS", "bahamas": "BS", "mainland china": "CN", "prc": "CN", "roc": "TW", "sao tome": "ST",
        "irish": "IE", "british": "GB", "french": "FR", "german": "DE", "spanish": "ES", "italian": "IT", "indian": "IN",
        "japanese": "JP", "chinese": "CN", "israeli": "IL", "icelandic": "IS", "congo kinshasa": "CD", "congo brazzaville": "CG"
    ]

    static func key(_ text: String) -> String {
        // Most names are plain letters. Skipping the work below loads the list much faster.
        if text.utf8.allSatisfy({ $0 == 32 || (65...90).contains($0) || (97...122).contains($0) }) {
            let words = text.lowercased().split(separator: " ")
            return words.map { $0 == "saint" ? "st" : $0 }.joined(separator: " ")
        }
        let latin = text.applyingTransform(StringTransform("Any-Latin; Latin-ASCII; Lower"), reverse: false) ?? text.lowercased()
        return latin.replacingOccurrences(of: "&", with: " and ")
            .replacingOccurrences(of: #"\b(st|mt|ft)\."#, with: "$1 ", options: .regularExpression)
            .replacingOccurrences(of: #"[.'’`ʻ]"#, with: "", options: .regularExpression)
            .replacingOccurrences(of: #"[-,()/_]"#, with: " ", options: .regularExpression)
            .replacingOccurrences(of: #"\bsaint\b"#, with: "st", options: .regularExpression)
            .split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }

    private static var file: URL {
        #if TOOLS_TEST
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../assets/brainz/places.tsv")
        #else
        Bundle.main.bundleURL.appendingPathComponent("Contents/Resources/places.tsv")
        #endif
    }

    private init() {
        guard let text = try? String(contentsOf: Self.file, encoding: .utf8) else { return }
        let english = Locale(identifier: "en_US")
        for line in text.split(separator: "\n") {
            let f = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            func zone(_ i: String) -> String { Int(i).flatMap { zones.indices.contains($0) ? zones[$0] : nil } ?? "GMT" }
            switch f[0] {
            case "Z": zones = Array(f.dropFirst())
            case "C" where f.count == 5, "A" where f.count == 6:
                let country = f[0] == "C"
                let formal = country ? english.localizedString(forRegionCode: f[1]) ?? f[4] : f[4]
                let region = Region(code: f[1], name: f[1] == "GB" ? "UK" : formal, zone: zone(f[2]),
                                    zones: f[3].split(separator: ",").map { zone(String($0)) })
                labels[f[1]] = country ? region.name : f[5]
                regions[f[1]] = region
                if country {
                    // Formal names such as “Myanmar (Burma)” and “Congo - Kinshasa”.
                    for name in [f[4], formal, String(formal.prefix { $0 != "(" })] where !name.isEmpty { countries[Self.key(name)] = region }
                } else {
                    states[Self.key(f[4])] = region
                    postal[f[5].lowercased()] = region
                }
            case "P" where f.count == 4:
                named[Self.key(f[1]), default: []].append(cities.count)
                cities.append(City(name: f[1], region: f[2], zone: zone(f[3])))
            default: break
            }
        }
        for (name, code) in Self.nicknames { countries[name] = regions[code] }
    }

    /// Postal codes that can't be mistaken for a word, zone or country.
    private static let standalone: Set<String> = ["ny", "nj", "tx", "fl", "ca", "nc", "sc", "nh", "vt", "va", "wi", "mn", "mi",
                                                  "mo", "tn", "ky", "nv", "nm", "ut", "az", "ak", "bc", "qc", "nsw", "qld"]

    /// Large countries where the main zone alone could mislead.
    private static let broad: Set<String> = ["US", "CA", "AU", "BR", "RU", "MX", "ID", "KZ", "MN", "CD", "CL", "PF", "KI", "FM", "GL"]

    private func area(_ key: String, american: Bool, qualifying: Bool = false) -> Region? {
        if key == "georgia", american || qualifying, let state = states[key] { return state }
        if let country = countries[key] { return country }
        if let state = states[key] { return state }
        return qualifying || Self.standalone.contains(key) ? postal[key] : nil
    }

    func region(_ key: String, american: Bool) -> (zone: String, name: String)? {
        guard let region = area(key, american: american) else { return nil }
        if Self.broad.contains(region.code), let city = region.zone.split(separator: "/").last {
            return (region.zone, "\(region.name) (\(city.replacingOccurrences(of: "_", with: " ")))")
        }
        return (region.zone, key == "georgia" && region.code.hasPrefix("US") ? "Georgia, US" : region.name)
    }

    func label(_ city: City) -> String { "\(city.name), \(labels[city.region] ?? city.region)" }

    func city(_ key: String) -> (zone: String, name: String)? {
        named[key]?.first.map { (cities[$0].zone, label(cities[$0])) }
    }

    /// “Cambridge MA”, “Paris Texas” and “Cork Ireland”. When `loose`, also accept a
    /// town that isn't in the data, as long as its country or state has one zone.
    func qualified(_ key: String, loose: Bool, known: (String) -> String?) -> (zone: String, name: String)? {
        let words = key.split(separator: " ").map(String.init)
        guard words.count > 1 else { return nil }
        let splits = (1..<words.count).map { split -> (head: String, areas: [Region]) in
            let tail = words[split...].joined(separator: " ")
            var seen = Set<String>()
            let areas = [area(tail, american: true, qualifying: true), countries[tail]].compactMap { $0 }
            return (words[..<split].joined(separator: " "), areas.filter { seen.insert($0.code).inserted })
        }
        for (head, areas) in splits {
            for area in areas {
                if let match = named[head]?.lazy.map({ cities[$0] }).first(where: {
                    $0.region == area.code || $0.region.hasPrefix(area.code + ".")
                }) { return (match.zone, label(match)) }
            }
        }
        for (head, areas) in splits {
            for area in areas {
                let name = "\(head.capitalized), \(labels[area.code] ?? area.name)"
                if let elsewhere = known(head), area.zones.contains(elsewhere) { return (elsewhere, name) }
                if loose, head.count > 2, area.zones.count == 1 { return (area.zone, name) }
            }
        }
        return nil
    }

    /// Places whose name starts with the search, largest first.
    func search(_ text: String, limit: Int = 30) -> [(zone: String, name: String)] {
        let key = Self.key(text)
        guard !key.isEmpty else { return [] }
        let areas = (countries.filter { $0.key.hasPrefix(key) }.map(\.value) + states.filter { $0.key.hasPrefix(key) }.map(\.value))
        var seen = Set<String>()
        let first = areas.sorted { $0.name < $1.name }.filter { seen.insert($0.code).inserted }.map { ($0.zone, $0.name) }
        let rest = named.filter { $0.key.hasPrefix(key) }.flatMap(\.value).sorted().prefix(limit).map { (cities[$0].zone, label(cities[$0])) }
        return Array((first + rest).prefix(limit))
    }
}
