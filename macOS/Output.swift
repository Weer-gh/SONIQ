import SwiftUI
import CoreAudio
import AudioToolbox

final class Output: ObservableObject {
    @Published private(set) var level = 0.0
    @Published private(set) var muted = false
    @Published private(set) var adjustable = false
    @Published private(set) var name = "—"
    @Published private(set) var rate = 0.0
    private var device: AudioObjectID = 0
    private var volume = AudioObjectPropertyAddress(mSelector:kAudioHardwareServiceDeviceProperty_VirtualMainVolume,mScope:kAudioDevicePropertyScopeOutput,mElement:0)
    private let mute = AudioObjectPropertyAddress(mSelector:kAudioDevicePropertyMute,mScope:kAudioDevicePropertyScopeOutput,mElement:0)
    private let system = AudioObjectID(kAudioObjectSystemObject)
    private var last = 0.0
    private var observers = [()->Void]()
    private func global(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
        .init(mSelector:selector,mScope:kAudioObjectPropertyScopeGlobal,mElement:0)
    }
    private func read<T>(_ object:AudioObjectID,_ property:AudioObjectPropertyAddress,_ fallback:T) -> T {
        var key = property, value = fallback
        var size = UInt32(MemoryLayout<T>.size)
        let result = withUnsafeMutableBytes(of:&value) {
            AudioObjectGetPropertyData(object,&key,0,nil,&size,$0.baseAddress!)
        }
        return result == noErr ? value : fallback
    }
    private func writable(_ property:AudioObjectPropertyAddress)->Bool {
        var key = property, flag: DarwinBoolean = false
        return AudioObjectHasProperty(device,&key) && AudioObjectIsPropertySettable(device,&key,&flag) == noErr && flag.boolValue
    }
    private func write<T>(_ property:AudioObjectPropertyAddress,_ value:T) {
        var key = property
        _ = withUnsafeBytes(of:value) {
            AudioObjectSetPropertyData(device,&key,0,nil,UInt32($0.count),$0.baseAddress!)
        }
    }
    private func watch(_ object:AudioObjectID,_ property:AudioObjectPropertyAddress) {
        var key = property
        let callback:AudioObjectPropertyListenerBlock = { [weak self] _,_ in self?.refresh() }
        if AudioObjectAddPropertyListenerBlock(object,&key,.main,callback) == noErr {
            observers.append { _ = AudioObjectRemovePropertyListenerBlock(object,&key,.main,callback) }
        }
    }
    init() { refresh() }
    deinit { observers.forEach{$0()} }
    private func refresh() {
        let route = global(kAudioHardwarePropertyDefaultOutputDevice)
        let current = read(system,route,UInt32(0))
        let frequency = global(kAudioDevicePropertyNominalSampleRate)
        if current != device || observers.isEmpty {
            observers.forEach{$0()}
            observers = []
            device = current
            last = 0
            volume.mSelector = kAudioHardwareServiceDeviceProperty_VirtualMainVolume
            if !writable(volume) { volume.mSelector = kAudioDevicePropertyVolumeScalar }
            adjustable = writable(volume)
            let title = read(device,global(kAudioObjectPropertyName),nil as Unmanaged<CFString>?)
            name = title?.takeRetainedValue() as String? ?? "—"
            watch(system,route)
            for key in [volume,mute,frequency] { watch(device,key) }
        }
        level = Double(read(device,volume,Float32(0)))
        muted = read(device,mute,UInt32(0)) != 0
        rate = read(device,frequency,Double(0))
    }
    func set(_ value:Double) {
        guard adjustable else { return }
        write(volume,Float32(max(0,min(1,value))))
        if muted && value > 0 && writable(mute) { write(mute,UInt32(0)) }
        refresh()
    }
    func toggle() {
        if writable(mute) { write(mute,UInt32(muted ? 0 : 1)); refresh() }
        else if level > 0 { last = level; set(0) }
        else { set(last) }
    }
}
