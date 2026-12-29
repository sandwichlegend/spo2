// The widgets, and how the Live Activity looks. iOS runs them apart from the app, and they read the computers themselves.

import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

@main
struct Widgets: WidgetBundle {
    var body: some Widget {
        OneComputer()
        AllComputers()
        Followed()
    }
}

// MARK: What they read

/// How far back the graphs go. A widget is drawn anew only every so often, so a few minutes would say little.
private let hours: UInt32 = 3
/// iOS decides in the end, and grants some 40 to 70 a day.
private let pace: TimeInterval = 15 * 60

struct Seen: Hashable {
    var name: String, color: UInt32?
    /// Its last one if it didn't answer, or nil if it never did.
    var reading: Reading?
    var answered = true

    /// Made up, for the gallery.
    static func sample(_ name: String, _ color: UInt32, _ cpu: Double) -> Seen {
        let line = (0..<60).map { i -> Double? in cpu + 14 * sin(Double(i) / 5) + 6 * sin(Double(i) * 1.7) }
        return Seen(name: name, color: color, reading: Reading(at: Date.now.timeIntervalSince1970, cpu: cpu, memory: 64, gpu: 21, temperature: 58, watts: 24, down: 300_000, up: 100_000, line: line, span: Double(hours) * 3600))
    }
    static let samples = [sample("studio", 0x2e86ff, 42), sample("nas", 0xf08524, 18), sample("build-box", 0x28b84a, 71)]
}

struct Moment: TimelineEntry {
    var date = Date.now
    var theme: Theme
    var seen: [Seen]
    /// What the widget of all computers shows of each, in large with the graph and in small.
    var main = Metric.cpu, small: Metric? = .memory
}

/// Reads one computer, or else finds what it said last. The widgets keep that for themselves.
private func see(_ computer: Paired, _ graph: Metric) async -> Seen {
    let kept = UserDefaults.standard, key = "last " + computer.server.server + (graph == .cpu ? "" : " " + graph.rawValue)
    if let reading = await computer.read(hours: hours, graph: graph) {
        kept.set(try? JSONEncoder().encode(reading), forKey: key)
        return Seen(name: computer.name, color: computer.color, reading: reading)
    }
    let last = kept.data(forKey: key).flatMap { try? JSONDecoder().decode(Reading.self, from: $0) }
    return Seen(name: computer.name, color: computer.color, reading: last, answered: false)
}

private func look(at computers: [Paired], _ theme: Theme, main: Metric = .cpu, small: Metric? = .memory) async -> Moment {
    let seen = await withTaskGroup(of: (Int, Seen).self) { group in
        for (i, computer) in computers.enumerated() {
            group.addTask { (i, await see(computer, main)) }
        }
        return await group.reduce(into: []) { $0.append($1) }
    }
    return Moment(theme: theme, seen: seen.sorted { $0.0 < $1.0 }.map(\.1), main: main, small: small)
}

struct Computer: AppEntity {
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Computer"
    static let defaultQuery = Computers()
    var id: String
    var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(id)") }
}

struct Computers: EntityQuery {
    func entities(for ids: [String]) async throws -> [Computer] { try await suggestedEntities().filter { ids.contains($0.id) } }
    func suggestedEntities() async throws -> [Computer] { Shared.load().computers.map { Computer(id: $0.name) } }
    func defaultResult() async -> Computer? { try? await suggestedEntities().first }
}

struct Choose: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Computer"
    @Parameter(title: "Computer") var computer: Computer?
}

struct OneProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> Moment { Moment(theme: Shared.load().look.theme, seen: [Seen.samples[0]]) }

    func snapshot(for choice: Choose, in context: Context) async -> Moment {
        context.isPreview ? placeholder(in: context) : await now(choice)
    }

    func timeline(for choice: Choose, in context: Context) async -> Timeline<Moment> {
        Timeline(entries: [await now(choice)], policy: .after(.now + pace))
    }

    private func now(_ choice: Choose) async -> Moment {
        let shared = Shared.load()
        let one = shared.computers.first { $0.name == choice.computer?.id } ?? shared.computers.first
        return await look(at: one.map { [$0] } ?? [], shared.look.theme)
    }
}

