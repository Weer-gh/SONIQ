package studio.pureblack

import org.junit.Assert.*
import org.junit.Test
import studio.pureblack.engine.*
import studio.pureblack.playback.nativeengine.nextQueueIndex

class EngineQueueTest {
    @Test fun directlyConnectingADacNeverInheritsUnityGainFromAndroid() {
        val first=EngineOptions().selectMode(EngineMode.UsbDirect)
        assertEquals(LevelMode.UsbHardware,first.volumeMode)
        assertEquals(.1f,first.volume,0f)
        assertEquals(.03f,EngineOptions(volume=.03f).selectMode(EngineMode.Auto).volume,0f)
        assertEquals(first.volumeMode,first.selectMode(EngineMode.Auto).volumeMode)
        assertEquals(LevelMode.SystemPassthrough,EngineOptions().selectMode(EngineMode.Oboe).volumeMode)
    }
    @Test fun noWrapAtEndUnlessRepeated() {
        assertEquals(1,nextQueueIndex(0,2,false,false))
        assertNull(nextQueueIndex(1,2,false,false))
        assertEquals(0,nextQueueIndex(1,2,false,true))
        assertEquals(1,nextQueueIndex(1,2,true,false))
    }
    @Test fun staleOrEmptyCurrentNeverQueuesAnItem() {
        assertNull(nextQueueIndex(0,0,false,true))
        assertNull(nextQueueIndex(-1,4,true,true))
        assertNull(nextQueueIndex(5,4,true,true))
    }
}
