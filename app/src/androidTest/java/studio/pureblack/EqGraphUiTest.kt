package studio.pureblack

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.*
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import studio.pureblack.engine.DspOptions
import studio.pureblack.engine.EqBand
import studio.pureblack.ui.BlackTheme
import studio.pureblack.ui.EqGraph

class EqGraphUiTest : RussianScreenTest() {
    @get:Rule val compose=createAndroidComposeRule<ComponentActivity>()

    @Test fun eqResponsePreviewHasAccessibleAxisAndBandEditing() {
        var edited=-1
        compose.setContent {
            MaterialTheme(colorScheme=BlackTheme) {
                EqGraph(DspOptions(eq=false,bands=listOf(EqBand(enabled=true,hz=632.45f,gain=6f))),null) { edited=it }
            }
        }
        val graph=compose.onNodeWithContentDescription("Суммарная цифровая АЧХ эквалайзера",substring=true)
        graph.assertExists()
        compose.onNodeWithText("EQ выключен; пунктир — предпросмотр").assertExists()
        compose.onNodeWithText("48 kHz · предпросмотр").assertExists()
        // 632 Hz is halfway along the logarithmic 20 Hz..20 kHz axis.
        graph.performTouchInput { click(Offset(width*.53f,height*.45f)) }
        compose.runOnIdle { assertEquals(0,edited) }
    }
}
