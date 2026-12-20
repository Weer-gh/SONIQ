import SwiftUI
import AVFoundation

struct Tile:ButtonStyle {
    func makeBody(configuration:Configuration) -> some View {
        configuration.label.lineLimit(1).padding(.horizontal,12).frame(height:32)
            .background(Color(white:configuration.isPressed ? 0.23:0.105),in:RoundedRectangle(cornerRadius:13))
            .contentShape(Rectangle())
    }
}

struct Choices:View {
    let labels:[String]
    @Binding var selection:Int
    var compact = false
    @State var open = false
    var body:some View {
        Button { open.toggle() } label:{
            HStack(spacing:4) {
                Text(compact && selection == 0 ? tr("Date added","По дате") : labels[selection])
                    .font(.system(size:12)).lineLimit(1).minimumScaleFactor(0.85)
                Spacer(minLength:0)
                Image(systemName:"chevron.down").font(.caption)
            }.frame(width:compact ? 92:145)
        }.buttonStyle(Tile()).popover(isPresented:$open,arrowEdge:.bottom) {
            VStack(spacing:2) {
                ForEach(labels.indices,id:\.self) { i in
                    Button { selection = i; open = false } label:{
                        HStack { Text(labels[i]); Spacer(); if i == selection { Image(systemName:"checkmark") } }
                            .frame(width:145).padding(.vertical,9).contentShape(Rectangle())
                    }.buttonStyle(.plain)
                }
            }.padding(.horizontal,12).padding(.vertical,6).background(Color(white:0.105)).preferredColorScheme(.dark)
        }
    }
}

struct Tabs:View {
    @Binding var second:Bool
    var titles:[String] = []
    var body: some View {
        HStack(spacing:0) {
            ForEach(0..<2,id:\.self) { i in
                Button { withAnimation(.easeOut(duration:0.16)) { second = i == 1 } } label:{
                    Group {
                        if titles.isEmpty { Image(systemName:i == 0 ? "square.grid.2x2":"list.bullet").frame(width:52) }
                        else { Text(titles[i]).font(.system(size:12)).lineLimit(1).frame(maxWidth:.infinity) }
                    }.frame(height:32).foregroundStyle(second == (i == 1) ? .white : Color(white:0.67))
                    .background(second == (i == 1) ? Color(white:0.205):.clear,in:Capsule()).contentShape(Capsule())
                }.buttonStyle(.plain)
            }
        }.background(Color(white:0.08),in:Capsule())
    }
}

struct Bars:View {
    let playing:Bool
    @Environment(\.accessibilityReduceMotion) var reduced
    var body: some View {
        TimelineView(.animation(minimumInterval:1/24,paused:!playing || reduced)) { time in
            HStack(alignment:.bottom,spacing:2) {
                ForEach(0..<3,id:\.self) { i in
                    let phase = time.date.timeIntervalSinceReferenceDate * (7+Double(i)) + Double(i)
                    Capsule().frame(width:3,height:playing && !reduced ? 10+6*sin(phase):CGFloat(5+i*4))
                }
            }.frame(width:16,height:17,alignment:.bottom)
        }
    }
}

struct SoundControl:View {
    @ObservedObject var output:Output
    var body:some View {
        HStack {
            Button { output.toggle() } label:{
                Image(systemName:output.muted || output.level == 0 ? "speaker.slash":"speaker.wave.2").frame(width:22)
            }
            Rail(value:Binding(get:{output.muted ? 0:output.level},set:output.set)).frame(width:110).accessibilityLabel(tr("System volume","Системная громкость"))
        }.disabled(!output.adjustable)
        .help(output.adjustable ? output.name : tr("Fixed output volume","Фиксированная громкость выхода"))
    }
}

struct Details:View {
    let song:Song
    @ObservedObject var output:Output
    @Environment(\.dismiss) var dismiss
    var body:some View {
        VStack(alignment:.leading,spacing:16) {
            HStack {
                Text(tr("Track details","Сведения о треке")).foregroundStyle(.secondary)
                Spacer()
                Button { dismiss() } label:{ Image(systemName:"xmark") }.keyboardShortcut(.cancelAction)
            }
            HStack(spacing:14) {
                Cover(song:song).frame(width:76,height:76)
                VStack(alignment:.leading) { Text(song.title).font(.title2.bold()); Text(song.artist).foregroundStyle(.secondary) }
            }
            VStack(alignment:.leading,spacing:12) {
                Text(tr("Audio file","Аудиофайл")).bold()
                LabeledContent(tr("Album","Альбом"),value:song.album)
                LabeledContent(tr("Format","Формат"),value:song.quality)
                LabeledContent(tr("Duration","Длительность"),value:clock(song.duration))
                Text(song.id).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
            }.padding().background(Color(white:0.1),in:RoundedRectangle(cornerRadius:16))
            VStack(alignment:.leading,spacing:12) {
                Text(tr("System output","Системный выход")).bold()
                LabeledContent(tr("Device","Устройство"),value:output.name)
                if output.rate > 0 { LabeledContent(tr("Nominal rate","Номинальная частота"),value:String(format:"%g kHz",output.rate/1000)) }
            }.padding().background(Color(white:0.1),in:RoundedRectangle(cornerRadius:16))
        }.padding(24).frame(width:445).background(Color(white:0.055)).buttonStyle(.plain).preferredColorScheme(.dark)
    }
}

