package studio.pureblack.engine

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject

enum class EngineMode { LegacyMedia3, Auto, Oboe, UsbDirect }
enum class LevelMode { SystemPassthrough, Software, UsbHardware }
data class EqBand(val enabled: Boolean = false, val kind: String = "Peak", val hz: Float,
    val gain: Float = 0f, val q: Float = .707f) {
    fun json() = JSONObject().put("enabled", enabled).put("kind",kind).put("freq_hz",hz.toDouble())
        .put("gain_db",gain.toDouble()).put("q",q.toDouble())
}
val flatBands = listOf(60f,250f,1000f,4000f,12000f).map { EqBand(hz = it) }
data class DspOptions(val replay: String = "Off", val preamp: Float = 0f, val fallback: Float = 0f,
    val prevent: Boolean = true, val eq: Boolean = false, val bands: List<EqBand> = flatBands,
    val automatic: Boolean = true, val limiter: Boolean = false) {
    fun json() = JSONObject().put("replay_gain",replay).put("preamp_db",preamp.toDouble())
        .put("fallback_preamp_db",fallback.toDouble()).put("prevent_clipping",prevent)
        .put("peq_enabled",eq).put("bands",JSONArray(bands.map { it.json() })).put("auto_preamp",automatic)
        .put("limiter_enabled",limiter)
    companion object {
        fun read(j: JSONObject): DspOptions {
            val a = j.optJSONArray("bands")
            val bands = if (a == null) flatBands else (0 until a.length()).map {
                val b = a.getJSONObject(it)
                EqBand(b.getBoolean("enabled"),b.getString("kind"),b.getDouble("freq_hz").toFloat(),
                    b.getDouble("gain_db").toFloat(), b.getDouble("q").toFloat())
            }
            return DspOptions(j.optString("replay_gain","Off"),j.optDouble("preamp_db",0.0).toFloat(),
                j.optDouble("fallback_preamp_db",0.0).toFloat(),j.optBoolean("prevent_clipping",true),
                j.optBoolean("peq_enabled",false),bands,j.optBoolean("auto_preamp",true),j.optBoolean("limiter_enabled",false))
        }
    }
}
data class EngineOptions(val mode: EngineMode = EngineMode.LegacyMedia3, val dsp: DspOptions = DspOptions(),
    val volumeMode: LevelMode = LevelMode.SystemPassthrough, val volume: Float = 1f, val quality: String = "Balanced",
    val profileName: String? = null, val usbProfile: Boolean = false)
internal fun EngineOptions.selectMode(next: EngineMode): EngineOptions =
    if (next != mode && next == EngineMode.UsbDirect && !usbProfile)
        copy(mode=next, volumeMode=LevelMode.Software, volume=minOf(volume,VolumeScale.NEW_USB_GAIN))
    else copy(mode=next)
internal fun EngineOptions.selectVolumeMode(next: LevelMode): EngineOptions {
    val safe = if ((usbProfile || mode == EngineMode.UsbDirect) && next == LevelMode.SystemPassthrough) LevelMode.Software else next
    return copy(volumeMode=safe, volume=if (volumeMode==LevelMode.SystemPassthrough && safe!=volumeMode)
        minOf(volume,VolumeScale.NEW_USB_GAIN) else volume)
}
data class EngineReport(val native: Boolean = false, val snapshot: JSONObject? = null, val issue: String? = null)
class EngineSettings(context: Context) {
    private val disk = context.getSharedPreferences("audio-engine-v1", Context.MODE_PRIVATE)
    private fun savedMode(key: String, fallback: LevelMode) = runCatching {
        LevelMode.valueOf(disk.getString(key,null) ?: fallback.name)
    }.getOrDefault(fallback)
    private val oldMode = runCatching { EngineMode.valueOf(disk.getString("mode",null) ?: "LegacyMedia3") }.getOrDefault(EngineMode.LegacyMedia3)
    // Keep an alpha2 owner's quiet linear setting for the first DAC (without reinterpreting it as slider position).
    init {
        if (!disk.contains("volume-schema")) {
            val edit = disk.edit().putInt("volume-schema",2)
            if (disk.contains("volume") && oldMode in setOf(EngineMode.Auto,EngineMode.UsbDirect) &&
                savedMode("volume-mode",LevelMode.SystemPassthrough) != LevelMode.SystemPassthrough)
                edit.putFloat("legacy-direct",VolumeScale.reconnect(disk.getFloat("volume",0f)))
                    .putString("legacy-direct-mode",disk.getString("volume-mode",null))
            edit.apply()
        }
        if (!disk.contains("local-mode")) {
            val knownLocal=oldMode==EngineMode.Oboe || oldMode==EngineMode.LegacyMedia3
            disk.edit().putString("local-mode",if (knownLocal) savedMode("volume-mode",LevelMode.SystemPassthrough).name else LevelMode.SystemPassthrough.name)
                .putFloat("local-gain",if (knownLocal) disk.getFloat("volume",1f) else 1f).apply()
        }
    }
    // Auto with no descriptor is the Android path, not a nearly muted USB output. Keep
    // this local preference separate from a DAC (including in-flight attachment).
    private fun localBootstrap(): Pair<LevelMode,Float> {
        val mode=savedMode("local-mode",LevelMode.SystemPassthrough).let { if (it==LevelMode.UsbHardware) LevelMode.Software else it }
        return mode to disk.getFloat("local-gain",1f).coerceIn(0f,1f)
    }
    private var profileKey: String? = null
    private val mutable = MutableStateFlow(runCatching {
        val usb = oldMode == EngineMode.UsbDirect
        val local=localBootstrap()
        EngineOptions(oldMode,DspOptions.read(JSONObject(disk.getString("dsp",null) ?: "{}")),
            if (usb) LevelMode.Software else local.first,
            if (usb) VolumeScale.NEW_USB_GAIN else local.second,
            if (disk.getString("quality","Balanced")=="High") "High" else "Balanced")
    }.getOrDefault(EngineOptions()))
    val options = mutable.asStateFlow()
    val report = MutableStateFlow(EngineReport())

