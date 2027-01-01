package studio.pureblack

import org.junit.Assert.*
import org.junit.Test
import studio.pureblack.engine.*
import studio.pureblack.playback.nativeengine.*

class EngineQueueTest {
    @Test fun directlyConnectingADacNeverInheritsUnityGainFromAndroid() {
        val first=EngineOptions().selectMode(EngineMode.UsbDirect)
        assertEquals(LevelMode.Software,first.volumeMode)
        assertEquals(VolumeScale.NEW_USB_GAIN,first.volume,0f)
        assertEquals(.001f,EngineOptions(volume=.001f).selectMode(EngineMode.Auto).volume,0f)
        assertEquals(LevelMode.SystemPassthrough, EngineOptions().selectMode(EngineMode.Auto).volumeMode)
        assertEquals(.02f, EngineOptions(mode=EngineMode.Oboe,volumeMode=LevelMode.Software,volume=.02f).selectMode(EngineMode.Auto).volume,0f)
        assertEquals(first.volumeMode,first.copy(usbProfile=true).selectMode(EngineMode.Auto).volumeMode)
        assertEquals(LevelMode.SystemPassthrough,EngineOptions().selectMode(EngineMode.Oboe).volumeMode)
    }
    @Test fun quietLegacyLevelsAndMuteSurviveTheNewScale() {
        for (v in listOf(.014f,.016f,.001f,.25f,1f)) {
            assertEquals(v,VolumeScale.gain(VolumeScale.position(v)),.000001f)
        }
        assertEquals(0f, VolumeScale.gain(0f),0f)
        assertEquals(0f, VolumeScale.gain(Float.NaN),0f)
        assertEquals(0f, VolumeScale.position(Float.NaN),0f)
        assertTrue((1..100).all { VolumeScale.gain(it.toFloat())>VolumeScale.gain(it-1f) })
        assertEquals(.016f,VolumeScale.reconnect(1f),0f)
        assertEquals(.014f,VolumeScale.reconnect(.014f),0f)
        assertEquals(0f,VolumeScale.reconnect(0f),0f)
        assertTrue(VolumeScale.position(.016f) in 54f..57f)
    }
    @Test fun directProfileNeverSwitchesToUnityPassthrough() {
        val usb=EngineOptions(mode=EngineMode.Auto,volumeMode=LevelMode.Software,volume=.014f,usbProfile=true)
        assertEquals(usb,usb.selectVolumeMode(LevelMode.SystemPassthrough))
    }
    @Test fun nativeQueueWaitsForCurrentSuccessfulAcknowledgement() {
        assertFalse(canStageNativeTrack(false,"Playing",true,false,false))
        assertFalse(canStageNativeTrack(true,"Loading",true,false,false))
        assertFalse(canStageNativeTrack(true,"Error",false,true,false))
        assertFalse(canStageNativeTrack(true,"Playing",true,true,false))
        assertFalse(canStageNativeTrack(true,"Paused",true,false,true))
        assertTrue(canStageNativeTrack(true,"Paused",true,false,false))
        assertTrue(canStageNativeTrack(true,"Playing",true,false,false))
    }
    @Test fun aSuccessfulRecoveryRetiresOldNoticeButNotOtherStillRelevantErrors() {
        val open=NativeNotice(NoticeKind.Load,"No active track",3)
        assertFalse(open.recovered(4,false,true,"Playing",EngineMode.Oboe,"OboeShared",true))
        assertFalse(open.recovered(3,true,true,"Playing",EngineMode.Oboe,"OboeShared",true))
        assertTrue(open.recovered(4,true,true,"Playing",EngineMode.Oboe,"OboeShared",true))
        val grant=NativeNotice(NoticeKind.UsbAccess,"UsbPermissionMissing",3)
        assertFalse(grant.recovered(4,true,true,"Playing",EngineMode.Auto,"OboeShared",true))
        assertTrue(grant.recovered(4,true,true,"Playing",EngineMode.Oboe,"OboeShared",true))
        assertTrue(grant.recovered(4,true,true,"Playing",EngineMode.Auto,"UsbUac",true))
        assertFalse(NativeNotice(NoticeKind.Control,"DSP update rejected",3)
            .recovered(4,true,true,"Playing",EngineMode.Oboe,"OboeShared",true))
    }
    @Test fun successfulControlSubmissionClearsOnlyItsOwnTransientError() {
        val strict=NativeNotice(NoticeKind.Control,"Control queue is busy",1,"SetBitPerfect")
        assertFalse(strict.acknowledgedControl("SetVolume")); assertTrue(strict.acknowledgedControl("SetBitPerfect"))
        assertFalse(NativeNotice(NoticeKind.UsbAccess,"UsbPermissionMissing",1).acknowledgedControl("SetBitPerfect"))
    }
    @Test fun physicalVolumeButtonsMoveByTwoDbAndNeverJumpFromMute() {
        val gain=.010f
        assertEquals(2f,VolumeScale.db(VolumeScale.adjust(gain,1))-VolumeScale.db(gain),.0001f)
        assertEquals(gain,VolumeScale.adjust(VolumeScale.adjust(gain,1),-1),.0000001f)
        assertEquals(0f,VolumeScale.adjust(0f,-1),0f)
        assertEquals(VolumeScale.gain(1f),VolumeScale.adjust(0f,1),0f)
        assertEquals(0f,VolumeScale.adjust(VolumeScale.gain(1f),-1),0f)
        assertEquals(1f,VolumeScale.adjust(.9f,1),0f)
    }
    @Test fun strictRequiresAnActualUnheldUsbRouteWithHardwareCapability() {
        val usb=EngineOptions(mode=EngineMode.Auto,usbProfile=true)
        assertTrue(canRequestBitPerfect(usb,"UsbUac","Master",false))
        assertTrue(canRequestBitPerfect(usb,"UsbUac","Channels",false))
        assertFalse(canRequestBitPerfect(usb,"UsbUac","Unavailable",false))
        assertFalse(canRequestBitPerfect(usb,"UsbUac","Master",true))
        assertFalse(canRequestBitPerfect(usb,"OboeShared","Master",false))
        assertFalse(canRequestBitPerfect(usb.copy(usbProfile=false),"UsbUac","Master",false))
    }
    @Test fun strictDspBypassLeavesOriginalConfigurationIntact() {
        val dsp=DspOptions(replay="Track",preamp=-4f,fallback=3f,eq=true,limiter=true,
            bands=listOf(EqBand(enabled=true,hz=1000f,gain=2f)))
        val flat=dsp.strictBypass()
        assertEquals("Off",flat.replay); assertEquals(0f,flat.preamp,0f); assertEquals(0f,flat.fallback,0f)
        assertFalse(flat.eq); assertFalse(flat.limiter); assertFalse(flat.prevent); assertFalse(flat.automatic)
        assertEquals(dsp.bands,flat.bands); assertTrue(dsp.eq); assertEquals(-4f,dsp.preamp,0f)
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
