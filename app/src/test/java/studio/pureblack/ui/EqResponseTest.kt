package studio.pureblack.ui

import org.junit.Assert.*
import org.junit.Test
import studio.pureblack.engine.EqBand

class EqResponseTest {
    private fun band(kind: String, hz: Float=1000f, gain: Float=0f, q: Float=.7071068f) = EqBand(true,kind,hz,gain,q)

    @Test fun rbjPeakAndCascade() {
        val peak = band("Peak", gain=6f, q=3f)
        val second = band("Peak", gain=4f, q=3f)
        assertEquals(6.0, EqResponse.at(listOf(peak), 48_000,1000.0),.0001)
        assertEquals(10.0, EqResponse.at(listOf(peak,second),48_000,1000.0),.0001)
        assertTrue(EqResponse.at(listOf(peak),48_000,100.0)<.1)
        assertEquals(0.0, EqResponse.at(listOf(peak.copy(enabled=false)),48_000,1000.0),.0001)
        assertEquals(0.0, EqResponse.at(listOf(peak),48_000,1000.0,false),.0001)
    }

    @Test fun rbjPassFiltersAndShelves() {
        val low = band("LowPass"); val high = band("HighPass")
        assertEquals(-3.0103, EqResponse.at(listOf(low),48_000,1000.0),.001)
        assertEquals(-3.0103, EqResponse.at(listOf(high),48_000,1000.0),.001)
        assertTrue(EqResponse.at(listOf(low),48_000,10_000.0)<-40)
        assertTrue(EqResponse.at(listOf(high),48_000,100.0)<-39)
        assertEquals(6.0, EqResponse.at(listOf(band("LowShelf",gain=6f)),48_000,0.0),.001)
        assertEquals(6.0, EqResponse.at(listOf(band("HighShelf",gain=6f)),48_000,24_000.0),.001)
        assertEquals(3.0, EqResponse.at(listOf(band("LowShelf",gain=6f)),48_000,1000.0),.001)
        assertEquals(3.0, EqResponse.at(listOf(band("HighShelf",gain=6f)),48_000,1000.0),.001)
    }

    @Test fun lowRateClampsCoefficientsAndNyquist() {
        val far = band("Peak",20_000f,18f,18f)
        val curve = EqResponse.curve(listOf(far),22_050)
        assertEquals(10_914.75,EqResponse.effectiveHz(far,22_050),.0001)
        assertEquals(11_025.0,curve.last().hz,0.0)
        assertTrue(curve.any { it.hz==EqResponse.effectiveHz(far,22_050) && it.db>17.99 })
        assertTrue(curve.all { it.db.isFinite() })
        assertTrue(curve.zipWithNext().all { (a,b)->a.hz<b.hz })
    }
}