/// What a graph from 0 to 100 can show.
enum Large: String, AppEnum {
    case cpu, gpu, memory, pressure, temperature
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Large Reading"
    static let caseDisplayRepresentations: [Large: DisplayRepresentation] = [
        .cpu: "CPU", .gpu: "GPU", .memory: "Memory", .pressure: "Memory pressure", .temperature: "Temperature",
    ]
}

/// What a computer's saved minutes hold, so not its fan or battery.
enum Small: String, AppEnum {
    case nothing, cpu, gpu, memory, pressure, temperature, power, network, disk
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Small Reading"
    static let caseDisplayRepresentations: [Small: DisplayRepresentation] = [
        .nothing: "None", .cpu: "CPU", .gpu: "GPU", .memory: "Memory", .pressure: "Memory pressure", .temperature: "Temperature",
        .power: "Power", .network: "Download", .disk: "Disk",
    ]
}

struct ChooseAll: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Computers"
    /// All of them if the user chose none, so that a new one shows up by itself.
    @Parameter(title: "Computers") var computers: [Computer]?
    @Parameter(title: "Large Reading", default: .cpu) var large: Large
    @Parameter(title: "Small Reading", default: .memory) var small: Small
}

struct AllProvider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> Moment { Moment(theme: Shared.load().look.theme, seen: Seen.samples) }

    func snapshot(for choice: ChooseAll, in context: Context) async -> Moment {
        context.isPreview ? placeholder(in: context) : await now(choice)
    }

    func timeline(for choice: ChooseAll, in context: Context) async -> Timeline<Moment> {
        Timeline(entries: [await now(choice)], policy: .after(.now + pace))
    }

    private func now(_ choice: ChooseAll) async -> Moment {
        let shared = Shared.load()
        // In the order that the user chose them.
        let chosen = (choice.computers ?? []).compactMap { one in shared.computers.first { $0.name == one.id } }
        return await look(at: chosen.isEmpty ? shared.computers : chosen, shared.look.theme, main: Metric(rawValue: choice.large.rawValue) ?? .cpu, small: Metric(rawValue: choice.small.rawValue))
    }
}

/// The button on a widget. iOS reads again after any such button, so it has nothing to do.
struct Refresh: AppIntent {
    static let title: LocalizedStringResource = "Read the Computers Again"
    static let isDiscoverable = false
    func perform() async throws -> some IntentResult { .result() }
}

// MARK: Parts

struct Dot: View {
    var color: UInt32?
    var look: Look
    var body: some View {
        Circle().fill(color.map(hex) ?? look.mute).frame(width: 8, height: 8)
            .overlay { if look.theme != .instrument { Circle().stroke(.black.opacity(0.6), lineWidth: 1) } }
            .accessibilityHidden(true)
    }
}

struct Figure: View {
    var value: Double?
    var of = Metric.cpu
    var size: CGFloat
    var look: Look
    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 1) {
            Text(value.map { "\(Int($0.rounded()))" } ?? "–").font(look.figure(size))
            Text(of == .temperature ? "°" : "%").font(look.figure(of == .temperature ? size * 0.8 : size * 0.45))
        }
        .contentTransition(.numericText(value: value ?? 0))
        .foregroundStyle(look.cpu(at: value)).widgetAccentable().lineLimit(1).minimumScaleFactor(0.6)
        .accessibilityElement().accessibilityLabel("\(of.name) \(of.words(value) ?? "–")")
    }
}

struct CPUName: View {
    var value: Double?
    var of = Metric.cpu
    var look: Look
    var body: some View {
        Text(of.name).lineLimit(1).font(look.words(10.5, strong: true)).foregroundStyle(look.theme == .instrument ? look.cpu(at: value) : look.mute).accessibilityHidden(true)
    }
}

