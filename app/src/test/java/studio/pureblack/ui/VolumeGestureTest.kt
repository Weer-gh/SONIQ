package studio.pureblack.ui

import org.junit.Assert.*
import org.junit.Test

class VolumeGestureTest {
    @Test fun accidentalNearUnityTapFromIemLevelRequiresConfirmation() {
        assertTrue(needsGainConfirmation(.016f, .9f))
        assertTrue(needsGainConfirmation(0f, .5f))
        assertFalse(needsGainConfirmation(.016f, .018f))
        assertFalse(needsGainConfirmation(.15f, .02f))
        assertFalse(needsGainConfirmation(0f, .008f))
    }
}
