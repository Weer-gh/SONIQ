package studio.pureblack.engine

import kotlin.math.log10
import kotlin.math.pow

/** UI and MediaSession use the same perceptual scale. Persisted/native gain stays linear. */
object VolumeScale {
    const val STEPS = 100
    const val NEW_USB_GAIN = .005f // -46 dB, not a sound-pressure estimate
    const val MAX_RECONNECT_GAIN = .016f
    fun db(gain: Float): Float = if (gain.isFinite() && gain > 0) 20f * log10(gain) else Float.NEGATIVE_INFINITY
    fun gain(position: Float): Float = if (!position.isFinite() || position <= 0f) 0f else
        10.0.pow((-80.0 + 80.0 * (position.coerceIn(1f, 100f) - 1f) / 99.0) / 20.0).toFloat()
    fun position(gain: Float): Float = if (!gain.isFinite() || gain <= 0f) 0f else
        (1f + 99f * (db(gain).coerceIn(-80f, 0f) + 80f) / 80f).coerceIn(1f, 100f)
    fun reconnect(value: Float): Float = if (value.isFinite()) value.coerceIn(0f, MAX_RECONNECT_GAIN) else 0f
}
