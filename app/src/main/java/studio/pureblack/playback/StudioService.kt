package studio.pureblack.playback

import android.app.PendingIntent
import android.content.Intent
import android.media.AudioManager
import android.net.Uri
import android.os.Bundle
import androidx.media3.common.*
import androidx.media3.session.*
import androidx.media3.exoplayer.ExoPlayer
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import studio.pureblack.*
import studio.pureblack.engine.*
import studio.pureblack.playback.nativeengine.NativePlayer
import studio.pureblack.library.*
import java.util.UUID

const val SHUFFLE = "studio.pureblack.SHUFFLE"
const val REQUEST_USB = "studio.pureblack.REQUEST_USB"
const val SHUFFLED = "shuffled"
private const val SHUFFLE_ALBUM = "shuffleAlbum"
fun Track.item(artwork: Artwork, entry: String = UUID.randomUUID().toString(), shuffleAlbum: Boolean = false, collection: String? = null): MediaItem {
    val data = Bundle().apply { putLong("durationMs", ms ?: 0L); putString("uri", uri); putString("collection", collection) }
    val meta = MediaMetadata.Builder().setTitle(title).setArtist(artist).setAlbumTitle(album)
        .setArtworkUri(art?.let { Uri.fromFile(artwork.file(it)) }).setExtras(data).build()
    val item = MediaItem.Builder().setMediaId(entry).setUri(uri).setMimeType(when (codec) { "MP3" -> "audio/mpeg"; "WAV" -> "audio/wav"; "Vorbis" -> "audio/ogg"; "WavPack" -> "audio/x-wavpack"; else -> "audio/flac" }).setMediaMetadata(meta)
    if (shuffleAlbum) item.setRequestMetadata(MediaItem.RequestMetadata.Builder()
        .setExtras(Bundle().apply { putBoolean(SHUFFLE_ALBUM, true) }).build())
    return item.build()
}
val MediaItem.sourceUri: String get() = mediaMetadata.extras?.getString("uri").orEmpty()
val MediaItem.collection: String? get() = mediaMetadata.extras?.getString("collection")
fun restoreIndex(rows: List<QueueEntry>, current: String?) = rows.indexOfFirst { it.id == current }.coerceAtLeast(0)
fun restoredOrder(active: List<String>, original: List<String>): List<String> {
    val keep = active.toHashSet()
    val before = original.filter { it in keep }
    val known = before.toHashSet()
    return before + active.filterNot { it in known }
}

