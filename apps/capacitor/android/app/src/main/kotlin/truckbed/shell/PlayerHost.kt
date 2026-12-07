package truckbed.shell

import android.app.Activity
import android.app.PictureInPictureParams
import android.content.ComponentName
import android.content.Context
import android.graphics.Color
import android.media.MediaCodecList
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.util.Rational
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.annotation.OptIn
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.MimeTypes
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.TrackGroup
import androidx.media3.common.TrackSelectionOverride
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DecoderReuseEvaluation
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.analytics.AnalyticsListener
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import androidx.media3.ui.SubtitleView
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject
import com.google.common.util.concurrent.ListenableFuture
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL
import kotlin.concurrent.thread

/**
 * The native half of the UI's `Player` (apps/ui/src/player/types.ts): one Media3 player for the
 * app, drawn on a view below the transparent WebView, so the server UI's own controls sit on
 * top of the picture. assets/shell.js forwards the page's calls to [call]; state and events go
 * back through [attach]'s `emit`. [PlaybackService] wraps the same player in a media session.
 *
 * Everything here runs on the main thread.
 */
@OptIn(UnstableApi::class)
object PlayerHost {
    private const val TAG = "TruckBedShell"

    /** How often the page hears the position while something plays. */
    private const val TICK_MS = 250L

    /** Subtitles sit this far up (a fraction of the height) while the page's controls show. */
    private const val SUBTITLE_PADDING_WITH_CONTROLS = 0.2f

    /** The most artwork taken for the media notification. */
    private const val MAX_ARTWORK_BYTES = 4 * 1024 * 1024

    private val main = Handler(Looper.getMainLooper())
    private var player: ExoPlayer? = null
    private var activity: Activity? = null
    private var webView: WebView? = null
    private var playerView: PlayerView? = null
    private var emit: ((JSObject) -> Unit)? = null
    private var controller: ListenableFuture<MediaController>? = null
    private var pageBackground = Color.BLACK

    /** The player screen has a source (`true`) or closed. */
    var onActive: ((Boolean) -> Unit)? = null

    /** A rendition of an adaptive stream: its track group, the index in it, and the format. */
    private class Level(val group: TrackGroup, val index: Int, val format: Format)

    private var levels: List<Level> = emptyList()
    private var level = -1
    private var playingLevel = -1

    /** The page's `load` call the current source came from; it tags every state sent back. */
    private var load = 0
    private var active = false
    private var hasVideo = true
    private var readySent = false
    private var seekPending = false
    private var subtitleKey: String? = null
    private var error: JSObject? = null
    private var videoSize: Rational? = null
    private var pipEligible = false

    /** The decoder drawing the picture: its name, and whether it's the device's video hardware (null: unknown). */
    private var videoDecoder: Pair<String, Boolean?>? = null

    /** The video playing is wider than tall (full screen then turns the device sideways). */
    val landscapeVideo: Boolean
        get() = videoSize?.let { it.numerator > it.denominator } ?: true

