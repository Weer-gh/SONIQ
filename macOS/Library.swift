import UniformTypeIdentifiers
import SwiftUI
import AVFoundation

struct Song: Identifiable {
    let url: URL
    var id: String { url.path }
    let title, artist, album, albumArtist, genre, quality: String
    let disc, number: Int
    let duration: Double
    var image: NSImage?
    var albumID: String { album.lowercased() + "\n" + albumArtist.lowercased() }
    init?(_ file: URL) {
        guard let audio = try? AVAudioFile(forReading: file), audio.length > 0 else { return nil }
        url = file
        let format = audio.fileFormat
        duration = Double(audio.length) / format.sampleRate
        let description = format.streamDescription.pointee
        let bits = description.mFormatID == kAudioFormatFLAC
            ? [0,16,20,24,32][Int(min(description.mFormatFlags,4))]
            : Int(description.mBitsPerChannel)
        quality = file.pathExtension.uppercased() + (bits > 0 ? " · \(bits) bit" : "") + String(format:" · %g kHz", format.sampleRate / 1000)
        let asset = AVURLAsset(url: file)
        let tags = asset.metadata + asset.commonMetadata
        func item(_ keys: String...) -> AVMetadataItem? {
            tags.first { keys.contains(String(describing: $0.key ?? "" as NSString).uppercased()) || keys.contains($0.commonKey?.rawValue.uppercased() ?? "") }
        }
        title = item("TITLE","TIT2")?.stringValue ?? file.deletingPathExtension().lastPathComponent
        artist = item("ARTIST","TPE1")?.stringValue ?? "—"
        album = item("ALBUM","ALBUMNAME","TALB")?.stringValue ?? file.deletingLastPathComponent().lastPathComponent
        albumArtist = item("ALBUMARTIST","TPE2","AART")?.stringValue ?? artist
        genre = item("GENRE","TCON","TYPE")?.stringValue ?? "—"
        disc = Int(item("DISCNUMBER","TPOS")?.stringValue?.prefix(while: { $0.isNumber }) ?? "") ?? 1
        number = Int(item("TRACKNUMBER","TRCK")?.stringValue?.prefix(while: { $0.isNumber }) ?? "") ?? 0
        image = Self.artwork(tags,file)
    }
    private static func artwork(_ tags:[AVMetadataItem],_ file:URL) -> NSImage? {
        func decode(_ data:Data) -> NSImage? {
            guard let src = CGImageSourceCreateWithData(data as CFData,nil),
                  let thumb = CGImageSourceCreateThumbnailAtIndex(src,0,[
                    kCGImageSourceCreateThumbnailFromImageAlways:true,
                    kCGImageSourceCreateThumbnailWithTransform:true,
                    kCGImageSourceThumbnailMaxPixelSize:600] as CFDictionary) else { return nil }
            return NSImage(cgImage:thumb,size:.zero)
        }
        for item in tags {
            let key = String(describing:item.key ?? "" as NSString).uppercased()
            guard item.commonKey == .commonKeyArtwork || ["ARTWORK","APIC","METADATA_BLOCK_PICTURE","COVR","COVERART"].contains(key) else { continue }
            if let bytes = item.dataValue ?? (item.value as? NSDictionary)?["data"] as? Data,
               let cover = decode(bytes) { return cover }
            if let text = item.stringValue, let bytes = Data(base64Encoded:text,options:.ignoreUnknownCharacters),
               let cover = decode(bytes) { return cover }
        }
        // Some FLAC files expose their native PICTURE block only in the file stream.
        if file.pathExtension.lowercased() == "flac", let handle = try? FileHandle(forReadingFrom:file) {
            defer { try? handle.close() }
            if (try? handle.read(upToCount:4)) == Data("fLaC".utf8) {
                for _ in 0..<256 {
                    guard let header = try? handle.read(upToCount:4), header.count == 4 else { break }
                    let length = header.dropFirst().reduce(0){ $0 * 256 + Int($1) }
                    if header[0] & 127 == 6 {
                        guard let block = try? handle.read(upToCount:length) else { break }
                        var offset = 4
                        func integer() -> Int? {
                            guard offset+4 <= block.count else { return nil }
                            defer { offset += 4 }
                            return block[offset..<offset+4].reduce(0){ $0 * 256 + Int($1) }
                        }
                        guard let mime = integer() else { break }
                        offset += mime
                        guard let description = integer() else { break }
                        offset += description + 16
                        guard let size = integer(), offset+size <= block.count else { break }
                        if let cover = decode(block.subdata(in:offset..<offset+size)) { return cover }
                    } else if let pos = try? handle.offset() { try? handle.seek(toOffset:pos+UInt64(length)) }
                    if header[0] & 128 != 0 { break }
                }
            }
        }
        let folder = file.deletingLastPathComponent()
        let files = (try? FileManager.default.contentsOfDirectory(at:folder,includingPropertiesForKeys:nil)) ?? []
        for stem in [file.deletingPathExtension().lastPathComponent.lowercased(),"cover","folder","front","album","albumart"] {
            for url in files where url.deletingPathExtension().lastPathComponent.lowercased() == stem &&
                ["jpg","jpeg","png","webp","heic"].contains(url.pathExtension.lowercased()) {
                if let data = try? Data(contentsOf:url,options:.mappedIfSafe), let cover = decode(data) { return cover }
            }
        }
        return nil
    }
}

func clock(_ seconds: Double) -> String {
    String(format:"%d:%02d",Int(seconds)/60,Int(seconds)%60)
}

struct CollectionData: Codable {
    var files = [String]()
    var favorites = Set<String>()
    var lists = [String:[String]]()
}

