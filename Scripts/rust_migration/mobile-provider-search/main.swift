// CANDIDATE

@inline(never) func released(_ options: [MobileProviderOption], _ query: String)
  -> [MobileProviderOption]
{
  // RELEASED
}
@inline(never) func migrated(_ options: [MobileProviderOption], _ query: String)
  -> [MobileProviderOption]
{
  options.matchingProviderQuery(query)
}
struct Generator {
  var state: UInt64 = 0x3d20_5fac_818a_ad8d
  mutating func number(_ bound: Int) -> Int {
    state = state &* 6_364_136_223_846_793_005 &+ 103
    return Int((state >> 32) % UInt64(bound))
  }
}

let atoms = [
  "a", "A", "I", "i", "\u{0130}", "ı", "ß", "ss", "ſ", "K", "K", "o", "ö", "\u{301}", "\u{308}",
  "Å", "가", "가", "Ａ", "ｱ", "ア", "é", "éclair", "e\u{301}", "ς", "Σ", "σ", "ﬃ", "Æ", "丁", "豈", "👩🏽‍💻",
  "🪼", "\u{FE0F}", "\u{200D}", "\u{00AD}", "\u{FEFF}", "\t", " ", "-", ".", "_", "Ch", "CH", "Dzs",
  "İstanbul", "-42", "Ç", "œ", "ñ", "\u{366}",
]
var rng = Generator()
func randomText(_ g: inout Generator, _ maximum: Int) -> String {
  var s = ""
  for _ in 0..<g.number(maximum + 1) { s += atoms[g.number(atoms.count)] }
  return s
}
if CommandLine.arguments.contains("--restored") {
  let names = [
    "Service 80", "work\0report", "república\0", "REG\0ion", "İstanbul", "a\0b", "A\0B", "e\u{301}",
  ]
  let rows = names.enumerated().map {
    MobileProviderOption(
      id: names[names.count - 1 - $0.offset], name: $0.element, phase: String($0.offset))
  }
  let locale = Locale.current as CFLocale
  for query in ["work\0", "REG\0", "a\0b", "A\0B", "x\0z", "repu\u{301}blica\0", "repo", "İs"] {
    func contains(_ s: String) -> Bool {
      let cf = s as CFString
      return CFStringFindWithOptionsAndLocale(
        cf, query as CFString, CFRangeMake(0, CFStringGetLength(cf)),
        [.compareCaseInsensitive, .compareNonliteral], locale, nil)
    }
    let expected = rows.filter { contains($0.name) || contains($0.id) }
    precondition(migrated(rows, query) == expected)
    print(
      Locale.current.identifier, Data(query.utf8).base64EncodedString(),
      expected.compactMap(\.phase).joined(separator: ","))
  }
} else if CommandLine.arguments.contains("--compare") {
  var options = atoms.enumerated().map {
    MobileProviderOption(
      id: $0.element, name: atoms[atoms.count - 1 - $0.offset], phase: String($0.offset))
  }
  for i in 0..<140 {
    options.append(
      MobileProviderOption(
        id: i % 9 == 0 ? options[0].id : randomText(&rng, 5), name: randomText(&rng, 8),
        phase: String(i + atoms.count)))
  }
  options.append(MobileProviderOption(id: "x\0test", name: "foo\0bar", phase: "1789"))
  let synthetic = (0..<360).map { _ in randomText(&rng, 4) }
  var checksum = 0
  var n = 0
  for query in atoms + synthetic + ["", "Service 4", "\u{ffff}"] {
    let before = released(options, query)
    let after = migrated(options, query)
    if before != after {
      let missing = before.filter { !after.contains($0) }
      let extra = after.filter { !before.contains($0) }
      let failure = [
        query, String(describing: missing.prefix(8)), String(describing: extra.prefix(8)),
      ]
      print("DIFF", failure, Locale.current.identifier)
      exit(1)
    }
    for p in after { checksum &+= Int(p.phase!)! }
    n += 1
  }
  print(Locale.current.identifier, n, options.count, checksum)
} else {
  var samples = [[String: Any]]()
  for count in [4, 82, 100] {
    var providers = (0..<count).map {
      MobileProviderOption(id: "service-" + String($0), name: "Service " + String($0))
    }
    providers[0] = MobileProviderOption(id: "codex", name: "Codex")
    providers[1] = MobileProviderOption(id: "claude", name: "클로드")
    let queries = ["s", "serv", "8", "Service 7", "service-", "no match", "클로", "CLAUDE", ""]
    var checksums = [String: Int]()
    for round in 0..<9 {
      let names = ["single", "settings", "show", "candidate"]
      for mode in names[(round % 4)...] + names[..<(round % 4)] {
        var checksum = 0
        let start = DispatchTime.now().uptimeNanoseconds
        let cpu = clock()
        for _ in 0..<9 {
          for q in queries {
            let rows = mode == "candidate" ? migrated(providers, q) : released(providers, q)
            let empty: Bool
            let header: Int
            if mode == "settings" || mode == "show" {
              empty = released(providers, q).isEmpty
            } else {
              empty = rows.isEmpty
            }
            if mode == "settings" {
              header = released(providers, q).count
            } else {
              header = rows.count
            }
            checksum += rows.count + header + (empty ? 1 : 0) + (rows.first?.id.utf8.count ?? 0)
          }
        }
        samples.append([
          "count": count, "round": round, "mode": mode,
          "wallNs": DispatchTime.now().uptimeNanoseconds - start, "cpuUs": clock() - cpu,
        ])
        checksums[String(mode)] = checksum
      }
    }
    precondition(Set(checksums.values).count == 1)
  }
  FileHandle.standardOutput.write(try! JSONSerialization.data(withJSONObject: samples))
}
