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
    val profileName: String? = null, val usbProfile: Boolean = false, val bitPerfectRequested: Boolean = false)
internal fun EngineOptions.selectMode(next: EngineMode): EngineOptions =
    if (next != mode && next == EngineMode.UsbDirect && !usbProfile)
        copy(mode=next, volumeMode=LevelMode.Software, volume=minOf(volume,VolumeScale.NEW_USB_GAIN))
    else copy(mode=next)
internal fun EngineOptions.selectVolumeMode(next: LevelMode): EngineOptions {
    val safe = if ((usbProfile || mode == EngineMode.UsbDirect) && next == LevelMode.SystemPassthrough) LevelMode.Software else next
    return copy(volumeMode=safe, volume=if (volumeMode==LevelMode.SystemPassthrough && safe!=volumeMode)
        minOf(volume,VolumeScale.NEW_USB_GAIN) else volume)
}
data class DspPreset(val name: String, val config: DspOptions)

internal fun DspOptions.strictBypass() = copy(replay="Off",preamp=0f,fallback=0f,prevent=false,eq=false,automatic=false,limiter=false)
internal fun canRequestBitPerfect(options: EngineOptions, actualSink: String, capability: String, held: Boolean): Boolean =
    options.usbProfile && options.mode in setOf(EngineMode.Auto,EngineMode.UsbDirect) && actualSink=="UsbUac" &&
        capability in setOf("Master","Channels") && !held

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
    private fun readDsp(key: String) = runCatching { DspOptions.read(JSONObject(disk.getString(key,null) ?: "{}")) }.getOrDefault(DspOptions())
    private val savedPresets = MutableStateFlow(runCatching {
        val json=JSONArray(disk.getString("named-dsp-presets", "[]"))
        (0 until json.length()).map { i ->
            val p=json.getJSONObject(i)
            DspPreset(p.getString("name"),DspOptions.read(p.getJSONObject("config")))
        }.take(64)
    }.getOrDefault(emptyList()))
    val presets=savedPresets.asStateFlow()
    private fun preset(name: String?) = savedPresets.value.firstOrNull { it.name==name }
    private fun dspKey(key: String?) = if (key==null) "dsp" else "d:$key"
    private fun selectionKey(key: String?) = if (key==null) "preset-default" else "preset:$key"
    private fun preferredDsp(key: String?): Pair<DspOptions,String?> {
        // A named or manually edited configuration belongs to this real output.
        // A new output gets the global/default config, not the last DAC's EQ.
        val use=if (key!=null && !disk.contains(dspKey(key))) null else key
        val selected=preset(disk.getString(selectionKey(use),null))
        return (selected?.config ?: readDsp(dspKey(use))) to selected?.name
    }
    private val selected=MutableStateFlow(preferredDsp(null).second)
    val selectedPreset=selected.asStateFlow()
    private data class StrictBackup(val dsp: DspOptions, val volumeMode: LevelMode)
    private var strictBackup: StrictBackup?=null
    private val mutable = MutableStateFlow(runCatching {
        val usb = oldMode == EngineMode.UsbDirect
        val local=localBootstrap()
        EngineOptions(oldMode,preferredDsp(null).first,
            if (usb) LevelMode.Software else local.first,
            if (usb) VolumeScale.NEW_USB_GAIN else local.second,
            if (disk.getString("quality","Balanced")=="High") "High" else "Balanced")
    }.getOrDefault(EngineOptions()))
    val options = mutable.asStateFlow()
    val report = MutableStateFlow(EngineReport())

    private fun normalOptions(current: EngineOptions): EngineOptions = strictBackup?.let {
        current.copy(dsp=it.dsp,volumeMode=it.volumeMode,bitPerfectRequested=false)
    } ?: current.copy(bitPerfectRequested=false)
    private fun leaveStrict(current: EngineOptions): EngineOptions = normalOptions(current).also { strictBackup=null }

    /** Explicit user request only. Effective bit-perfect is decided by the worker,
     * never by this flag: verified hardware attenuation, exact PCM and no DSP. */
    fun setBitPerfectRequested(enabled: Boolean): Boolean {
        val old=mutable.value
        if (!enabled) { mutable.value=leaveStrict(old); return true }
        if (old.bitPerfectRequested) return true
        val reportNow=report.value
        if (!reportNow.native) return false
        val snap=reportNow.snapshot ?: return false
        if (!canRequestBitPerfect(old,snap.optString("active_sink"),snap.optString("usb_volume_capability"),snap.optBoolean("usb_paused")) ||
            snap.optJSONObject("output_format")==null || snap.optString("state") !in setOf("Playing","Buffering")) return false
        strictBackup=StrictBackup(old.dsp,old.volumeMode)
        // No jump on entry, no restoration of a previously higher gain on exit.
        val quiet=VolumeScale.reconnect(old.volume)
        if (quiet!=old.volume) profileKey?.let { disk.edit().putFloat("v:$it",quiet).apply() }
        mutable.value=old.copy(dsp=old.dsp.strictBypass(),volumeMode=LevelMode.UsbHardware,volume=quiet,bitPerfectRequested=true)
        return true
    }

    private fun writeDsp(e: android.content.SharedPreferences.Editor, config:DspOptions, name:String?) {
        val key=profileKey
        e.putString(dspKey(key),config.json().toString())
        if (name==null) e.remove(selectionKey(key)) else e.putString(selectionKey(key),name)
    }
    private fun replacePresets(list: List<DspPreset>) {
        val json=JSONArray(list.map { JSONObject().put("name",it.name).put("config",it.config.json()) })
        disk.edit().putString("named-dsp-presets",json.toString()).apply()
        savedPresets.value=list
    }
    fun savePreset(name: String): Boolean {
        if (mutable.value.bitPerfectRequested) return false
        val clean=name.trim()
        if (clean.isBlank() || clean.length>64 || clean.any { it.isISOControl() }) return false
        val current=savedPresets.value
        val record=current.firstOrNull { it.name.equals(clean,ignoreCase=true) }
        if (record==null && current.size>=64) return false
        val result=DspPreset(record?.name ?: clean,mutable.value.dsp)
        replacePresets(if (record==null) current+result else current.map { if(it==record) result else it })
        return applyPreset(result.name)
    }
    fun applyPreset(name: String): Boolean {
        if (mutable.value.bitPerfectRequested) return false
        val target=preset(name) ?: return false
        disk.edit().also { writeDsp(it,target.config,target.name) }.apply()
        selected.value=target.name
        mutable.value=mutable.value.copy(dsp=target.config)
        return true
    }
    fun deletePreset(name: String): Boolean {
        if (mutable.value.bitPerfectRequested) return false
        val target=preset(name) ?: return false
        // Preserve the actual coefficients even if the preset's name is removed.
        replacePresets(savedPresets.value.filterNot { it==target })
        if (selected.value==name) {
            disk.edit().also { writeDsp(it,mutable.value.dsp,null) }.apply()
            selected.value=null
        }
        return true
    }

    /** Main thread. Change levels/settings for this particular output only. */
    fun change(edit: (EngineOptions) -> EngineOptions) {
        val current=mutable.value
        val initial=edit(current)
        // Selecting another output never carries a strict USB request to it.
        val old=if (current.bitPerfectRequested && initial.mode!=current.mode) leaveStrict(current) else current
        val requested=if (old!=current) edit(old) else initial
        val choice=if (old.bitPerfectRequested) requested.copy(dsp=old.dsp,volumeMode=old.volumeMode,
            bitPerfectRequested=true,volume=VolumeScale.reconnect(requested.volume)) else requested.copy(bitPerfectRequested=false)
        val next = if (choice.mode==EngineMode.UsbDirect && choice.mode!=old.mode && !old.usbProfile) {
            profileKey=null // pending Direct adjustment must not overwrite previous speaker/Bluetooth profile
            val defaults=preferredDsp(null); selected.value=defaults.second
            choice.copy(profileName=null,dsp=defaults.first)
        } else if (old.mode==EngineMode.UsbDirect && choice.mode==EngineMode.Auto && !old.usbProfile) {
            val local=localBootstrap()
            choice.copy(volumeMode=local.first,volume=local.second)
        } else choice
        val store = disk.edit().putString("mode",next.mode.name).putString("quality",next.quality)
        if (next.dsp!=old.dsp && !next.bitPerfectRequested && next.mode==old.mode) {
            writeDsp(store,next.dsp,null); selected.value=null
        }
        if (next.mode==old.mode && (next.volume!=old.volume || next.volumeMode!=old.volumeMode)) {
            val key=profileKey
            // Strict is session-only. Persist the quiet current level, not the temporary
            // hardware mode or disabled DSP; an app restart restores prior preferences.
            val normal=normalOptions(next)
            if (!next.usbProfile && next.mode!=EngineMode.UsbDirect)
                store.putString("local-mode",normal.volumeMode.name).putFloat("local-gain",next.volume)
            if (key!=null) store.putFloat("v:$key",next.volume).putString("m:$key",normal.volumeMode.name)
            else if (!next.usbProfile && next.mode !in setOf(EngineMode.Auto,EngineMode.UsbDirect))
                store.putFloat("volume",next.volume).putString("volume-mode",normal.volumeMode.name)
        }
        store.apply(); mutable.value = next
    }

    /** Called before a USB fd is attached. Never restore unity or passthrough to a newly attached DAC. */
    internal fun useProfile(key:String,name:String?,usb:Boolean): EngineOptions {
        if (key==profileKey) return mutable.value
        val legacy = usb && disk.contains("legacy-direct") && !disk.contains("v:$key")
        val prior=leaveStrict(mutable.value)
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
        val preference=preferredDsp(key)
        selected.value=preference.second
        return prior.copy(profileName=name,usbProfile=usb,volume=safe,volumeMode=mode,dsp=preference.first).also { mutable.value=it }
    }
    internal fun forgetRoute() {
        profileKey=null
        // Hold the previous attenuation through idle/detach. No automatic gain raise on the new sink.
        val defaults=preferredDsp(null)
        mutable.value=leaveStrict(mutable.value).copy(profileName=null,usbProfile=false,dsp=defaults.first)
        selected.value=defaults.second
    }
}