struct Sources:View {
    @ObservedObject var library:Library
    @Binding var ru:Bool
    @State var removal:[String] = []
    private var sources:[String:[String]] {
        Dictionary(grouping:library.data.files) { path in
            path.hasSuffix("/") ? path : (path as NSString).deletingLastPathComponent
        }
    }
    var body:some View {
        VStack(spacing:18) {
            HStack {
                Text(tr("Language","Язык")); Spacer()
                Choices(labels:["English","Русский"],selection:Binding(get:{ru ? 1:0},set:{ru = $0 == 1}))
            }
            Divider()
            HStack {
                Text(tr("Music sources","Источники музыки")).font(.headline)
                Spacer()
                Button { library.reload() } label:{Image(systemName:"arrow.clockwise")}.help(tr("Rescan","Обновить"))
                Button { library.choose(foldersOnly:true) } label:{Label(tr("Add folder","Добавить папку"),systemImage:"folder.badge.plus")}
            }.buttonStyle(Tile()).disabled(library.loading)
            ScrollView {
                LazyVStack(alignment:.leading,spacing:10) {
                    let groups = sources
                    ForEach(groups.keys.sorted(),id:\.self) { path in
                        let entries = groups[path] ?? []
                        let folder = path.hasSuffix("/")
                        HStack(spacing:12) {
                            Image(systemName:folder ? "folder":"music.note.list")
                            VStack(alignment:.leading,spacing:4) {
                                Text(URL(fileURLWithPath:path).lastPathComponent).fontWeight(.medium)
                                Text(path).font(.caption).foregroundStyle(.secondary).truncationMode(.middle).help(path)
                                if !folder {
                                    Text(tr("Individual files","Отдельные файлы") + " · " + String(entries.count)).font(.caption).foregroundStyle(.secondary)
                                }
                            }.lineLimit(1)
                            Spacer()
                            Button { removal = entries } label:{ Image(systemName:"minus.circle").padding(6) }
                                .disabled(library.loading).help(tr("Remove source","Убрать источник"))
                        }.padding(10).background(Color(white:0.085),in:RoundedRectangle(cornerRadius:14))
                    }
                }.padding(.trailing,18)
            }
            Text("SONIQ 1.15 · by weer").foregroundStyle(.secondary)
        }.alert(tr("Remove source?","Убрать источник?"),isPresented:Binding(get:{!removal.isEmpty},set:{if !$0 { removal = [] }})) {
            Button(tr("Remove","Убрать"),role:.destructive){ library.remove(removal) }
            Button(tr("Cancel","Отмена"),role:.cancel){}
        } message:{Text(tr("Files will remain on disk.","Файлы останутся на диске."))}
    }
}

struct SeekBar:View {
    let audio:AVAudioPlayer?
    @State private var preview:Double?
    var body:some View {
        TimelineView(.periodic(from:.now,by:0.1)) { _ in
            let end = audio?.duration ?? 0
            HStack {
                Text(clock(preview ?? audio?.currentTime ?? 0))
                Rail(value:Binding(get:{ preview ?? audio?.currentTime ?? 0 },
                                   set:{ audio?.currentTime = $0 }),
                     upper:max(0.001,end),scrub:{ preview = $0 })
                    .disabled(end == 0).accessibilityLabel(tr("Position","Позиция"))
                Text(clock(end))
            }.font(.caption.monospacedDigit())
        }
    }
}

struct Rail:View {
    @Binding var value:Double
    var upper:Double = 1
    var scrub:((Double?) -> Void)?
    @Environment(\.isEnabled) private var enabled
    @State private var drag:Double?
    var body:some View {
        GeometryReader { area in
            let length = max(1,area.size.width-12)
            let fraction = min(1,max(0,(drag ?? value)/upper))
            ZStack(alignment:.leading) {
                Capsule().fill(Color(white:0.19)).frame(height:3)
                Capsule().fill(.white).frame(width:6+length*fraction,height:3)
                Circle().fill(.white).frame(width:12,height:12).offset(x:length*fraction)
            }.frame(maxHeight:.infinity).contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance:0).onChanged { event in
                guard enabled else { return }
                let target = upper*min(1,max(0,(event.location.x-6)/length))
                drag = target
                if let scrub { scrub(target) } else { value = target }
            }.onEnded { event in
                if enabled, let scrub {
                    value = upper*min(1,max(0,(event.location.x-6)/length))
                    scrub(nil)
                }
                drag = nil
            })
        }.frame(height:18).opacity(enabled ? 1:0.45)
        .accessibilityElement().accessibilityValue(Text("\(Int(value/upper*100))%"))
        .accessibilityAdjustableAction { direction in
            if enabled { value = min(upper,max(0,value + (direction == .increment ? 1 : -1)*upper/20)) }
        }
    }
}
