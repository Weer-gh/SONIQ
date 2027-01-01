package studio.pureblack.playback.nativeengine

import studio.pureblack.engine.EngineMode

internal enum class NoticeKind { UsbAccess, Focus, Control, Load, Queue }
internal data class NativeNotice(val kind: NoticeKind, val message: String, val generation: Long, val operation: String? = null) {
    fun acknowledgedControl(type: String) = kind==NoticeKind.Control && operation==type
    /** A successful *current* snapshot can retire a resolved local notice. It cannot
     * erase native last_error, route warning, USB fault history, or a pending USB grant. */
    fun recovered(currentGeneration: Long, ready: Boolean, live: Boolean, state: String,
        mode: EngineMode, sink: String, focus: Boolean): Boolean {
        if (!ready) return false
        return when(kind) {
            NoticeKind.UsbAccess -> live && (sink=="UsbUac" || mode==EngineMode.Oboe && sink.startsWith("Oboe"))
            NoticeKind.Focus -> live && state=="Playing" && focus
            NoticeKind.Load -> currentGeneration>generation
            NoticeKind.Queue -> currentGeneration>generation
            // Do not assume a live stream proves a failed volume/DSP/other command worked.
            NoticeKind.Control -> false
        }
    }
}

internal fun canStageNativeTrack(current: Boolean, state: String, hasSource: Boolean,
    nativeFailure: Boolean, held: Boolean): Boolean =
    current && hasSource && !nativeFailure && !held && state in setOf("Playing","Paused","Buffering")
