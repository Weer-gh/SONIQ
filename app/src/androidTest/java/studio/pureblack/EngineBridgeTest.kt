package studio.pureblack

import android.os.ParcelFileDescriptor
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import studio.pureblack.engine.*
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.TimeUnit

@RunWith(AndroidJUnit4::class)
class EngineBridgeTest {
    @Test fun missingNativeNeverChangesFreshDefault() {
        assertEquals(EngineMode.LegacyMedia3,EngineOptions().mode)
        assertFalse(DspOptions().eq)
        assertEquals(DspOptions(),DspOptions.read(DspOptions().json()))
    }
    @Test fun loadSilenceViaBorrowedFdAndReadActualSource() {
        assertTrue("Native engine must load: ${NativeBindings.loadError}", NativeBindings.available)
        val ctx=InstrumentationRegistry.getInstrumentation().targetContext
        val wav=File.createTempFile("soniq-test",".wav",ctx.cacheDir)
        // 1 second of silence, mono 16-bit. No copyrighted audio or device volume changes.
        val pcm=44100*2; val buf=ByteBuffer.allocate(44+pcm).order(ByteOrder.LITTLE_ENDIAN)
        buf.put("RIFF".toByteArray()).putInt(36+pcm).put("WAVEfmt ".toByteArray()).putInt(16)
            .putShort(1).putShort(1).putInt(44100).putInt(88200).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(pcm)
        wav.writeBytes(buf.array())
        val h=NativeBindings.nCreate()
        try {
            assertTrue(h!=0L)
            assertNull(NativeBindings.nCommand(h,"{\"type\":\"SetOutputMode\",\"mode\":\"Oboe\"}"))
            ParcelFileDescriptor.open(wav,ParcelFileDescriptor.MODE_READ_ONLY).use {
                assertNull(NativeBindings.nLoadFd(h,it.fd,0,wav.length(),0,false,false))
            }
            val until=System.nanoTime()+TimeUnit.SECONDS.toNanos(8)
            var snap=JSONObject()
            while(System.nanoTime()<until){
                snap=JSONObject(NativeBindings.nSnapshot(h))
                if (snap.optJSONObject("source_format")!=null || snap.optString("state")=="Error") break
                Thread.sleep(35)
            }
            assertEquals(snap.toString(),44100,snap.optJSONObject("source_format")?.optInt("sample_rate"))
            assertEquals(1L,snap.optLong("load_sequence"))
            assertFalse(snap.optString("state")=="Playing")
        } finally { if(h!=0L) NativeBindings.nDestroy(h);wav.delete() }
    }
}
