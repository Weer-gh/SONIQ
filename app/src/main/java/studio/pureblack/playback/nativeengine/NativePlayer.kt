package studio.pureblack.playback.nativeengine

import android.content.*
import android.content.res.AssetFileDescriptor
import android.media.AudioDeviceInfo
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
import kotlin.math.roundToInt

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
    private var confirmedLoads = -1L
    private var error: PlaybackException? = null
    private var issue: NativeNotice? = null
    private fun reportIssue(kind: NoticeKind, message: String, operation: String? = null) {
        issue=NativeNotice(kind,message,generation,operation)
    }
    private fun resolveIssue(kind: NoticeKind) { if (issue?.kind==kind) issue=null }
    private var lastOptions: EngineOptions? = null
    private var usb: UsbHostController? = null
    private val audio = ctx.getSystemService(AudioManager::class.java)
    private var activeUsb = false
    private var lastLocalDevice = -1
    private var beforeMute = 0f
    private var waitForGrantUntil = 0L
    private val usbInfo = DeviceInfo.Builder(DeviceInfo.PLAYBACK_TYPE_REMOTE)
        .setMinVolume(0).setMaxVolume(VolumeScale.STEPS).build()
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

    private val usbCommands = commands.buildUpon().addAll(
        Player.COMMAND_GET_DEVICE_VOLUME, Player.COMMAND_ADJUST_DEVICE_VOLUME_WITH_FLAGS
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
    private fun sendControl(type: String, data: JSONObject): Boolean {
        val err=command(type,data)
        if (err!=null) reportIssue(NoticeKind.Control,err,type)
        else if (issue?.acknowledgedControl(type)==true) issue=null
        // Only a rejected submission of this same operation has resolved. The
        // worker still reports any asynchronous hardware/control failures itself.
        return err==null
    }
    private fun sendLevel(o: EngineOptions): Boolean {
        // Defense in depth: System unity must never reach an owned USB fd (including Auto
        // where the next track can reopen it without any new Kotlin mode notification).
        val guardUsb=(o.usbProfile || o.mode==EngineMode.UsbDirect || activeUsb || usb?.attached==true) &&
            o.volumeMode==LevelMode.SystemPassthrough
        val mode=if (guardUsb) LevelMode.Software else o.volumeMode
        val gain=if (guardUsb) minOf(o.volume,VolumeScale.NEW_USB_GAIN) else o.volume
        return sendControl("SetVolume",JSONObject().put("mode",mode.name).put("value_linear",gain.toDouble()))
    }

    private fun sendDsp(o: EngineOptions) = sendControl("SetDspConfig",JSONObject().put("config",o.dsp.json()))
    private fun sendStrict(enabled: Boolean) = sendControl("SetBitPerfect",JSONObject().put("enabled",enabled))

    fun configure(options: EngineOptions) {
        // Profile activation publishes a new options value while this method is on the stack.
        // Do not process a stale emission or create two USB host receivers.
        if (released || options!=prefs.options.value) return
        val old = lastOptions
        // Exit first: never restore boosted DSP or route options while the worker
        // is still in strict USB mode. A busy native control queue is retried.
        if (old?.bitPerfectRequested==true && !options.bitPerfectRequested && !sendStrict(false)) {
            setPlaying(false); return
        }
        lastOptions = options
        val changing = old?.mode != options.mode
        if (changing) confirmedLoads=-1L
        if (changing && old!=null && (prepared || wants)) {
            // A pending SAF open also reads wants. Clear it before a switch can finish on the speaker.
            val wasPlaying = wants
            setPlaying(false); abandonFocus()
            if (wasPlaying && options.mode==EngineMode.UsbDirect)
                waitForGrantUntil=SystemClock.elapsedRealtime()+30_000L
        }
        if (changing && options.mode==EngineMode.Oboe) {
            // Close/pause USB before local passthrough (unity) is even considered.
            usb?.close(); usb=null; activeUsb=false
            lastLocalDevice=-1
        }
        val routed=prefs.options.value // closing the old USB host can restore a local/default profile
        if (old?.volumeMode != routed.volumeMode || old.volume != routed.volume || changing) {
            if (!sendLevel(routed)) { lastOptions=old; setPlaying(false); return }
        }
        if (changing) {
            lastLocalDevice=-1
            command("SetOutputMode", JSONObject().put("mode",options.mode.name))?.let { reportIssue(NoticeKind.Control,it) }
            if (options.mode in setOf(EngineMode.Auto,EngineMode.UsbDirect) && usb==null) {
                val host = UsbHostController(ctx, { fd,id,name,key ->
                    val wasStrict=prefs.options.value.bitPerfectRequested
                    val level=prefs.useProfile(key,name,true)
                    // FIFO of native commands: restore this device's profile and quiet
                    // level BEFORE fd attach can reopen the route. Replug cannot inherit strict.
                    val accepted=(!wasStrict || level.bitPerfectRequested || sendStrict(false)) &&
                        sendLevel(level) && sendDsp(level) && NativeBindings.nAttachUsb(handle,fd,id,name).let { err ->
                        if (err==null) resolveIssue(NoticeKind.UsbAccess) else reportIssue(NoticeKind.UsbAccess,err)
                        err==null
                    }
                    beforeMute=0f
                    if (accepted && waitForGrantUntil>SystemClock.elapsedRealtime()) {
                        waitForGrantUntil=0L
                        main.post { if (!released && usb?.attached==true && prefs.options.value.mode==EngineMode.UsbDirect) {
                            if (!prepared) prepare()
                            play()
                        } }
                    }
                    accepted
                }, { id ->
                    activeUsb=false; waitForGrantUntil=0L; beforeMute=0f
                    // Detach is acknowledged by the worker: snapshot the USB pipe/fault before Pause parks it.
                    wants=false
                    if (!released) { abandonFocus(); setAwake(false) }
                    command("DetachUsbDevice",JSONObject().put("device_id",id))?.let { reportIssue(NoticeKind.UsbAccess,it) }
                    if (!released) { command("Pause")?.let { reportIssue(NoticeKind.Control,it) }; invalidateState() }
                    lastLocalDevice=-1
                    prefs.forgetRoute()
                }, { reportIssue(NoticeKind.UsbAccess,it); waitForGrantUntil=0L })
                usb=host; host.start()
            }
        }
        val effective=prefs.options.value
        if (old?.dsp!=effective.dsp || old.bitPerfectRequested!=effective.bitPerfectRequested) {
            if (!sendDsp(effective)) { lastOptions=old; setPlaying(false); return }
        }
        if (old?.quality != effective.quality) command("SetResamplerQuality",JSONObject().put("quality",effective.quality))?.let { reportIssue(NoticeKind.Control,it) }
        // Entry comes AFTER safe gain and explicit DSP bypass. Native must still
        // verify the hardware readback and exact format; requested != active.
        if (effective.bitPerfectRequested && old?.bitPerfectRequested!=true && !sendStrict(true)) {
            lastOptions=old; setPlaying(false); return
        }
        lastOptions=effective
    }

    fun requestUsb() {
        usb?.request()
        // The authorized DAC may already be attached when switching between Automatic and Direct.
        if (waitForGrantUntil>SystemClock.elapsedRealtime() && usb?.attached==true && prefs.options.value.mode==EngineMode.UsbDirect) {
            waitForGrantUntil=0L
            if (!prepared) prepare()
            play()
        }
    }
    fun hasDirectDevice() = activeUsb || usb?.attached==true

    // Only switch personal local profiles from the output device actually opened by Oboe.
    // Connected Bluetooth devices are not necessarily the active media route.
    private fun localProfile(id:Int) {
        if (id<=0 || id==lastLocalDevice || usb?.attached==true) return
        val dev=audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).firstOrNull { it.id==id } ?: return
        val name=dev.productName.toString().ifBlank { "Android" }
        val key=outputKey("android","${dev.type}:$name:${dev.address}")
        lastLocalDevice=id
        beforeMute=0f
        prefs.useProfile(key,name,false)
    }

    private fun adjustUsb(delta:Int) {
        if (!activeUsb || usb?.attached!=true) return
        val was=prefs.options.value.volume
        beforeMute=0f
        prefs.change { it.copy(volume=VolumeScale.adjust(was,delta)) }
        invalidateState()
    }
    override fun handleIncreaseDeviceVolume(flags:Int)=done { adjustUsb(1) }
    override fun handleDecreaseDeviceVolume(flags:Int)=done { adjustUsb(-1) }
    override fun handleSetDeviceMuted(muted:Boolean,flags:Int)=done {
        if (activeUsb && usb?.attached==true) {
            val v=prefs.options.value.volume
            if (muted && v>0f) { beforeMute=v; prefs.change { it.copy(volume=0f) } }
            else if (!muted && v==0f) {
                prefs.change { it.copy(volume=VolumeScale.reconnect(beforeMute)) }; beforeMute=0f
            }
            invalidateState()
        }
    }
    private fun fail(message: String, localIssue: Boolean = true) {
        playback = Player.STATE_IDLE; wants = false; prepared = false; loading = false
        error = PlaybackException(message,null,PlaybackException.ERROR_CODE_UNSPECIFIED)
        confirmedLoads=-1L; nextGeneration++; queued=null; queuedUri=null
        // The worker's current last_error is authoritative. Do not copy it into a
        // permanent Android notice that survives a successful new route/load.
        if (localIssue) reportIssue(NoticeKind.Load,message)
        abandonFocus(); setAwake(false); invalidateState()
    }
    @Suppress("WakelockTimeout")
    private fun setAwake(active: Boolean) { if (active && !wake.isHeld) wake.acquire() else if (!active && wake.isHeld) wake.release() }
    private fun abandonFocus() { if (focusRegistered) audio.abandonAudioFocusRequest(focus); hasFocus = false; focusRegistered = false; resumeOnGain = false }
    private fun setPlaying(play: Boolean, explicit: Boolean = false) {
        wants = play
        // Only a new user gesture may unlock a faulted USB route. A resolver still opening
        // the SAF fd has already submitted Stop; allow explicit Play to unlock before Load.
        if ((prepared && !loading) || (play && explicit)) {
            val op=if (!play) "Pause" else if (explicit) "Play" else "ResumeAfterFocus"
            command(op)?.let(::fail)
        }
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
    override fun getState(): State = timeline.buildUpon().setAvailableCommands(if(activeUsb) usbCommands else commands)
        .setDeviceInfo(if(activeUsb) usbInfo else DeviceInfo.UNKNOWN)
        .setDeviceVolume(if(activeUsb) VolumeScale.position(prefs.options.value.volume).roundToInt() else 0)
        .setIsDeviceMuted(activeUsb && prefs.options.value.volume==0f)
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
        if (!prepared || loading || confirmedLoads!=acceptedLoads) return
        val next = nextIndex()?.let(items::get)
        if (next?.mediaId == queued && next?.sourceUri == queuedUri) return
        clearNext()
        if (next == null) return
        val g = nextGeneration
        queued = next.mediaId; queuedUri = next.sourceUri
        open(next) { afd, e ->
            if (g != nextGeneration || !prepared) return@open
            if (loading || confirmedLoads!=acceptedLoads) {
                // No longer the acknowledged route. Retry staging after the new
                // snapshot instead of enqueueing into a failed/pending decoder.
                queued=null; queuedUri=null; nextGeneration++
                return@open
            }
            val err = if (afd == null) e?.message ?: "File unavailable" else
                NativeBindings.nLoadFd(handle,afd.parcelFileDescriptor.fd,afd.startOffset,afd.declaredLength,0,false,true)
            if (err != null) { reportIssue(NoticeKind.Queue,err); /* EOF will retry as an explicit track change */ }
            else resolveIssue(NoticeKind.Queue)
        }
    }
    private fun load() {
        val item = items.getOrNull(index) ?: return
        clearNext(); generation++; confirmedLoads=-1L; val g = generation
        error = null; duration = 0; sequence = 0
        // Silence the previous decoder immediately while a content provider resolves the next fd.
        command("Stop"); loading = true; playback = Player.STATE_BUFFERING
        rebuildTimeline()
        open(item) { afd,e ->
            if (generation != g || !prepared) return@open
            if (afd == null) { fail(e?.message ?: "File unavailable"); return@open }
            val err = NativeBindings.nLoadFd(handle,afd.parcelFileDescriptor.fd,afd.startOffset,afd.declaredLength,pos,wants,false)
            if (err != null) { fail(err); return@open }
            acceptedLoads++; loading = false
            // Submission is not success; the native worker may still be opening the
            // DAC. Queue only once that same load is acknowledged by the snapshot.
        }
    }
    private fun poll() {
        val j = JSONObject(NativeBindings.nSnapshot(handle))
        check(j.optInt("contract_version") == 1) { "Unsupported engine contract" }
        val sink=j.optString("active_sink")
        val state=j.optString("state")
        val current=prepared && !loading && j.optLong("load_sequence")==acceptedLoads
        val hasSource=j.optJSONObject("source_format")!=null
        val nativeFailure=state=="Error" || j.optJSONObject("last_error")!=null
        val held=j.optBoolean("usb_paused")
        if (prefs.options.value.bitPerfectRequested && (held || usb?.attached!=true || state=="Error"))
            prefs.setBitPerfectRequested(false)
        if (lastOptions!=prefs.options.value) configure(prefs.options.value)
        val live=sink.isNotEmpty() && sink!="null" && j.optJSONObject("output_format")!=null
        val remote = current && live && sink=="UsbUac" && usb?.attached==true
        if (activeUsb!=remote) { activeUsb=remote; invalidateState() }
        if (current && !remote && live && sink.startsWith("Oboe")) localProfile(j.optInt("android_device_id",-1))
        val ready=canStageNativeTrack(current,state,hasSource,nativeFailure,held)
        confirmedLoads=if (ready) acceptedLoads else -1L
        issue=issue?.takeUnless { it.recovered(generation,ready,live,state,prefs.options.value.mode,sink,hasFocus) }
        prefs.report.value = EngineReport(true,j,issue?.message)
        if (!current) return
        val seq = j.optLong("track_sequence")
        if (seq > sequence) {
            val i = items.indexOfFirst { it.mediaId == queued }
            sequence = seq
            if (i >= 0) { index = i; queued = null; queuedUri = null; duration = 0; rebuildTimeline() }
        }
        if (state=="Paused" && (wants || resumeOnGain || focusRegistered) && held) {
            wants=false; abandonFocus(); setAwake(false)
        }
        if (state == "Error") { fail(j.optJSONObject("last_error")?.optString("message") ?: "Engine error",localIssue=false); return }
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
            if (ready) stageNext()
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
        if (!playWhenReady) { waitForGrantUntil=0L; resumeOnGain = false; setPlaying(false); abandonFocus() }
        else if (prefs.options.value.mode==EngineMode.UsbDirect && usb?.attached!=true) {
            // Preserve a recent explicit play intent for the permission dialog only.
            waitForGrantUntil=SystemClock.elapsedRealtime()+30_000L
            val missing=if (usb?.devicePresent()==true) "UsbPermissionMissing" else "UsbDeviceMissing"
            reportIssue(NoticeKind.UsbAccess,missing)
            if (missing=="UsbDeviceMissing") waitForGrantUntil=0L
            setPlaying(false); abandonFocus()
            if (waitForGrantUntil>0L) usb?.request() // explicit Play is a user gesture
        } else {
            hasFocus = hasFocus || audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
            if (hasFocus) focusRegistered = true
            if (!hasFocus) { reportIssue(NoticeKind.Focus,"AudioFocusDenied"); setPlaying(false) }
            else {
                // Media-session Play (headphone/notification too) may arrive after an
                // open error. Prepare the selected track again before the explicit Play.
                if (!prepared && items.isNotEmpty()) {
                    if (playback==Player.STATE_ENDED) pos=0
                    prepared=true; load()
                }
                setPlaying(true, explicit=true)
            }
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
        waitForGrantUntil=0L; generation++; confirmedLoads=-1L; clearNext(); command("Stop"); prepared = false; loading = false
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
