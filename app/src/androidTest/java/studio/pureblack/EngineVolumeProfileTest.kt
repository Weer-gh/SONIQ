package studio.pureblack

import android.content.Context
import android.content.ContextWrapper
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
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
}
