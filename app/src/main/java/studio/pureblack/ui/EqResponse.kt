package studio.pureblack.ui

import studio.pureblack.engine.EqBand
import kotlin.math.*

/** Digital EQ-only magnitude response, the same RBJ biquads and frequency clamp as
 * engine/dsp/src/biquad.rs. No measured headphone curve, DSP preamp or output gain. */
internal object EqResponse {
    data class Point(val hz: Double, val db: Double)
    private data class Coeff(val b0: Double, val b1: Double, val b2: Double, val a1: Double, val a2: Double) {
        fun db(w: Double): Double {
            // Evaluate H(e^jw) after multiplying numerator/denominator by e^jw,
            // matching the native engine's stable calculation near DC/Nyquist.
            val s = sin(w); val c = cos(w)
            val nr = b1 + (b0 + b2) * c; val ni = (b0 - b2) * s
            val dr = a1 + (1.0 + a2) * c; val di = (1.0 - a2) * s
            return 10 * log10(((nr * nr + ni * ni) / (dr * dr + di * di).coerceAtLeast(1e-300)).coerceAtLeast(1e-30))
        }
    }

    fun effectiveHz(band: EqBand, rate: Int): Double = band.hz.toDouble().coerceAtMost(.495 * rate)
    fun topHz(rate: Int): Double = minOf(20_000.0, rate * .5)

    private fun coefficients(band: EqBand, rate: Int): Coeff {
        val w = 2 * PI * effectiveHz(band, rate) / rate
        val s = sin(w); val c = cos(w)
        val a = 10.0.pow(band.gain / 40.0)
        val alpha = s / (2 * band.q); val shelf = 2 * sqrt(a) * alpha
        fun normalized(b0: Double, b1: Double, b2: Double, a0: Double, a1: Double, a2: Double) =
            Coeff(b0 / a0, b1 / a0, b2 / a0, a1 / a0, a2 / a0)
        return when (band.kind) {
            "Peak" -> normalized(1 + alpha*a, -2*c, 1-alpha*a, 1+alpha/a, -2*c, 1-alpha/a)
            "LowPass" -> normalized((1-c)/2, 1-c, (1-c)/2, 1+alpha, -2*c, 1-alpha)
            "HighPass" -> normalized((1+c)/2, -(1+c), (1+c)/2, 1+alpha, -2*c, 1-alpha)
            "LowShelf" -> normalized(a*((a+1)-(a-1)*c+shelf), 2*a*((a-1)-(a+1)*c), a*((a+1)-(a-1)*c-shelf),
                (a+1)+(a-1)*c+shelf, -2*((a-1)+(a+1)*c), (a+1)+(a-1)*c-shelf)
            "HighShelf" -> normalized(a*((a+1)+(a-1)*c+shelf), -2*a*((a-1)+(a+1)*c), a*((a+1)+(a-1)*c-shelf),
                (a+1)-(a-1)*c+shelf, 2*((a-1)-(a+1)*c), (a+1)-(a-1)*c-shelf)
            else -> Coeff(1.0, 0.0, 0.0, 0.0, 0.0)
        }
    }

    private fun cascade(bands: List<EqBand>, rate: Int, enabled: Boolean): List<Coeff> =
        if (!enabled) emptyList() else bands.filter { it.enabled }.map { coefficients(it, rate) }

    fun at(bands: List<EqBand>, rate: Int, hz: Double, enabled: Boolean = true): Double {
        require(rate in 8_000..768_000 && hz in 0.0..rate/2.0)
        return cascade(bands,rate,enabled).sumOf { it.db(2 * PI * hz / rate) }
    }

    fun curve(bands: List<EqBand>, rate: Int, enabled: Boolean = true): List<Point> {
        require(rate in 8_000..768_000)
        val hi = topHz(rate)
        val filters = cascade(bands,rate,enabled)
        val frequencies = ArrayList<Double>(850)
        // Dense log-frequency sweep and exact centres, plus a denser neighbourhood around narrow high-Q peaks.
        for (i in 0..768) frequencies += if(i==768) hi else 20.0 * (hi / 20.0).pow(i / 768.0)
        if (enabled) bands.filter { it.enabled }.forEach { band ->
            val centre = effectiveHz(band, rate).coerceIn(20.0, hi)
            frequencies += centre
            for (i in -12..12) frequencies += (centre * exp(i / (12.0 * maxOf(.1, band.q.toDouble())))).coerceIn(20.0, hi)
        }
        return frequencies.distinct().sorted().map { f ->
            Point(f, filters.sumOf { it.db(2 * PI * f / rate) })
        }
    }
}