@androidx.annotation.OptIn(androidx.media3.common.util.UnstableApi::class)
class StudioService : MediaSessionService() {
    private val app get() = application as StudioApp
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private lateinit var player: Player
    private lateinit var session: MediaSession
    private lateinit var route: Route
    private var catalog: Map<String, Track> = emptyMap()
    private var shuffled = false
    private var original = emptyList<String>()
    private val writes = Channel<Pair<List<QueueEntry>, Transport>>(Channel.CONFLATED)
    private var savedTimeline: Timeline? = null
    private var savedRows = emptyList<QueueEntry>()
    private var pendingUsbGesture = false
    private var initialized = false
    private var writer: Job? = null
    private val listener = object : Player.Listener {
        override fun onEvents(player: Player, events: Player.Events) { save(); updateOutput() }
    }
    private fun legacy(): ExoPlayer = ExoPlayer.Builder(this, route.renderers)
        .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MUSIC).build(), true)
        .setHandleAudioBecomingNoisy(true).setWakeMode(C.WAKE_MODE_LOCAL).build()
    private fun backend(opts: EngineOptions): Player {
        if (opts.mode != EngineMode.LegacyMedia3 && NativeBindings.available) {
            var native: NativePlayer? = null
            try {
                native = NativePlayer(this,app.engine)
                native.configure(opts)
                return native
            } catch (e: Exception) {
                native?.release(); app.engine.report.value = EngineReport(issue = e.message ?: "EngineUnavailable")
            } catch (e: LinkageError) {
                native?.release(); app.engine.report.value = EngineReport(issue = "EngineUnavailable")
            }
        } else app.engine.report.value = EngineReport(issue = if (opts.mode == EngineMode.LegacyMedia3) null else "EngineUnavailable")
        return legacy()
    }
    private fun applyOptions(opts: EngineOptions) {
        val old = player
        if (old is NativePlayer && opts.mode != EngineMode.LegacyMedia3) { old.configure(opts); return }
        if (old is ExoPlayer && (opts.mode == EngineMode.LegacyMedia3 || !NativeBindings.available)) {
            app.engine.report.value = EngineReport(issue = if (opts.mode == EngineMode.LegacyMedia3) null else "EngineUnavailable")
            return
        }
        val items = (0 until old.mediaItemCount).map(old::getMediaItemAt)
        val index = old.currentMediaItemIndex; val position = old.currentPosition.coerceAtLeast(0)
        val repeat = old.repeatMode; val active = old.playWhenReady && old.playbackState != Player.STATE_ENDED && (old !is NativePlayer || !old.hasDirectDevice())
        val wasPrepared = old.playbackState != Player.STATE_IDLE
        old.removeListener(listener); old.pause(); old.stop()
        if (old is ExoPlayer) route.update(false,null)
        player = backend(opts)
        session.setPlayer(player)
        old.release() // previous backend has no active sink when playback resumes
        if (items.isNotEmpty()) player.setMediaItems(items,index.coerceIn(items.indices),position)
        player.repeatMode = repeat
        player.addListener(listener)
        if (wasPrepared) player.prepare()
        if (active) player.play()
        savedTimeline = null; save(); updateOutput()
    }
    override fun onCreate() {
        super.onCreate()
        app.ready.value = false
        route = Route(this) { if (::player.isInitialized && player is ExoPlayer) player.pause() }
        player = backend(app.engine.options.value)
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        session = MediaSession.Builder(this, player).setSessionActivity(open).setCallback(Callback()).build()
        scope.launch {
            app.dao.observeTracks().collect { tracks ->
                val updated = tracks.filter(Track::available).associateBy(Track::uri)
                val deleted = (catalog.keys - updated.keys) + tracks.filterNot(Track::available).map(Track::uri)
                catalog = updated
                val replacements = movedTrackAliases(tracks)
                if (replacements.isNotEmpty()) {
                    for (index in 0 until player.mediaItemCount) {
                        val item = player.getMediaItemAt(index)
                        val replacement = replacements[item.sourceUri] ?: continue
                        val position = player.currentPosition.takeIf { player.currentMediaItemIndex == index }
                        player.replaceMediaItem(index, replacement.item(app.art, item.mediaId, collection = item.collection))
                        if (position != null) player.seekTo(index, position)
                    }
                }
                if (deleted.isNotEmpty()) {
                    for (index in player.mediaItemCount - 1 downTo 0) {
                        if (player.getMediaItemAt(index).sourceUri in deleted) player.removeMediaItem(index)
                    }
                }
            }
        }
        val priorWriter = lastWriter
        writer = app.scope.launch {
            priorWriter?.join()
            var last: List<QueueEntry>? = null
            for ((rows, state) in writes) {
                if (rows == last) app.dao.saveTransport(state) else app.dao.snapshot(rows, state)
                last = rows
            }
        }
        lastWriter = writer
        scope.launch {
            priorWriter?.join()
            val all = app.dao.tracks()
            val tracks = visibleTracks(all, app.art.overrides.value).associateBy(Track::uri)
            val replacements = movedTrackAliases(all)
            val rows = app.dao.queue().map { row ->
                replacements[row.uri]?.let { row.copy(uri = it.uri) } ?: row
            }.filter { it.uri in tracks }
            val state = app.dao.transport()
            if (rows.isNotEmpty()) {
                player.setMediaItems(rows.map { tracks.getValue(it.uri).item(app.art, it.id, collection = it.collection) },
                    restoreIndex(rows, state?.entry), state?.takeIf { saved -> rows.any { it.id == saved.entry } }?.position ?: 0L)
                player.repeatMode = state?.repeat ?: Player.REPEAT_MODE_OFF
                shuffled = state?.shuffle ?: false
                original = state?.baseOrder.orEmpty().split(',').filter(String::isNotEmpty)
                publishShuffle()
                player.prepare()
            }
            initialized = true
            app.ready.value = true
            player.addListener(listener)
            scope.launch { app.engine.options.collect(::applyOptions) }
            if (pendingUsbGesture) { pendingUsbGesture=false; requestUsbFromSettings() }
            var ticks = 0
            while (isActive) {
                delay(500)
                updateOutput()
                if (++ticks % 10 == 0 && player.isPlaying) save()
            }
        }
    }
    private fun requestUsbFromSettings() {
        if (!initialized) { pendingUsbGesture=true; return }
        val o=app.engine.options.value
        if (o.mode!=EngineMode.UsbDirect && o.mode!=EngineMode.Auto) return
        // Model sent the gesture just after writing the mode. Do not lose it if the service
        // collector has not switched backends yet.
        if (player !is NativePlayer && NativeBindings.available) applyOptions(o)
        (player as? NativePlayer)?.let { it.configure(o); it.requestUsb() }
    }

    private fun updateOutput() {
        if (player is NativePlayer) {
            val report = app.engine.report.value
            val j = report.snapshot
            val status = j?.optJSONObject("bit_perfect_status")
            val fmt=j?.optJSONObject("output_format")
            val stream=fmt?.takeIf { it.optInt("sample_rate")>0 && it.optInt("channels")>0 }?.let {
                "PCM · ${it.optString("sample_format")} · ${rateKhz(it.optInt("sample_rate"))} kHz · ${it.optInt("channels")} ch"
            }
            val actual=j?.takeUnless { it.isNull("active_sink") }?.getString("active_sink")
            val cfg=app.engine.options.value
            val device=if (stream!=null && actual=="UsbUac" && cfg.usbProfile && cfg.profileName!=null) {
                val rates=j?.optJSONArray("device_supported_rates")
                DeviceSpecs(cfg.profileName,"USB",rates?.let { a -> (0 until a.length()).mapNotNull { i -> a.optInt(i).takeIf { it>0 } } }.orEmpty(),
                    emptyList(),emptyList())
            } else if (stream!=null && actual?.startsWith("Oboe")==true) {
                // Only report the actual Android device id from the opened Oboe stream,
                // not a guessed connected DAC. Rates/encodings are advertised capabilities;
                // stream still reports mixer PCM, not an asserted physical DAC bit depth.
                val id=j?.optInt("android_device_id",-1) ?: -1
                if (id>0) getSystemService(AudioManager::class.java).getDevices(AudioManager.GET_DEVICES_OUTPUTS)
                    .firstOrNull { it.id==id }?.specs("Android") else null
            } else null
            app.output.value = OutputState(stream=stream,device=device,currentDevice=device!=null,route = actual ?: "SONIQ",
                status = if (status?.optString("status") == "Active") "Bit-perfect" else "Bit-perfect: " + (status?.optString("reason") ?: "—"),
                detail = report.issue ?: j?.optJSONObject("last_error")?.optString("message").orEmpty())
            return
        }
        app.output.value = route.update(player.isPlaying, catalog[player.currentMediaItem?.sourceUri])
    }
    private fun save() {
        if (!initialized) return
        val timeline = player.currentTimeline
        if (savedTimeline !== timeline) {
            savedTimeline = timeline
            savedRows = (0 until player.mediaItemCount).map { i ->
                val item = player.getMediaItemAt(i)
                QueueEntry(item.mediaId, item.sourceUri, i, item.collection)
            }
        }
        writes.trySend(savedRows to Transport(entry = player.currentMediaItem?.mediaId, position = player.currentPosition.coerceAtLeast(0),
            repeat = player.repeatMode, shuffle = shuffled, baseOrder = original.joinToString(",")))
    }
    private fun publishShuffle() { session.setSessionExtras(Bundle().apply { putBoolean(SHUFFLED, shuffled) }) }
    private fun toggleShuffle() {
        val ids = (0 until player.mediaItemCount).map { player.getMediaItemAt(it).mediaId }
        if (ids.isEmpty()) return
        val order = if (!shuffled) {
            original = ids
            val current = player.currentMediaItemIndex
            listOf(ids[current]) + ids.filterIndexed { i, _ -> i != current }.shuffled()
        } else restoredOrder(ids, original)
        // Leave the playing MediaSource attached while replacing both sides in batches.
        val current = player.currentMediaItemIndex
        val byId = (0 until player.mediaItemCount).associate { index ->
            val item = player.getMediaItemAt(index)
            item.mediaId to item
        }
        val pivot = order.indexOf(ids[current])
        val reordered = order.map(byId::getValue)
        if (current + 1 < ids.size) player.removeMediaItems(current + 1, ids.size)
        if (current > 0) player.removeMediaItems(0, current)
        if (pivot > 0) player.addMediaItems(0, reordered.subList(0, pivot))
        if (pivot + 1 < reordered.size) player.addMediaItems(reordered.subList(pivot + 1, reordered.size))
        shuffled = !shuffled
        if (!shuffled) original = emptyList()
        publishShuffle(); save()
    }
    private inner class Callback : MediaSession.Callback {
        override fun onConnect(session: MediaSession, controller: MediaSession.ControllerInfo): MediaSession.ConnectionResult {
            val own = controller.uid == android.os.Process.myUid()
            if (!own && !controller.isTrusted) return MediaSession.ConnectionResult.reject()
            val commands = if (own) MediaSession.ConnectionResult.DEFAULT_PLAYER_COMMANDS.buildUpon()
                .remove(Player.COMMAND_SET_SHUFFLE_MODE).build() else Player.Commands.Builder().addAll(
                Player.COMMAND_PLAY_PAUSE, Player.COMMAND_PREPARE, Player.COMMAND_SEEK_TO_NEXT,
                Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
                Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_METADATA,
                Player.COMMAND_GET_TIMELINE, Player.COMMAND_STOP, Player.COMMAND_GET_DEVICE_VOLUME,
                Player.COMMAND_ADJUST_DEVICE_VOLUME_WITH_FLAGS).build()
            val extra = SessionCommands.Builder().apply { if (own) { add(SessionCommand(SHUFFLE, Bundle.EMPTY)); add(SessionCommand(REQUEST_USB, Bundle.EMPTY)) } }.build()
            return MediaSession.ConnectionResult.AcceptedResultBuilder(session).setAvailablePlayerCommands(commands)
                .setAvailableSessionCommands(extra).build()
        }
        override fun onCustomCommand(session: MediaSession, controller: MediaSession.ControllerInfo, command: SessionCommand, args: Bundle): ListenableFuture<SessionResult> {
            if (controller.uid == android.os.Process.myUid() && command.customAction == REQUEST_USB) {
                requestUsbFromSettings()
                return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
            }
            if (command.customAction != SHUFFLE || controller.uid != android.os.Process.myUid())
                return Futures.immediateFuture(SessionResult(SessionError.ERROR_NOT_SUPPORTED))
            toggleShuffle()
            return Futures.immediateFuture(SessionResult(SessionResult.RESULT_SUCCESS))
        }
        override fun onSetMediaItems(session: MediaSession, controller: MediaSession.ControllerInfo, mediaItems: List<MediaItem>,
                                     startIndex: Int, startPositionMs: Long): ListenableFuture<MediaSession.MediaItemsWithStartPosition> {
            val items = resolveItems(mediaItems)
            shuffled = items.firstOrNull()?.requestMetadata?.extras?.getBoolean(SHUFFLE_ALBUM) == true
            original = if (shuffled) items.map { it.mediaId } else emptyList()
            publishShuffle()
            val result = if (shuffled) MediaSession.MediaItemsWithStartPosition(items.shuffled(), 0, 0L)
                else MediaSession.MediaItemsWithStartPosition(items, startIndex, startPositionMs)
            return Futures.immediateFuture(result)
        }
        override fun onAddMediaItems(session: MediaSession, controller: MediaSession.ControllerInfo, mediaItems: List<MediaItem>): ListenableFuture<List<MediaItem>> =
            Futures.immediateFuture(resolveItems(mediaItems))

        private fun resolveItems(items: List<MediaItem>) = items.filter { Uri.parse(it.sourceUri).scheme == "content" }
            .map { it.buildUpon().setUri(it.sourceUri).build() }
    }
    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo) = session
    override fun onDestroy() {
        save(); writes.close(); app.ready.value = false
        scope.cancel(); route.close(); app.output.value = OutputState()
        session.release(); player.release(); app.engine.report.value = EngineReport()
        super.onDestroy()
    }
    companion object { private var lastWriter: Job? = null }
}