struct Fact: View {
    var name: String, value: String
    var look: Look
    var body: some View {
        HStack(spacing: 4) {
            if !name.isEmpty { Text(name).foregroundStyle(look.mute) }
            Text(value).foregroundStyle(look.ink)
        }
        .font(look.words(11)).lineLimit(1).fixedSize().accessibilityElement(children: .combine)
    }
}

/// A share as a bar.
struct Bar: View {
    var value: Double?
    var look: Look
    var body: some View {
        let round: CGFloat = look.theme == .classic ? 0 : 3
        GeometryReader { room in
            RoundedRectangle(cornerRadius: round).fill(look.track)
            RoundedRectangle(cornerRadius: round).fill(look.bar).frame(width: room.size.width * min(max((value ?? 0) / 100, 0), 1))
        }
        .frame(height: 6).accessibilityHidden(true)
    }
}

struct Memory: View {
    var value: Double?
    var wide: CGFloat
    var look: Look
    var body: some View {
        HStack(spacing: 6) {
            Text("Memory").foregroundStyle(look.mute)
            Bar(value: value, look: look).frame(maxWidth: wide)
            Text(percent(value)).foregroundStyle(look.ink)
        }
        .font(look.words(11)).lineLimit(1).accessibilityElement(children: .combine)
    }
}

/// A graph with the times it begins and ends under it.
struct Past: View {
    var reading: Reading
    var look: Look
    var body: some View {
        VStack(spacing: 2) {
            Graph(line: reading.line, look: look, now: reading.cpu)
            HStack {
                Text(reading.span.map(ago) ?? "")
                Spacer(minLength: 2)
                Text(reading.date, style: .time)
            }
            .font(look.words(9.5)).foregroundStyle(look.mute).lineLimit(1)
        }
    }
}

/// How an old reading looks.
extension View {
    func faded(_ old: Bool) -> some View { opacity(old ? 0.45 : 1) }
}

/// 44 points each way, though it looks smaller.
struct Again<I: AppIntent>: View {
    var intent: I
    var look: Look
    var body: some View {
        Button(intent: intent) {
            Image(systemName: "arrow.clockwise").font(.system(size: 12, weight: .semibold)).foregroundStyle(look.mute)
                .frame(width: 44, height: 44).contentShape(Rectangle())
        }
        .buttonStyle(.plain).accessibilityLabel("Refresh")
    }
}

/// A line along the top or the foot.
struct Line<Inside: View>: View {
    var look: Look
    var foot = false
    var high: CGFloat = 32
    /// Extra room above what is inside.
    var top: CGFloat = 0
    @ViewBuilder var inside: Inside
    var body: some View {
        HStack(spacing: 7) { inside }.padding(.horizontal, 16).padding(.top, top).frame(maxWidth: .infinity, minHeight: high, maxHeight: high).background(look.edge)
            .overlay(alignment: foot ? .top : .bottom) {
                if foot || look.theme == .classic { look.rule.frame(height: 1).padding(.horizontal, look.theme == .classic ? 0 : 16) }
            }
    }
}

struct NoAnswer: View {
    var date: Date
    var look: Look
    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("No answer").font(look.words(14, strong: true)).foregroundStyle(look.ink)
            (Text("at ") + Text(date, style: .time)).font(look.words(11)).foregroundStyle(look.mute)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading).padding(.horizontal, 16)
    }
}