class Library: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published var data = CollectionData() {
        didSet { UserDefaults.standard.set(try? JSONEncoder().encode(data),forKey:"collection") }
    }
    @Published var tracks = [Song]()
    @Published var loading = false
    @Published var error = ""
    @Published var queue = [Song]()
    @Published var index = 0
    @Published var playing = false
    @Published var looping = false
    @Published var shuffled = false

    var player: AVAudioPlayer?
    var original = [Song]()
    var current: Song? { queue.indices.contains(index) ? queue[index] : nil }
    func restore() {
        guard tracks.isEmpty, !loading, let saved = UserDefaults.standard.data(forKey:"collection"),
              let info = try? JSONDecoder().decode(CollectionData.self,from:saved) else { return }
        data = info
        reload()
    }
    func choose(foldersOnly:Bool = false) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = true
        panel.canChooseFiles = !foldersOnly
        if !foldersOnly { panel.allowedContentTypes = [.audio] }
        if panel.runModal() == .OK { scan(panel.urls) }
    }
    func scan(_ urls:[URL]) {
        guard !loading else { return }
        var sources = data.files
        for url in urls {
            let path = url.standardizedFileURL.path
            let directory = url.hasDirectoryPath || (try? url.resourceValues(forKeys:[.isDirectoryKey]).isDirectory) == true
            let source = directory && !path.hasSuffix("/") ? path + "/" : path
            if !sources.contains(source) { sources.append(source) }
        }
        data.files = sources
        reload()
    }
    func remove(_ sources:[String]) {
        guard !loading else { return }
        let removed = Set(sources)
        data.files.removeAll { removed.contains($0) }
        reload()
    }
    func reload() {
        guard !loading else { return }
        loading = true
        let urls = data.files.map { URL(fileURLWithPath:$0,isDirectory:$0.hasSuffix("/")) }
        DispatchQueue.global(qos:.userInitiated).async {
            var seen = Set<String>()
            var found = [Song]()
            var failed = 0
            func read(_ u:URL) {
                let file = u.resolvingSymlinksInPath()
                guard ["flac","mp3","m4a","wav","aiff","aac"].contains(file.pathExtension.lowercased()),
                      seen.insert(file.path).inserted else { return }
                autoreleasepool {
                    if let song = Song(file) { found.append(song) } else { failed += 1 }
                }
            }
            for url in urls {
                if url.hasDirectoryPath, let dir = FileManager.default.enumerator(at:url,includingPropertiesForKeys:nil,options:[.skipsHiddenFiles,.skipsPackageDescendants]) {
                    for case let file as URL in dir { read(file) }
                } else { read(url) }
            }
            var art = [String:NSImage]()
            for song in found { if let image = song.image { art[song.albumID] = image } }
            let results = found.map { song -> Song in
                var copy = song
                if copy.image == nil { copy.image = art[song.albumID] }
                return copy
            }
            let skipped = failed
            DispatchQueue.main.async {
                let currentID = self.current?.id
                let map = Dictionary(uniqueKeysWithValues:results.map{($0.id,$0)})
                self.tracks = results
                self.original = self.original.compactMap{map[$0.id]}
                self.queue = self.queue.compactMap{map[$0.id]}
                if let i = self.queue.firstIndex(where:{$0.id == currentID}) {
                    self.index = i
                } else {
                    self.player?.stop()
                    self.player = nil
                    self.playing = false
                    self.index = 0
                }
                self.loading = false
                if skipped > 0 { self.error = "⚠︎  \(skipped)  ·  " + tr("Unavailable audio files","Недоступные аудиофайлы") }
            }
        }
    }
    func favorite(_ s:Song) {
        if !data.favorites.insert(s.id).inserted { data.favorites.remove(s.id) }
    }
    func play(_ songs:[Song], _ song:Song) {
        original = songs
        queue = shuffled ? [song] + songs.filter{$0.id != song.id}.shuffled() : songs
        start(queue.firstIndex{$0.id == song.id} ?? 0)
    }
    func start(_ n:Int, autoplay:Bool = true) {
        guard queue.indices.contains(n) else { return }
        player?.stop()
        player = nil
        playing = false
        index = n
        do {
            let audio = try AVAudioPlayer(contentsOf:queue[n].url)
            audio.delegate = self

            player = audio
            guard autoplay else { return }
            playing = audio.play()
            if !playing { error = queue[n].title }
        } catch { self.error = error.localizedDescription }
    }
    func toggle() {
        if playing { player?.pause(); playing = false }
        else if let audio = player { playing = audio.play() }
        else if current != nil { start(index) }
        else if let first = tracks.first { play(tracks,first) }
    }
    func previous() {
        guard !queue.isEmpty else { return }
        if let player, player.currentTime >= 3 || (index == 0 && !looping) {
            player.currentTime = 0
            return
        }
        start(index > 0 ? index-1 : queue.count-1, autoplay:playing)
    }
    func step(_ delta:Int) {
        guard !queue.isEmpty else { return }
        start((index + delta + queue.count) % queue.count)
    }
    func shuffle() {
        shuffled.toggle()
        guard let song = current else { return }
        queue = shuffled ? [song] + original.filter{$0.id != song.id}.shuffled() : original
        index = queue.firstIndex{$0.id == song.id} ?? 0
    }
    func audioPlayerDidFinishPlaying(_ audio:AVAudioPlayer, successfully flag:Bool) {
        guard audio === player else { return }
        if index+1 < queue.count || looping { step(1) }
        else { playing = false; audio.currentTime = 0 }
    }
}
