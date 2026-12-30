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
    val volumeMode: LevelMode = LevelMode.SystemPassthrough, val volume: Float = 1f, val quality: String = "Balanced")
/** Direct USB can bypass Android's media-volume slider. Enter at a low DAC gain (software fallback). */
internal fun EngineOptions.selectMode(next: EngineMode): EngineOptions {
    val direct = next == EngineMode.Auto || next == EngineMode.UsbDirect
    val wasDirect = mode == EngineMode.Auto || mode == EngineMode.UsbDirect
    return if (direct && !wasDirect) copy(mode=next, volumeMode=if(volumeMode==LevelMode.SystemPassthrough) LevelMode.UsbHardware else volumeMode,
        volume=minOf(volume,.1f)) else copy(mode=next)
}
data class EngineReport(val native: Boolean = false, val snapshot: JSONObject? = null, val issue: String? = null)
class EngineSettings(context: Context) {
    private val disk = context.getSharedPreferences("audio-engine-v1", Context.MODE_PRIVATE)
    private val mutable = MutableStateFlow(runCatching {
        EngineOptions(EngineMode.valueOf(disk.getString("mode",null) ?: "LegacyMedia3"),
            DspOptions.read(JSONObject(disk.getString("dsp",null) ?: "{}")),
            LevelMode.valueOf(disk.getString("volume-mode",null) ?: "SystemPassthrough"),
            disk.getFloat("volume",1f).coerceIn(0f,1f), disk.getString("quality","Balanced").let { if (it == "High") "High" else "Balanced" })
    }.getOrDefault(EngineOptions()))
    val options = mutable.asStateFlow()
    val report = MutableStateFlow(EngineReport())
    fun change(edit: (EngineOptions) -> EngineOptions) {
        val next = edit(mutable.value)
        disk.edit().putString("mode",next.mode.name).putString("dsp",next.dsp.json().toString())
            .putString("volume-mode",next.volumeMode.name).putFloat("volume",next.volume).putString("quality",next.quality).apply()
        mutable.value = next
    }
}
