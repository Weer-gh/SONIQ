package studio.pureblack.playback.nativeengine

import android.content.*
import android.content.res.AssetFileDescriptor
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.net.Uri
import android.os.*
import androidx.core.content.ContextCompat
import androidx.media3.common.*
import com.google.common.util.concurrent.Futures
import org.json.JSONObject
import studio.pureblack.engine.*
import studio.pureblack.playback.sourceUri
import java.util.concurrent.Executors

/** Media3 owns the queue/session and notification; only the selected backend produces PCM. */
@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
internal class NativePlayer(private val ctx: Context, private val prefs: EngineSettings) :
    SimpleBasePlayer(Looper.getMainLooper()) {
    private val handle = NativeBindings.nCreate().also { check(it != 0L) { "Native engine unavailable" } }
    private val main = Handler(Looper.getMainLooper())
    private val opener = Executors.newSingleThreadExecutor()
    private val items = mutableListOf<MediaItem>()
    private var timeline = State.Builder().build()
    private var index = -1
    private var repeat = Player.REPEAT_MODE_OFF
    private var pos = 0L
    private var duration = 0L
    private var playback = Player.STATE_IDLE
    private var wants = false
    private var prepared = false
    private var released = false
    private var loading = false
    private var generation = 0L
    private var nextGeneration = 0L
    private var queued: String? = null
    private var queuedUri: String? = null
    private var sequence = 0L
    private var acceptedLoads = 0L
    private var error: PlaybackException? = null
    private var issue: String? = null
    private var lastOptions: EngineOptions? = null
    private var usb: UsbHostController? = null
    private val audio = ctx.getSystemService(AudioManager::class.java)
    private var resumeOnGain = false
    private var hasFocus = false
    private var focusRegistered = false
    private val wake = ctx.getSystemService(PowerManager::class.java).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "SONIQ:Audio").apply { setReferenceCounted(false) }
    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
        .setAudioAttributes(android.media.AudioAttributes.Builder().setUsage(android.media.AudioAttributes.USAGE_MEDIA)
            .setContentType(android.media.AudioAttributes.CONTENT_TYPE_MUSIC).build())
        .setWillPauseWhenDucked(true).setOnAudioFocusChangeListener({ change ->
            if (!released) when (change) {
                AudioManager.AUDIOFOCUS_GAIN -> { hasFocus = true; if (resumeOnGain) { resumeOnGain = false; setPlaying(true) } }
                AudioManager.AUDIOFOCUS_LOSS_TRANSIENT, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
                    hasFocus = false
                    if (wants) { resumeOnGain = true; setPlaying(false) }
                }
                AudioManager.AUDIOFOCUS_LOSS -> { resumeOnGain = false; setPlaying(false); abandonFocus() }
            }
        }, main).build()
    private val noisy = object : BroadcastReceiver() {
        override fun onReceive(c: Context?, i: Intent?) { if (i?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY && !released) pause() }
    }
    private val commands = Player.Commands.Builder().addAll(
        Player.COMMAND_PLAY_PAUSE, Player.COMMAND_PREPARE, Player.COMMAND_STOP, Player.COMMAND_RELEASE,
        Player.COMMAND_SET_MEDIA_ITEM, Player.COMMAND_CHANGE_MEDIA_ITEMS, Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
        Player.COMMAND_GET_TIMELINE, Player.COMMAND_GET_METADATA, Player.COMMAND_GET_AUDIO_ATTRIBUTES,
        Player.COMMAND_SEEK_TO_DEFAULT_POSITION, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
        Player.COMMAND_SEEK_TO_MEDIA_ITEM, Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_NEXT,
        Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, Player.COMMAND_SET_REPEAT_MODE
    ).build()

    init {
        ContextCompat.registerReceiver(ctx, noisy, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY), ContextCompat.RECEIVER_NOT_EXPORTED)
        main.post(object : Runnable {
            override fun run() {
                if (released) return
                runCatching { poll() }.onFailure { fail(it.message ?: "Engine snapshot") }
                main.postDelayed(this, 200)
            }
        })
    }

    private fun command(type: String, data: JSONObject = JSONObject()): String? =
        NativeBindings.nCommand(handle,data.put("type",type).toString())
    fun configure(options: EngineOptions) {
        val old = lastOptions
        if (old?.volumeMode != options.volumeMode || old.volume != options.volume) {
            command("SetVolume",JSONObject().put("mode",options.volumeMode.name).put("value_linear",options.volume.toDouble()))?.let { issue = it }
        }
        if (old?.mode != options.mode) {
            command("SetOutputMode", JSONObject().put("mode",options.mode.name))?.let { issue = it }
            if (options.mode == EngineMode.Oboe) { usb?.close(); usb = null }
            else if (usb == null) {
                usb = UsbHostController(ctx, { fd,id,name ->
                    val failure = NativeBindings.nAttachUsb(handle,fd,id,name)
                    issue = failure
                    failure == null
                }, { id ->
                    command("DetachUsbDevice",JSONObject().put("device_id",id))?.let { issue = it }
                }, { issue = it }).also { it.start() }
            }
        }
        if (old?.dsp != options.dsp) command("SetDspConfig",JSONObject().put("config",options.dsp.json()))?.let { issue = it }
        if (old?.quality != options.quality) command("SetResamplerQuality",JSONObject().put("quality",options.quality))?.let { issue = it }
        lastOptions = options
    }
    fun requestUsb() { usb?.request() }
    private fun fail(message: String) {
        playback = Player.STATE_IDLE; wants = false; prepared = false; loading = false
        error = PlaybackException(message,null,PlaybackException.ERROR_CODE_UNSPECIFIED); issue = message
        abandonFocus(); setAwake(false); invalidateState()
    }
    @Suppress("WakelockTimeout")
    private fun setAwake(active: Boolean) { if (active && !wake.isHeld) wake.acquire() else if (!active && wake.isHeld) wake.release() }
    private fun abandonFocus() { if (focusRegistered) audio.abandonAudioFocusRequest(focus); hasFocus = false; focusRegistered = false; resumeOnGain = false }
    private fun setPlaying(play: Boolean) {
        wants = play
        if (prepared && !loading) command(if (play) "Play" else "Pause")?.let(::fail)
        if (!play) setAwake(false)
        invalidateState()
    }
    private fun rebuildTimeline() {
        timeline = State.Builder().setPlaylist(items.mapIndexed { i,m ->
            val t = (if (i == index && duration > 0) duration else m.mediaMetadata.extras?.getLong("durationMs") ?: 0L)
            MediaItemData.Builder(m.mediaId).setMediaItem(m).setIsSeekable(true)
                .setDurationUs(if (t > 0) t * 1000 else C.TIME_UNSET).build()
        }).build()
    }
    override fun getState(): State = timeline.buildUpon().setAvailableCommands(commands)
        .setPlayWhenReady(wants, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
        .setPlaybackState(playback).setRepeatMode(repeat)
        .setCurrentMediaItemIndex(index).setContentPositionMs(pos).setPlayerError(error).build()

    private fun nextIndex(): Int? = nextQueueIndex(index,items.size,repeat == Player.REPEAT_MODE_ONE,repeat == Player.REPEAT_MODE_ALL)
    // Only the SAF open runs on IO. Native duplicates a borrowed fd synchronously on the main/command thread.
    private fun open(item: MediaItem, callback: (AssetFileDescriptor?,Throwable?) -> Unit) {
        opener.execute {
            val result = runCatching { requireNotNull(ctx.contentResolver.openAssetFileDescriptor(Uri.parse(item.sourceUri),"r")) }
            main.post { result.getOrNull().use { afd -> if (!released) callback(afd,result.exceptionOrNull()) } }
        }
    }
    private fun clearNext() {
        nextGeneration++
        if (queued != null) command("ClearNext")
        queued = null; queuedUri = null
    }
    private fun stageNext() {
        if (!prepared || loading) return
        val next = nextIndex()?.let(items::get)
        if (next?.mediaId == queued && next?.sourceUri == queuedUri) return
        clearNext()
        if (next == null) return
        val g = nextGeneration
        queued = next.mediaId; queuedUri = next.sourceUri
        open(next) { afd, e ->
            if (g != nextGeneration || !prepared) return@open
            val err = if (afd == null) e?.message ?: "File unavailable" else
                NativeBindings.nLoadFd(handle,afd.parcelFileDescriptor.fd,afd.startOffset,afd.declaredLength,0,false,true)
            if (err != null) { issue = err; /* EOF will retry as an explicit track change */ }
        }
    }
    private fun load() {
        val item = items.getOrNull(index) ?: return
        clearNext(); generation++; val g = generation
        error = null; duration = 0; sequence = 0
        // Silence the previous decoder immediately while a content provider resolves the next fd.
        command("Stop"); loading = true; playback = Player.STATE_BUFFERING
        rebuildTimeline()
        open(item) { afd,e ->
            if (generation != g || !prepared) return@open
            if (afd == null) { fail(e?.message ?: "File unavailable"); return@open }
            val err = NativeBindings.nLoadFd(handle,afd.parcelFileDescriptor.fd,afd.startOffset,afd.declaredLength,pos,wants,false)
            if (err != null) { fail(err); return@open }
            acceptedLoads++; loading = false; stageNext()
        }
    }
    private fun poll() {
        val j = JSONObject(NativeBindings.nSnapshot(handle))
        check(j.optInt("contract_version") == 1) { "Unsupported engine contract" }
        prefs.report.value = EngineReport(true,j,issue)
        if (!prepared || loading || j.optLong("load_sequence") != acceptedLoads) return
        val seq = j.optLong("track_sequence")
        if (seq > sequence) {
            val i = items.indexOfFirst { it.mediaId == queued }
            sequence = seq
            if (i >= 0) { index = i; queued = null; queuedUri = null; duration = 0; rebuildTimeline(); stageNext() }
        }
        val state = j.optString("state")
        if (state == "Error") { fail(j.optJSONObject("last_error")?.optString("message") ?: "Engine error"); return }
        if (j.optBoolean("ended")) {
            val n = nextIndex()
            if (n != null) { index = n; pos = 0; load() }
            else { playback = Player.STATE_ENDED; prepared = false; wants = false; pos = duration; abandonFocus(); setAwake(false) }
        } else if (state != "Idle") {
            playback = when (state) { "Playing","Paused" -> Player.STATE_READY; else -> Player.STATE_BUFFERING }
            pos = j.optLong("position_ms").coerceAtLeast(0)
            val d = j.optLong("duration_ms")
            if (d > 0 && duration != d) { duration = d; rebuildTimeline() }
            setAwake(wants && (state == "Playing" || state == "Buffering"))
        }
        invalidateState()
    }

    override fun handleSetMediaItems(mediaItems: List<MediaItem>,startIndex: Int,startPositionMs: Long) = done {
        items.clear(); items.addAll(mediaItems)
        index = if (items.isEmpty()) -1 else startIndex.coerceIn(0,items.lastIndex)
        pos = startPositionMs.coerceAtLeast(0); duration = 0; error = null; rebuildTimeline()
        if (items.isEmpty()) stopInternal() else if (prepared) load()
    }
    private fun editQueue(edit: () -> Unit) {
        if (prepared && !loading) poll() // account for an audible boundary before editing the queue
        val active = items.getOrNull(index)
        edit()
        val found = items.indexOfFirst { it.mediaId == active?.mediaId && it.sourceUri == active?.sourceUri }
        index = if (items.isEmpty()) -1 else if (found >= 0) found else index.coerceIn(0,items.lastIndex)
        if (found < 0) { pos = 0; duration = 0 }
        rebuildTimeline()
        if (items.isEmpty()) stopInternal() else if (prepared) { if (found < 0) load() else stageNext() }
    }
    override fun handleAddMediaItems(index: Int,mediaItems: List<MediaItem>) = done { editQueue { items.addAll(index,mediaItems) } }
    override fun handleMoveMediaItems(fromIndex: Int,toIndex: Int,newIndex: Int) = done {
        editQueue { val moved = items.subList(fromIndex,toIndex).toList(); items.subList(fromIndex,toIndex).clear(); items.addAll(newIndex,moved) }
    }
    override fun handleRemoveMediaItems(fromIndex: Int,toIndex: Int) = done { editQueue { items.subList(fromIndex,toIndex).clear() } }
    override fun handleReplaceMediaItems(fromIndex: Int,toIndex: Int,mediaItems: List<MediaItem>) = done {
        editQueue { items.subList(fromIndex,toIndex).clear(); items.addAll(fromIndex,mediaItems) }
    }
    override fun handleSetRepeatMode(repeatMode: Int) = done { repeat = repeatMode; stageNext() }
    override fun handleSetPlayWhenReady(playWhenReady: Boolean) = done {
        if (!playWhenReady) { resumeOnGain = false; setPlaying(false); abandonFocus() }
        else {
            hasFocus = hasFocus || audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
            if (hasFocus) focusRegistered = true
            if (!hasFocus) { issue = "AudioFocusDenied"; setPlaying(false) }
            else { setPlaying(true); if (playback == Player.STATE_ENDED && items.isNotEmpty()) { pos = 0; prepared = true; load() } }
        }
    }
    override fun handlePrepare() = done { if (!prepared && items.isNotEmpty()) { prepared = true; load() } }
    override fun handleSeek(mediaItemIndex: Int,positionMs: Long,seekCommand: Int) = done {
        if (mediaItemIndex in items.indices) {
            val same = index == mediaItemIndex
            index = mediaItemIndex; pos = positionMs.coerceAtLeast(0)
            if (prepared && same && !loading) command("Seek",JSONObject().put("position_ms",pos))?.let(::fail)
            else if (prepared || playback == Player.STATE_ENDED) { prepared = true; load() }
            else { duration = 0; rebuildTimeline() }
        }
    }
    private fun stopInternal() {
        generation++; clearNext(); command("Stop"); prepared = false; loading = false
        playback = Player.STATE_IDLE; wants = false; error = null; abandonFocus(); setAwake(false)
    }
    override fun handleStop() = done { stopInternal() }
    // Do not call invalidateState() on a released SimpleBasePlayer.
    override fun handleRelease() = done {
        released = true; generation++; nextGeneration++; opener.shutdownNow()
        ctx.unregisterReceiver(noisy); abandonFocus(); setAwake(false)
        usb?.close(); usb = null; NativeBindings.nDestroy(handle)
    }
    private inline fun done(block: () -> Unit) = Futures.immediateVoidFuture().also { block() }
}

internal fun nextQueueIndex(index: Int,size: Int,repeatOne: Boolean,repeatAll: Boolean): Int? =
    when { index !in 0 until size -> null; repeatOne -> index; index + 1 < size -> index + 1; repeatAll -> 0; else -> null }