    /** The app's one player, created at first use (by the page, or by the media session's service). */
    fun ensurePlayer(context: Context): ExoPlayer {
        player?.let { return it }
        val app = context.applicationContext
        val http = DefaultHttpDataSource.Factory()
            .setUserAgent("TruckBedAndroid/${BuildConfig.VERSION_NAME}")
            .setAllowCrossProtocolRedirects(true)
        val created = ExoPlayer.Builder(app)
            .setMediaSourceFactory(DefaultMediaSourceFactory(app).setDataSourceFactory(http))
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(),
                /* handleAudioFocus = */ true,
            )
            // Unplugging headphones pauses; the network stays awake with the screen off.
            .setHandleAudioBecomingNoisy(true)
            .setWakeMode(C.WAKE_MODE_NETWORK)
            .build()
        created.addListener(listener)
        created.addAnalyticsListener(analytics)
        player = created
        return created
    }

    /**
     * Puts the video view below [web] and takes over Back. [background] is the page colour the
     * WebView shows while nothing plays; [emit] delivers state and events to the page.
     */
    fun attach(activity: Activity, web: WebView, background: Int, emit: (JSObject) -> Unit) {
        this.activity = activity
        this.webView = web
        this.emit = emit
        pageBackground = background
        val view = PlayerView(activity).apply {
            useController = false
            resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
            setShutterBackgroundColor(Color.BLACK)
            setBackgroundColor(Color.BLACK)
            visibility = View.GONE
        }
        (web.parent as ViewGroup).addView(view, 0, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        playerView = view
    }

    /** The activity is going away: playback ends with it. */
    fun detach(activity: Activity) {
        if (this.activity !== activity) return
        stop()
        this.activity = null
        webView = null
        playerView = null
        emit = null
        onActive = null
    }

    /** A call from the page's `Player` (assets/shell.js). */
    fun call(method: String, args: JSObject) {
        main.post {
            try {
                dispatch(method, args)
            } catch (e: Exception) {
                Log.e(TAG, "player call $method failed", e)
            }
        }
    }

    /** A line in the log of debug builds: the page's calls and the events sent back. */
    private inline fun debug(message: () -> String) {
        if (BuildConfig.DEBUG) Log.d(TAG, message())
    }

    private fun dispatch(method: String, a: JSObject) {
        debug { "call $method ${if (method == "load") a.getString("kind") else a}" }
        when (method) {
            "load" -> load(a)
            "play" -> player?.play()
            "pause" -> player?.pause()
            "seek" -> {
                seekPending = true
                player?.seekTo((a.getDouble("sec") * 1000).toLong())
            }
            "setVolume" -> player?.volume = a.getDouble("volume").toFloat()
            "setLevel" -> {
                val p = player ?: return
                level = a.getInt("index")
                val params = p.trackSelectionParameters.buildUpon().clearOverridesOfType(C.TRACK_TYPE_VIDEO)
                levels.getOrNull(level)?.let { params.setOverrideForType(TrackSelectionOverride(it.group, it.index)) }
                p.trackSelectionParameters = params.build()
                send("stream")
            }
            "setLevelCap" -> {
                val p = player ?: return
                val cap = levels.getOrNull(a.getInt("index"))?.format?.bitrate ?: Int.MAX_VALUE
                p.trackSelectionParameters = p.trackSelectionParameters.buildUpon().setMaxVideoBitrate(cap).build()
            }
            "setSubtitle" -> {
                subtitleKey = a.getString("key")
                applySubtitle()
            }
            "setControlsVisible" -> playerView?.subtitleView?.setBottomPaddingFraction(
                if (a.getBoolean("visible")) SUBTITLE_PADDING_WITH_CONTROLS else SubtitleView.DEFAULT_BOTTOM_PADDING_FRACTION,
            )
            "retry" -> {
                error = null
                player?.prepare()
            }
            "stop" -> stop()
            else -> Log.w(TAG, "unknown player call $method")
        }
    }

    private fun load(a: JSObject) {
        val act = activity ?: return
        val p = ensurePlayer(act)
        val url = a.getString("url") ?: return
        load = a.getInt("load")
        hasVideo = a.optBoolean("hasVideo", true)
        levels = emptyList()
        level = -1
        playingLevel = -1
        error = null
        readySent = false
        seekPending = false
        subtitleKey = null
        videoSize = null

        val subtitles = a.optJSONArray("subtitles")
        val tracks = (0 until (subtitles?.length() ?: 0)).map { i ->
            val track = subtitles!!.getJSONObject(i)
            MediaItem.SubtitleConfiguration.Builder(Uri.parse(track.getString("url")))
                .setMimeType(MimeTypes.TEXT_VTT)
                .setId(track.getString("key"))
                .setLanguage(if (track.isNull("language")) null else track.getString("language"))
                .setLabel(track.optString("label"))
                .build()
        }
        val item = MediaItem.Builder().setUri(url).setMediaMetadata(metadata(a, null)).setSubtitleConfigurations(tracks)
        if (a.getString("kind") == "hls") item.setMimeType(MimeTypes.APPLICATION_M3U8)

        // Automatic quality with no cap, and no subtitle until the page picks one.
        p.trackSelectionParameters = p.trackSelectionParameters.buildUpon()
            .clearOverrides()
            .setMaxVideoBitrate(Int.MAX_VALUE)
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true)
            .build()
        p.volume = a.optDouble("volume", 1.0).toFloat()
        p.setMediaItem(item.build(), (a.optDouble("startSec", 0.0) * 1000).toLong())
        p.prepare()
        p.playWhenReady = true
        if (!active) onActive?.invoke(true)
        active = true

        playerView?.let {
            it.player = p
            it.visibility = View.VISIBLE
        }
        webView?.setBackgroundColor(Color.TRANSPARENT)
        connectSession(act)
        a.getString("artworkUrl")?.let { fetchArtwork(it, load, a) }
        tick()
    }

    /** What the media notification and the lock screen show. */
    private fun metadata(a: JSObject, artwork: ByteArray?): MediaMetadata {
        val builder = MediaMetadata.Builder()
            .setTitle(a.getString("title"))
            .setArtist(a.getString("subtitle"))
        if (artwork != null) builder.setArtworkData(artwork, MediaMetadata.PICTURE_TYPE_FRONT_COVER)
        return builder.build()
    }

    /**
     * Artwork needs the page's session cookie (a stream token doesn't cover it), so it's fetched
     * here with the WebView's cookies and handed to the session as bytes.
     */
    private fun fetchArtwork(url: String, forLoad: Int, a: JSObject) {
        val cookie = CookieManager.getInstance().getCookie(url)
        thread(name = "truckbed-artwork") {
            val bytes = try {
                val connection = URL(url).openConnection() as HttpURLConnection
                connection.connectTimeout = 10_000
                connection.readTimeout = 10_000
                if (cookie != null) connection.setRequestProperty("Cookie", cookie)
                try {
                    if (connection.responseCode != 200 || connection.contentLengthLong > MAX_ARTWORK_BYTES) null
                    else connection.inputStream.use { input ->
                        val out = ByteArrayOutputStream()
                        val chunk = ByteArray(16 * 1024)
                        while (out.size() <= MAX_ARTWORK_BYTES) {
                            val read = input.read(chunk)
                            if (read < 0) break
                            out.write(chunk, 0, read)
                        }
                        out.toByteArray()
                    }.takeIf { it.size <= MAX_ARTWORK_BYTES }
                } finally {
                    connection.disconnect()
                }
            } catch (e: Exception) {
                Log.w(TAG, "artwork not loaded: $e")
                null
            } ?: return@thread
            main.post {
                val p = player ?: return@post
                val current = p.currentMediaItem ?: return@post
                // Only the metadata changes, so playback carries on untouched.
                if (active && load == forLoad) p.replaceMediaItem(0, current.buildUpon().setMediaMetadata(metadata(a, bytes)).build())
            }
        }
    }

    /** Shows the subtitle the page picked, once the source's tracks are known. */
    private fun applySubtitle() {
        val p = player ?: return
        val key = subtitleKey
        val params = p.trackSelectionParameters.buildUpon()
            .clearOverridesOfType(C.TRACK_TYPE_TEXT)
            .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, key == null)
        if (key != null) {
            for (group in p.currentTracks.groups) {
                if (group.type != C.TRACK_TYPE_TEXT) continue
                for (i in 0 until group.length) {
                    // A side-loaded track keeps its configured id, behind the source's own prefix.
                    val id = group.getTrackFormat(i).id ?: continue
                    if (id == key || id.endsWith(":$key")) params.setOverrideForType(TrackSelectionOverride(group.mediaTrackGroup, i))
                }
            }
        }
        p.trackSelectionParameters = params.build()
        debug { "subtitle $key of ${p.currentTracks.groups.filter { it.type == C.TRACK_TYPE_TEXT }.map { it.getTrackFormat(0).id }}" }
    }

    /** The player screen closed (or its page went away): nothing plays, nothing shows. */
    fun stop() {
        if (!active) return
        active = false
        onActive?.invoke(false)
        pipEligible = false
        main.removeCallbacks(ticker)
        player?.let {
            it.stop()
            it.clearMediaItems()
        }
        playerView?.let {
            it.player = null
            it.visibility = View.GONE
        }
        webView?.setBackgroundColor(pageBackground)
        // Without a controller the session's service ends, and its notification with it.
        controller?.let { MediaController.releaseFuture(it) }
        controller = null
        updatePip()
    }

    /** A bound controller starts [PlaybackService]: the notification, lock-screen controls, playback in the background. */
    private fun connectSession(context: Context) {
        if (controller != null) return
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        controller = MediaController.Builder(context, token).buildAsync()
    }

    private fun state(): JSObject {
        val p = player ?: return JSObject()
        val counters = p.videoDecoderCounters
        counters?.ensureUpdated()
        val dropped = counters?.droppedBufferCount ?: 0
        val shown = (counters?.renderedOutputBufferCount ?: 0) + (counters?.skippedOutputBufferCount ?: 0)
        val list = JSArray()
        levels.forEach { list.put(JSObject().put("height", it.format.height).put("bitrate", it.format.bitrate)) }
        val duration = p.duration
        val decoder = videoDecoder?.let { (name, hardware) ->
            JSObject().put("name", name).apply { if (hardware != null) put("hardware", hardware) }
        }
        return JSObject()
            .put("currentTime", p.currentPosition / 1000.0)
            .put("duration", if (duration == C.TIME_UNSET) 0.0 else duration / 1000.0)
            .put("paused", !p.playWhenReady)
            .put("ended", p.playbackState == Player.STATE_ENDED)
            .put("loading", p.playbackState == Player.STATE_BUFFERING)
            .put("bufferedEnd", p.bufferedPosition / 1000.0)
            .put("levels", list)
            .put("level", level)
            .put("playingLevel", playingLevel)
            .put("error", error ?: JSObject.NULL)
            .put("stats", JSObject().put("dropped", dropped).put("decoded", shown + dropped).put("videoDecoder", decoder ?: JSObject.NULL))
    }

    /** Sends the state to the page, with the `Player` events that just happened. */
    private fun send(vararg events: String) {
        if (!active) return
        if (events.isNotEmpty()) debug { "events ${events.joinToString()} at ${player?.currentPosition} ms, state ${player?.playbackState}" }
        emit?.invoke(JSObject().put("load", load).put("state", state()).put("events", JSArray(events.toList())))
    }

    private val ticker = Runnable { tick() }

    private fun tick() {
        main.removeCallbacks(ticker)
        if (!active) return
        val p = player
        if (p != null && (p.isPlaying || p.playbackState == Player.STATE_BUFFERING)) send()
        main.postDelayed(ticker, TICK_MS)
    }

    private val listener = object : Player.Listener {
        override fun onPlaybackStateChanged(state: Int) {
            val events = mutableListOf<String>()
            if (state == Player.STATE_READY && !readySent) {
                readySent = true
                events.add("ready")
            }
            if (state == Player.STATE_READY && seekPending) {
                seekPending = false
                events.add("seeked")
            }
            if (state == Player.STATE_ENDED) events.add("ended")
            send(*events.toTypedArray())
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            send(if (playWhenReady) "play" else "pause")
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            playerView?.keepScreenOn = isPlaying
            updatePip()
        }

        override fun onTracksChanged(tracks: Tracks) {
            val playable = mutableListOf<Level>()
            var videoGroups = 0
            for (group in tracks.groups) {
                if (group.type != C.TRACK_TYPE_VIDEO) continue
                videoGroups++
                for (i in 0 until group.length) {
                    if (group.isTrackSupported(i)) playable.add(Level(group.mediaTrackGroup, i, group.getTrackFormat(i)))
                }
            }
            // The page wants renditions lowest bitrate first, and none for a single one.
            levels = if (playable.size > 1) playable.sortedBy { it.format.bitrate } else emptyList()
            applySubtitle()
            if (hasVideo && videoGroups > 0 && playable.isEmpty() && error == null) {
                error = JSObject().put("kind", "unsupported").put("code", "no-picture").put("detail", "no decoder for the video track")
                send("stream", "error")
            } else {
                send("stream")
            }
        }

        override fun onPlayerError(e: PlaybackException) {
            // Media3 numbers its input and network errors 2000 to 2999.
            val network = e.errorCode in 2000..2999
            error = JSObject()
                .put("kind", if (network) "network" else "unsupported")
                .put("detail", "${e.errorCodeName}: ${e.message}${e.cause?.let { " ($it)" } ?: ""}")
            send("error")
        }
    }

    /** Whether the decoder called [name] runs on the device's video hardware; null where Android doesn't say. */
    private fun isHardwareDecoder(name: String): Boolean? {
        if (Build.VERSION.SDK_INT < 29) return null
        return MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos.firstOrNull { it.name == name }?.isHardwareAccelerated
    }

    private val analytics = object : AnalyticsListener {
        override fun onVideoDecoderInitialized(eventTime: AnalyticsListener.EventTime, decoderName: String, initializedTimestampMs: Long, initializationDurationMs: Long) {
            videoDecoder = decoderName to isHardwareDecoder(decoderName)
            debug { "video decoder $videoDecoder" }
        }

        override fun onVideoDecoderReleased(eventTime: AnalyticsListener.EventTime, decoderName: String) {
            if (videoDecoder?.first == decoderName) videoDecoder = null
        }

        override fun onVideoInputFormatChanged(eventTime: AnalyticsListener.EventTime, format: Format, reuse: DecoderReuseEvaluation?) {
            // A playlist states each rendition's peak bitrate, its segments their own: match by height.
            playingLevel = levels.indexOfFirst { it.format.height == format.height }
            if (format.width > 0 && format.height > 0) videoSize = Rational(format.width, format.height)
            updatePip()
            send("stream")
        }
    }

    // ---- Picture in picture (the activity forwards its callbacks) ----

    /** The page says whether picture in picture would make sense now (`ShellBridge.pipHint`). */
    fun setPipEligible(eligible: Boolean) {
        pipEligible = eligible
        updatePip()
    }

    private fun pipWanted() = pipEligible && active && hasVideo && player?.isPlaying == true

    private fun pipParams(): PictureInPictureParams {
        // The system takes ratios between 1:2.39 and 2.39:1.
        val size = videoSize ?: Rational(16, 9)
        val ratio = size.toFloat().coerceIn(1 / 2.39f, 2.39f)
        val builder = PictureInPictureParams.Builder()
            .setAspectRatio(if (ratio == size.toFloat()) size else Rational((ratio * 1000).toInt(), 1000))
        // From Android 12 the system enters picture in picture by itself when the viewer goes Home.
        if (Build.VERSION.SDK_INT >= 31) builder.setAutoEnterEnabled(pipWanted())
        return builder.build()
    }

    private fun updatePip() {
        activity?.setPictureInPictureParams(pipParams())
    }

    /** The viewer left the app (Home): before Android 12 the app enters picture in picture itself. */
    fun onUserLeaveHint(activity: Activity) {
        if (Build.VERSION.SDK_INT < 31 && pipWanted()) activity.enterPictureInPictureMode(pipParams())
    }

    /** In picture in picture only the video shows: the page (the controls) hides. */
    fun onPipChanged(inPip: Boolean) {
        webView?.visibility = if (inPip) View.INVISIBLE else View.VISIBLE
    }
}
