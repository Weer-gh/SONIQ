package studio.pureblack

import android.content.Context
import android.content.ContextWrapper
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.json.JSONObject
import org.junit.Test
import org.junit.runner.RunWith
import studio.pureblack.engine.*
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class EngineVolumeProfileTest {
    @Test fun automaticWithoutDacUsesSystemBeforeAndAfterDirectSelection() {
        val base=InstrumentationRegistry.getInstrumentation().targetContext
        val isolated="auto-volume-"+UUID.randomUUID()
        val ctx=object:ContextWrapper(base) {
            override fun getSharedPreferences(name:String,mode:Int)=base.getSharedPreferences(isolated,mode)
        }
        try {
            val settings=EngineSettings(ctx)
            settings.change { it.selectMode(EngineMode.Auto) }
            assertEquals(LevelMode.SystemPassthrough,settings.options.value.volumeMode)
            assertEquals(LevelMode.SystemPassthrough,EngineSettings(ctx).options.value.volumeMode)
            assertEquals(VolumeScale.NEW_USB_GAIN,settings.useProfile("dac","DAC",true).volume,0f)
            settings.change { it.selectMode(EngineMode.UsbDirect) }; settings.change { it.selectMode(EngineMode.Auto) }
            assertEquals(LevelMode.Software,settings.options.value.volumeMode)
            // Physically detached: do not raise on detach itself, only on explicit switch without DAC.
            settings.forgetRoute(); assertEquals(VolumeScale.NEW_USB_GAIN,settings.options.value.volume,0f)
            settings.change { it.selectMode(EngineMode.UsbDirect) }; settings.change { it.selectMode(EngineMode.Auto) }
            assertEquals(LevelMode.SystemPassthrough,settings.options.value.volumeMode)
            assertEquals(1f,settings.options.value.volume,0f)
        } finally { base.deleteSharedPreferences(isolated) }
    }
    @Test fun migratedDacAndNewDacRemainIndependentAfterRestart() {
        val base=InstrumentationRegistry.getInstrumentation().targetContext
        val isolated="temp-engine-"+UUID.randomUUID()
        val ctx=object:ContextWrapper(base) {
            override fun getSharedPreferences(name:String,mode:Int)=base.getSharedPreferences(isolated,mode)
        }
        try {
            ctx.getSharedPreferences("audio-engine-v1",Context.MODE_PRIVATE).edit()
                .putString("mode","UsbDirect").putString("volume-mode","Software").putFloat("volume",.014f).commit()
            val first=EngineSettings(ctx)
            assertEquals(.014f,first.useProfile("a","A",true).volume,0f)
            first.change { it.copy(volume=.012f) }
            first.forgetRoute()
            assertEquals(VolumeScale.NEW_USB_GAIN,first.useProfile("b","B",true).volume,0f)
            first.change { it.copy(volume=.50f) }
            val restart=EngineSettings(ctx)
            assertEquals(.012f,restart.useProfile("a","A",true).volume,0f)
            assertEquals(VolumeScale.MAX_RECONNECT_GAIN,restart.useProfile("b","B",true).volume,0f)
            restart.change { it.copy(volume=0f) }; restart.forgetRoute()
            assertEquals(0f,restart.useProfile("b","B",true).volume,0f)
        } finally { base.deleteSharedPreferences(isolated) }
    }
    private inline fun isolatedSettings(block: (EngineSettings,Context)->Unit) {
        val base=InstrumentationRegistry.getInstrumentation().targetContext
        val isolated="engine-preference-"+UUID.randomUUID()
        val ctx=object:ContextWrapper(base) {
            override fun getSharedPreferences(name:String,mode:Int)=base.getSharedPreferences(isolated,mode)
        }
        try { block(EngineSettings(ctx),ctx) } finally { base.deleteSharedPreferences(isolated) }
    }
    @Test fun strictToggleIsQuietTemporaryAndRestoresPriorDsp()=isolatedSettings { s,ctx ->
        s.change { it.selectMode(EngineMode.Auto) }
        s.useProfile("ja11","JA11",true)
        val dsp=DspOptions(eq=true,preamp=-3f,limiter=true,bands=listOf(EqBand(enabled=true,hz=800f,gain=1.5f)))
        s.change { it.copy(dsp=dsp,volume=.05f) }
        assertTrue(s.savePreset("Cadenza II"))
        val snap=JSONObject("""{"active_sink":"UsbUac","state":"Playing","usb_volume_capability":"Unavailable","output_format":{"sample_rate":44100}}""")
        s.report.value=EngineReport(native=true,snapshot=snap)
        assertFalse(s.setBitPerfectRequested(true)); assertEquals(dsp,s.options.value.dsp)
        s.report.value=EngineReport(native=true,snapshot=JSONObject(snap.toString()).put("usb_volume_capability","Master"))
        assertTrue(s.setBitPerfectRequested(true)); assertTrue(s.options.value.bitPerfectRequested)
        assertEquals(LevelMode.UsbHardware,s.options.value.volumeMode); assertEquals(VolumeScale.MAX_RECONNECT_GAIN,s.options.value.volume,0f)
        assertEquals(dsp.strictBypass(),s.options.value.dsp)
        s.change { it.copy(volume=1f,dsp=DspOptions(eq=true),volumeMode=LevelMode.SystemPassthrough) }
        assertEquals(VolumeScale.MAX_RECONNECT_GAIN,s.options.value.volume,0f)
        assertEquals(dsp.strictBypass(),s.options.value.dsp)
        assertFalse(s.savePreset("muted-strict"))
        val reboot=EngineSettings(ctx); reboot.useProfile("ja11","JA11",true)
        assertFalse(reboot.options.value.bitPerfectRequested); assertEquals(dsp,reboot.options.value.dsp)
        assertEquals(LevelMode.Software,reboot.options.value.volumeMode); assertEquals("Cadenza II",reboot.selectedPreset.value)
        s.change { it.copy(volume=0f) }; s.setBitPerfectRequested(false)
        assertEquals(dsp,s.options.value.dsp); assertEquals(LevelMode.Software,s.options.value.volumeMode)
        assertEquals(0f,s.options.value.volume,0f); assertFalse(s.options.value.bitPerfectRequested)
        assertTrue(s.setBitPerfectRequested(true)); s.forgetRoute(); s.useProfile("ja11","JA11",true)
        assertFalse(s.options.value.bitPerfectRequested); assertEquals(dsp,s.options.value.dsp)
    }
    @Test fun namedAndCustomPresetsFollowTheSelectedOutputAfterRestart()=isolatedSettings { s,ctx ->
        val cadenza=DspOptions(eq=true,bands=listOf(EqBand(enabled=true,hz=200f,gain=2f)))
        val space=DspOptions(eq=true,bands=listOf(EqBand(enabled=true,hz=5000f,gain=-2f)))
        s.change { it.selectMode(EngineMode.Auto) }
        s.useProfile("ja11","JA11",true); s.change { it.copy(dsp=cadenza) }; assertTrue(s.savePreset("Cadenza II"))
        s.forgetRoute(); s.useProfile("space","Space A40",false)
        assertFalse(s.options.value.dsp.eq) // another output must not inherit the IEM preset
        s.change { it.copy(dsp=space) }; assertTrue(s.savePreset("Space A40"))
        s.forgetRoute(); s.useProfile("ja11","JA11",true)
        assertEquals(cadenza,s.options.value.dsp); assertEquals("Cadenza II",s.selectedPreset.value)
        s.change { it.copy(dsp=it.dsp.copy(preamp=-3f)) }; assertNull(s.selectedPreset.value)
        val restart=EngineSettings(ctx)
        restart.useProfile("space","Space A40",false); assertEquals(space,restart.options.value.dsp)
        assertEquals("Space A40",restart.selectedPreset.value); assertTrue(restart.deletePreset("Space A40"))
        assertEquals(space,restart.options.value.dsp); assertNull(restart.selectedPreset.value)
        restart.forgetRoute(); restart.useProfile("ja11","JA11",true)
        assertEquals(cadenza.copy(preamp=-3f),restart.options.value.dsp); assertNull(restart.selectedPreset.value)
        assertTrue(restart.applyPreset("Cadenza II")); assertEquals(cadenza,restart.options.value.dsp)
        assertEquals(listOf("Cadenza II"),restart.presets.value.map { it.name })
    }

}