    /** Main thread. Change unit/mode for this particular output only. */
    fun change(edit: (EngineOptions) -> EngineOptions) {
        val old = mutable.value
        val selected = edit(old)
        val next = if (selected.mode==EngineMode.UsbDirect && selected.mode!=old.mode && !old.usbProfile) {
            profileKey=null // a pending Direct adjustment must not overwrite the previous speaker/Bluetooth profile
            selected.copy(profileName=null)
        } else if (old.mode==EngineMode.UsbDirect && selected.mode==EngineMode.Auto && !old.usbProfile) {
            val local=localBootstrap()
            selected.copy(volumeMode=local.first,volume=local.second)
        } else selected
        val store = disk.edit().putString("mode",next.mode.name).putString("dsp",next.dsp.json().toString())
            .putString("quality",next.quality)
        if (next.mode==old.mode && (next.volume!=old.volume || next.volumeMode!=old.volumeMode)) {
            val key=profileKey
            if (!next.usbProfile && next.mode!=EngineMode.UsbDirect)
                store.putString("local-mode",next.volumeMode.name).putFloat("local-gain",next.volume)
            if (key!=null) store.putFloat("v:$key",next.volume).putString("m:$key", next.volumeMode.name)
            else if (!next.usbProfile && next.mode !in setOf(EngineMode.Auto,EngineMode.UsbDirect))
                store.putFloat("volume",next.volume).putString("volume-mode",next.volumeMode.name)
        }
        store.apply(); mutable.value = next
    }

    /** Called before a USB fd is attached. Never restore unity or passthrough to a newly attached DAC. */
    internal fun useProfile(key:String,name:String?,usb:Boolean): EngineOptions {
        if (key==profileKey) return mutable.value
        val legacy = usb && disk.contains("legacy-direct") && !disk.contains("v:$key")
        val prior=mutable.value
        val defaultMode = if (usb || prior.volumeMode!=LevelMode.SystemPassthrough) LevelMode.Software else LevelMode.SystemPassthrough
        val mode = savedMode("m:$key",if (legacy) savedMode("legacy-direct-mode",defaultMode) else defaultMode).let {
            if (usb && it==LevelMode.SystemPassthrough) LevelMode.Software else it
        }
        val gain = disk.getFloat("v:$key",if (legacy) disk.getFloat("legacy-direct",VolumeScale.NEW_USB_GAIN)
            else if (usb) VolumeScale.NEW_USB_GAIN else if (mode!=LevelMode.SystemPassthrough) prior.volume else 1f)
        val safe = if (usb) VolumeScale.reconnect(gain) else gain.coerceIn(0f,1f)
        profileKey=key
        if (legacy) disk.edit().putFloat("v:$key",safe).putString("m:$key",mode.name)
            .remove("legacy-direct").remove("legacy-direct-mode").apply()
        return mutable.value.copy(profileName=name,usbProfile=usb,volume=safe,volumeMode=mode).also { mutable.value=it }
    }
    internal fun forgetRoute() {
        profileKey=null
        // Hold the previous attenuation through idle/detach. No automatic gain raise on the new sink.
        mutable.value=mutable.value.copy(profileName=null,usbProfile=false)
    }
}
