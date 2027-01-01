package studio.pureblack

import androidx.activity.ComponentActivity
import androidx.compose.material3.MaterialTheme
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import org.json.JSONObject
import org.junit.Rule
import org.junit.Test
import studio.pureblack.engine.EngineReport
import studio.pureblack.library.Track
import studio.pureblack.playback.OutputState
import studio.pureblack.ui.BlackTheme
import studio.pureblack.ui.TrackDetails

/** Regression: Oboe/USB used to show «Нет активного потока» even with a negotiated native PCM format. */
class EngineDetailsUiTest : RussianScreenTest() {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    @Test fun detailsReadActualUsbOutputRatherThanSourceOrLegacyState() {
        val track = Track("content://test/native", "native", "", 0, "Test", "Artist", "Album", "Artist",
            "album", null, null, null, null, null, 44100, 24, 2, null)
        val snap = JSONObject("""{"active_sink":"UsbUac","state":"Playing",
            "source_format":{"sample_rate":44100,"bit_depth":24},
            "output_format":{"sample_rate":48000,"sample_format":"I16","channels":2},
            "bit_perfect_status":{"status":"Inactive","reason":"SoftwareVolume"}}""")
        compose.setContent {
            MaterialTheme(colorScheme = BlackTheme) {
                TrackDetails(track, OutputState(), EngineReport(native=true, snapshot=snap)) { }
            }
        }
        compose.onNodeWithText("48 kHz · PCM 16 · 2 кан.").assertExists()
        compose.onNodeWithText("USB Direct · UAC").assertExists()
        compose.onNodeWithText("Нет активного потока").assertDoesNotExist()
    }

    @Test fun pausedUsbFaultExplainsWhyStreamIsClosed() {
        val track = Track("content://test/native", "native", "", 0, "Test", "Artist", "Album", "Artist",
            "album", null, null, null, null, null, 44100, 24, 2, null)
        val snap = JSONObject("""{"active_sink":null,"state":"Paused","output_format":null,
            "last_usb_fault":"USB device detached","usb_paused":true,
            "bit_perfect_status":{"status":"Inactive","reason":"UnverifiedRoute"}}""")
        compose.setContent {
            MaterialTheme(colorScheme = BlackTheme) {
                TrackDetails(track, OutputState(), EngineReport(native=true, snapshot=snap, issue="UsbPermissionMissing")) { }
            }
        }
        compose.onNodeWithText("Поток не открыт").assertExists()
        compose.onNodeWithText("Пауза").assertExists()
        compose.onNodeWithText("Аудиоустройство отключено").assertExists()
        compose.onNodeWithText("Нет разрешения USB. Подключи ЦАП и разреши доступ к USB.").assertExists()
        compose.onNodeWithText("Активен").assertDoesNotExist()
    }
}