struct Nobody: View {
    var look: Look
    var body: some View {
        Text("Open SpO2 to pair with a computer.").font(look.words(13)).foregroundStyle(look.ink).multilineTextAlignment(.center).padding(16)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

/// For a computer that didn't answer, how old its last reading is.
struct Last: View {
    var reading: Reading
    var look: Look
    var body: some View {
        // After a day the time alone would mislead.
        let today = Date.now.timeIntervalSince(reading.date) < 20 * 3600
        (Text("Last reading ") + (today ? Text(reading.date, style: .time) : Text(reading.date, style: .date))).font(look.words(11)).foregroundStyle(look.mute).lineLimit(1).minimumScaleFactor(0.8)
    }
}

/// One computer across the screen, as on the app's first page.
struct Wide<End: View>: View {
    var name: String, color: UInt32?
    var reading: Reading
    var look: Look
    /// Whether the reading isn't from now, and whether that is as the computer doesn't answer.
    var old = false, silent = false
    /// After the name.
    @ViewBuilder var end: End

    var body: some View {
        VStack(spacing: 0) {
            Line(look: look) {
                Dot(color: silent ? nil : color, look: look)
                Text(name).font(look.words(13.5, strong: true)).foregroundStyle(look.ink).lineLimit(1)
                Spacer(minLength: 4)
                end
            }
            HStack(alignment: .center, spacing: 14) {
                Past(reading: reading, look: look)
                VStack(alignment: .leading, spacing: -2) {
                    CPUName(value: reading.cpu, look: look)
                    Figure(value: reading.cpu, size: 42, look: look)
                }
                .frame(width: 88, alignment: .leading)
            }
            .faded(old).padding(.horizontal, 16).padding(.top, 8).padding(.bottom, 4)
            Line(look: look, foot: true) {
                if silent {
                    Last(reading: reading, look: look)
                    Spacer(minLength: 4)
                } else {
                    Memory(value: reading.memory, wide: 46, look: look)
                    Spacer(minLength: 4)
                    Text(facts(reading)).font(look.words(11)).foregroundStyle(look.ink).lineLimit(1)
                    Spacer(minLength: 4)
                    Fact(name: "↓", value: perSecond(reading.down), look: look)
                }
            }
        }
    }
}

// MARK: The widgets

struct OneView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.widgetRenderingMode) private var mode
    var moment: Moment

    private var look: Look { Look(theme: moment.theme, plain: mode == .fullColor) }

    var body: some View {
        content
            .containerBackground(for: .widget) { if isAccessory { Color.clear } else { look.background } }
            .widgetURL(moment.seen.first.flatMap { link($0.name) })
    }

    private var isAccessory: Bool { [.accessoryCircular, .accessoryRectangular, .accessoryInline].contains(family) }

