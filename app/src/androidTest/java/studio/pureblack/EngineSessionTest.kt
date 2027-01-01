package studio.pureblack

import android.content.ComponentName
import android.content.ContentValues
import android.os.Bundle
import android.provider.MediaStore
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.filters.SdkSuppress
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import studio.pureblack.engine.*
import studio.pureblack.playback.StudioService
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.TimeUnit

/** Run on a clean debug install. Goes through the same controller and service as the app and lock screen. */
@RunWith(AndroidJUnit4::class) @SdkSuppress(minSdkVersion=29)
class EngineSessionTest {
    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private fun <T> onMain(block:()->T):T {
        var result:Result<T>?=null
        instrumentation.runOnMainSync { result=runCatching(block) }
        return requireNotNull(result).getOrThrow()
    }
    private fun until(label:String,predicate:()->Boolean) {
        val deadline=System.nanoTime()+TimeUnit.SECONDS.toNanos(12)
        do { if(onMain(predicate)) return; Thread.sleep(60) } while (System.nanoTime()<deadline)
        fail(label)
    }
    @Test fun pausedQueueSurvivesLegacyNativeLegacySwitch() {
        assumeTrue("Requires native preview APK",NativeBindings.available)
        val app=instrumentation.targetContext.applicationContext as StudioApp
        val resolver=app.contentResolver
        val uri=requireNotNull(resolver.insert(MediaStore.Audio.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY),
            ContentValues().apply { put("_display_name","soniq-session-test.wav");put("mime_type","audio/wav")
                put("relative_path","Music/SONIQ-Test/");put("is_pending",1) }))
        val opts=app.engine.options.value
        try {
            val n=44100*2; val wav=ByteBuffer.allocate(44+n).order(ByteOrder.LITTLE_ENDIAN)
            wav.put("RIFF".toByteArray()).putInt(36+n).put("WAVEfmt ".toByteArray()).putInt(16)
                .putShort(1).putShort(1).putInt(44100).putInt(88200).putShort(2).putShort(16)
                .put("data".toByteArray()).putInt(n)
            requireNotNull(resolver.openOutputStream(uri)).use { it.write(wav.array()) }
            resolver.update(uri,ContentValues().apply { put("is_pending",0) },null,null)
            onMain { app.engine.change { it.copy(mode=EngineMode.LegacyMedia3) } }
            ActivityScenario.launch(MainActivity::class.java).use {
                val ctrl=onMain { MediaController.Builder(app,SessionToken(app,ComponentName(app,StudioService::class.java))).buildAsync() }.get(10,TimeUnit.SECONDS)
                try {
                    until("Service readiness") { app.ready.value }
                    val items=listOf("p1","p2").map { id ->
                        MediaItem.Builder().setMediaId(id).setUri(uri).setMediaMetadata(MediaMetadata.Builder()
                            .setExtras(Bundle().apply { putString("uri",uri.toString());putLong("durationMs",1000) }).build()).build()
                    }
                    onMain { ctrl.pause();ctrl.setMediaItems(items,1,250L);ctrl.repeatMode=Player.REPEAT_MODE_ALL;ctrl.prepare() }
                    until("Legacy prepared") { ctrl.playbackState==Player.STATE_READY && ctrl.currentMediaItem?.mediaId=="p2" }
                    onMain { app.engine.change { it.copy(mode=EngineMode.Oboe) } }
                    until("Native service did not load from a content URI") {
                        val j=app.engine.report.value.snapshot
                        j?.optString("state")=="Paused" && j.optJSONObject("source_format")?.optInt("sample_rate")==44100 && ctrl.playbackState==Player.STATE_READY
                    }
                    onMain {
                        assertFalse(ctrl.isPlaying);assertEquals(2,ctrl.mediaItemCount);assertEquals("p2",ctrl.currentMediaItem?.mediaId)
                        assertEquals(Player.REPEAT_MODE_ALL,ctrl.repeatMode);assertTrue(ctrl.currentPosition in 180..310)
                        ctrl.seekTo(460)
                    }
                    until("Native seek") { (app.engine.report.value.snapshot?.optLong("position_ms") ?: -1) in 400..520 }
                    onMain { app.engine.change { it.copy(mode=EngineMode.LegacyMedia3) } }
                    until("Legacy did not restore queue") { !app.engine.report.value.native && ctrl.playbackState==Player.STATE_READY && ctrl.currentMediaItem?.mediaId=="p2" && ctrl.currentPosition in 350..570 }
                } finally { onMain { ctrl.stop();ctrl.clearMediaItems();ctrl.release() } }
            }
        } finally { onMain { app.engine.change { opts } };resolver.delete(uri,null,null) }
    }
}