    @ViewBuilder private var content: some View {
        let one = moment.seen.first, reading = one?.reading
        switch family {
        case .accessoryInline:
            Text(one.map { "\($0.name) \($0.answered ? "CPU " + percent(reading?.cpu) : "no answer")" } ?? "SpO2")
        case .accessoryCircular:
            let reading = one?.answered == true ? reading : nil
            Gauge(value: (reading?.cpu ?? 0) / 100) { Text("CPU") } currentValueLabel: { Text(reading?.cpu.map { "\(Int($0.rounded()))" } ?? "–") }
                .gaugeStyle(.accessoryCircular).accessibilityLabel(one?.name ?? "SpO2").accessibilityValue(percent(reading?.cpu))
        case .accessoryRectangular:
            VStack(alignment: .leading, spacing: 1) {
                Text(one?.name ?? "SpO2").font(.headline).lineLimit(1).widgetAccentable()
                if let reading, one?.answered == true {
                    Text("CPU \(percent(reading.cpu))  Mem \(percent(reading.memory))").font(.system(size: 13).monospacedDigit()).lineLimit(1).minimumScaleFactor(0.8)
                    Graph(line: reading.line, look: Look(theme: .instrument, plain: false), now: 0)
                } else {
                    Text(one == nil ? "Open to pair" : "No answer").font(.system(size: 13))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        case .systemSmall: if let one { small(one) } else { Nobody(look: look) }
        default: if let one { medium(one) } else { Nobody(look: look) }
        }
    }

    private func small(_ one: Seen) -> some View {
        VStack(spacing: 0) {
            Line(look: look) {
                Dot(color: one.answered ? one.color : nil, look: look)
                Text(one.name).font(look.words(13, strong: true)).foregroundStyle(look.ink).lineLimit(1)
                Spacer(minLength: 24)
            }
            if let reading = one.reading {
                VStack(alignment: .leading, spacing: 3) {
                    HStack(alignment: .lastTextBaseline) {
                        VStack(alignment: .leading, spacing: -2) {
                            CPUName(value: reading.cpu, look: look)
                            Figure(value: reading.cpu, size: 28, look: look)
                        }
                        Spacer(minLength: 2)
                        if let peak = reading.line.compactMap({ $0 }).max() {
                            Text("Peak \(percent(peak))").font(look.words(10)).foregroundStyle(look.mute).lineLimit(1).minimumScaleFactor(0.8)
                        }
                    }
                    Past(reading: reading, look: look)
                }
                .faded(!one.answered).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 16).padding(.top, look.theme == .classic ? 4 : 0).padding(.bottom, 3)
                Line(look: look, foot: true) {
                    if one.answered {
                        Memory(value: reading.memory, wide: .infinity, look: look)
                    } else {
                        Text("No answer").font(look.words(11, strong: true)).foregroundStyle(look.ink)
                        Spacer(minLength: 0)
                    }
                }
            } else {
                NoAnswer(date: moment.date, look: look)
            }
        }
        .overlay(alignment: .topTrailing) { Again(intent: Refresh(), look: look).offset(y: -6) }
    }

    private func medium(_ one: Seen) -> some View {
        Group {
            if let reading = one.reading {
                Wide(name: one.name, color: one.color, reading: reading, look: look, old: !one.answered, silent: !one.answered) {
                    if !one.answered { Text("No answer").font(look.words(11, strong: true)).foregroundStyle(look.ink).padding(.trailing, 22) }
                }
            } else {
                VStack(spacing: 0) {
                    Line(look: look) {
                        Dot(color: nil, look: look)
                        Text(one.name).font(look.words(13.5, strong: true)).foregroundStyle(look.ink).lineLimit(1)
                        Spacer()
                    }
                    NoAnswer(date: moment.date, look: look)
                }
            }
        }
        .overlay(alignment: .topTrailing) { Again(intent: Refresh(), look: look).offset(y: -6) }
    }
}

struct OneComputer: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: "computer", intent: Choose.self, provider: OneProvider()) { OneView(moment: $0) }
            .configurationDisplayName("Computer").description("One computer’s CPU over the last three hours.")
            .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular, .accessoryRectangular, .accessoryInline])
            .contentMarginsDisabled()
    }
}

/// The small reading in a row: a share as a bar, anything else in words.
struct Little: View {
    var metric: Metric, value: Double?
    var look: Look
    var body: some View {
        let words = metric.words(value) ?? "–", isShare = [.cpu, .gpu, .memory, .pressure].contains(metric)
        VStack(alignment: .leading, spacing: isShare ? 3 : 1) {
            Text(metric == .memory ? "Mem" : metric == .network ? "Down" : metric.name).font(look.words(9.5)).foregroundStyle(look.mute)
            if isShare { Bar(value: value, look: look) } else { Text(words).font(look.words(11)).foregroundStyle(look.ink).minimumScaleFactor(0.8) }
        }
        .frame(width: [.network, .disk].contains(metric) ? 52 : metric == .pressure ? 42 : 32, alignment: .leading)
        .accessibilityElement().accessibilityLabel("\(metric.name) \(words)")
    }
}

struct AllView: View {
    @Environment(\.widgetFamily) private var family
    @Environment(\.widgetRenderingMode) private var mode
    var moment: Moment

    var body: some View {
        let look = Look(theme: moment.theme, plain: mode == .fullColor)
        let room = family == .systemLarge ? 7 : 3, more = moment.seen.count - room
        let about = [moment.main == .cpu ? nil : moment.main.name, more > 0 ? "+\(more) more" : nil].compactMap { $0 }.joined(separator: " · ")
        Group {
            if moment.seen.isEmpty { Nobody(look: look) } else {
                VStack(spacing: 0) {
                    // The words begin as far from the top as from the side.
                    Line(look: look, high: 37, top: 5) {
                        Text("Computers").font(look.words(13.5, strong: true)).foregroundStyle(look.ink)
                        Text(about).font(look.words(11)).foregroundStyle(look.mute).lineLimit(1)
                        Spacer()
                        Text(moment.date, style: .time).font(look.words(11)).foregroundStyle(look.mute).padding(.trailing, 22)
                    }
                    VStack(spacing: 0) {
                        ForEach(moment.seen.prefix(room), id: \.name) { one in
                            if one != moment.seen.first { look.rule.frame(height: 1).padding(.horizontal, 16) }
                            if let url = link(one.name) { Link(destination: url) { row(one, look) } }
                        }
                    }
                    // The last graph ends as far from the edge as the header's words begin.
                    .padding(.bottom, 8).frame(maxHeight: .infinity, alignment: .top)
                }
                .overlay(alignment: .topTrailing) { Again(intent: Refresh(), look: look).offset(y: -1) }
            }
        }
        .containerBackground(for: .widget) { look.background }
    }

    private func row(_ one: Seen, _ look: Look) -> some View {
        HStack(spacing: 8) {
            Dot(color: one.answered ? one.color : nil, look: look)
            Text(one.name).font(look.words(13, strong: true)).foregroundStyle(look.ink).minimumScaleFactor(0.8).frame(maxWidth: .infinity, alignment: .leading)
            if let reading = one.reading, one.answered {
                let value = reading[moment.main], words = moment.main.words(value) ?? "–"
                Graph(line: reading.line, look: look, now: value).frame(width: 74).frame(maxHeight: 32).padding(.vertical, 7)
                if let small = moment.small { Little(metric: small, value: reading[small], look: look) }
                Text(words).font(look.words(19, strong: true)).foregroundStyle(look.cpu(at: value)).widgetAccentable().minimumScaleFactor(0.7).frame(width: 50, alignment: .trailing)
                    .accessibilityLabel("\(moment.main.name) \(words)")
            } else {
                VStack(alignment: .trailing, spacing: 1) {
                    Text("No answer").font(look.words(11, strong: true)).foregroundStyle(look.ink)
                    if let reading = one.reading { Last(reading: reading, look: look) }
                }
            }
        }
        .lineLimit(1).padding(.horizontal, 16).frame(maxHeight: 72).contentShape(Rectangle())
    }
}

struct AllComputers: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: "computers", intent: ChooseAll.self, provider: AllProvider()) { AllView(moment: $0) }
            .configurationDisplayName("Computers").description("Several computers at once. It shows them all until you choose some.")
            .supportedFamilies([.systemMedium, .systemLarge])
            .contentMarginsDisabled()
    }
}

// MARK: The Live Activity

/// "Live", or how old the reading is once the app can't send any more.
struct Age: View {
    var reading: Reading
    var live: Bool
    var look: Look
    var body: some View {
        if live {
            HStack(spacing: 5) {
                Circle().fill(hex(0x28b84a)).frame(width: 6, height: 6)
                Text("Live").font(look.words(11)).foregroundStyle(look.mute)
            }
        } else {
            HStack(spacing: 0) {
                (Text("As of ") + Text(reading.date, style: .time)).font(look.words(11)).foregroundStyle(look.mute)
                Again(intent: RefreshFollowed(), look: look).padding(.trailing, -16)
            }
        }
    }
}

/// How busy the CPU is, in the computer's colour.
struct Ring: View {
    var value: Double?, color: UInt32?
    var look: Look
    var body: some View {
        let ink = color.map(hex) ?? look.cpu
        Circle().stroke(ink.opacity(0.3), lineWidth: 3)
            .overlay { Circle().trim(from: 0, to: min(max((value ?? 0) / 100, 0), 1)).stroke(ink, style: StrokeStyle(lineWidth: 3, lineCap: .round)).rotationEffect(.degrees(-90)) }
            .padding(1.5)
    }
}

/// The small readings, those that the computer has.
struct Others: View {
    var shown: Follow.Shown
    var look: Look
    var body: some View {
        let some = shown.look.others.compactMap { metric in metric.words(shown.reading[metric]).map { (metric, $0) } }
        HStack(spacing: 6) {
            ForEach(some, id: \.0) { metric, words in
                if metric != some.first?.0 { Spacer(minLength: 0) }
                Fact(name: metric.sign, value: words, look: look).accessibilityLabel("\(metric.name) \(words)")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// The Live Activity on the Lock Screen.
struct Strip: View {
    var name: String, color: UInt32?
    var shown: Follow.Shown
    var live: Bool
    var body: some View {
        let look = Look(theme: shown.look.theme), main = shown.look.main, value = shown.reading[main]
        VStack(spacing: 0) {
            Line(look: look, high: 30) {
                Dot(color: color, look: look)
                Text(name).font(look.words(13.5, strong: true)).foregroundStyle(look.ink).lineLimit(1)
                Spacer(minLength: 4)
                Age(reading: shown.reading, live: live, look: look)
            }
            HStack(spacing: 14) {
                Graph(line: shown.reading.line, look: look, now: value)
                VStack(alignment: .leading, spacing: -3) {
                    CPUName(value: value, of: main, look: look)
                    Figure(value: value, of: main, size: 30, look: look)
                }
                .frame(width: 76, alignment: .leading)
            }
            .faded(!live).padding(.horizontal, 16).padding(.vertical, 4).frame(height: 50)
            if shown.look.others.isEmpty { Color.clear.frame(height: 6) } else {
                Line(look: look, foot: true, high: 28) { Others(shown: shown, look: look) }
            }
        }
        .background { look.background }
    }
}

struct Followed: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: Follow.self) { context in
            let shown = context.attributes.open(context.state), look = Look(theme: shown.look.theme)
            Strip(name: context.attributes.name, color: context.attributes.color, shown: shown, live: shown.live && !context.isStale)
            // Also on an activity that lies under another, of which iOS shows nothing else.
            .activityBackgroundTint(look.ground)
            .activitySystemActionForegroundColor(look.ink)
            .widgetURL(link(context.attributes.name))
        } dynamicIsland: { context in
            // The island is always black, so only one of the themes fits.
            let shown = context.attributes.open(context.state)
            let look = Look(theme: .instrument), reading = shown.reading, main = shown.look.main, value = reading[main], live = shown.live && !context.isStale
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    HStack(spacing: 6) {
                        Dot(color: context.attributes.color, look: look)
                        Text(context.attributes.name).font(look.words(14, strong: true)).lineLimit(1)
                    }
                    .padding(.leading, 4).frame(maxHeight: .infinity)
                }
                DynamicIslandExpandedRegion(.trailing) { Age(reading: reading, live: live, look: look).padding(.trailing, 4).frame(maxHeight: .infinity) }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(spacing: 6) {
                        HStack(spacing: 14) {
                            Graph(line: reading.line, look: look, now: value).frame(height: 44)
                            VStack(alignment: .leading, spacing: -2) {
                                CPUName(value: value, of: main, look: look)
                                Figure(value: value, of: main, size: 36, look: look)
                            }
                            .frame(width: 78, alignment: .leading)
                        }
                        .faded(!live)
                        look.rule.frame(height: 1)
                        Others(shown: shown, look: look)
                        // Clear of the island's round corners.
                        .padding(.horizontal, 8)
                    }
                    .padding(.horizontal, 4)
                }
            } compactLeading: {
                Ring(value: value, color: context.attributes.color, look: look).frame(width: 20, height: 20).faded(!live).accessibilityLabel(context.attributes.name)
            } compactTrailing: {
                Text(main.words(value) ?? "–").font(look.words(14, strong: true)).contentTransition(.numericText(value: value ?? 0)).foregroundStyle(live ? look.cpu(at: value) : look.mute).accessibilityLabel("\(main.name) \(main.words(value) ?? "–")")
            } minimal: {
                Ring(value: value, color: context.attributes.color, look: look).faded(!live)
                    .overlay { Text(value.map { "\(Int($0.rounded()))" } ?? "–").font(look.words(10, strong: true)).foregroundStyle(live ? look.cpu(at: value) : look.mute) }
                    .accessibilityElement().accessibilityLabel("\(main.name) \(main.words(value) ?? "–")")
            }
            .keylineTint(look.cpu).widgetURL(link(context.attributes.name))
        }
    }
}
