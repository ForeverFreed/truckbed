package dev.truckbed.shell

import android.annotation.SuppressLint
import android.app.Activity
import android.app.PictureInPictureParams
import android.content.ComponentName
import android.content.Context
import android.graphics.Color
import android.media.MediaCodecList
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.util.Rational
import android.view.Display
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.WebView
import android.widget.FrameLayout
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
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.google.common.util.concurrent.ListenableFuture
import org.json.JSONArray
import org.json.JSONObject

/**
 * C1 spike: the native half of `window.truckbedShell` (shared by the Tauri and Capacitor shells).
 * One ExoPlayer for the app (the MediaSessionService wraps the same instance), a PlayerView
 * behind the WebView, state/events back to the page through evaluateJavascript.
 */
@UnstableApi
object TruckBedMedia {
    const val TAG = "TruckBedShell"
    private val main = Handler(Looper.getMainLooper())
    var player: ExoPlayer? = null
        private set
    private var http: DefaultHttpDataSource.Factory? = null
    private var activity: Activity? = null
    private var webView: WebView? = null
    private var playerView: PlayerView? = null
    private var controller: ListenableFuture<MediaController>? = null

    private var levels: List<Triple<TrackGroup, Int, Format>> = emptyList()
    private var level = -1
    private var playingLevel = -1
    private var hasVideo = true
    private var active = false
    private var readySent = false
    private var seekPending = false
    private var error: JSONObject? = null
    private var decoder = ""
    private var videoSize = Rational(16, 9)

    /** What the device decodes (MediaCodecList), as the UI's ClientCapabilities plus a debug list. */
    fun capabilities(ctx: Context): JSONObject {
        val names = mapOf(
            "video/avc" to "h264", "video/hevc" to "hevc", "video/av01" to "av1", "video/x-vnd.on2.vp9" to "vp9",
            "audio/mp4a-latm" to "aac", "audio/mpeg" to "mp3", "audio/opus" to "opus", "audio/flac" to "flac",
            "audio/ac3" to "ac3", "audio/eac3" to "eac3",
        )
        val video = linkedSetOf<String>()
        val audio = linkedSetOf<String>()
        val decoders = JSONArray()
        var main10 = false
        for (info in MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos) {
            if (info.isEncoder) continue
            for (type in info.supportedTypes) {
                val name = names[type.lowercase()] ?: continue
                if (type.startsWith("video/")) video.add(name) else audio.add(name)
                val hw = if (Build.VERSION.SDK_INT >= 29) info.isHardwareAccelerated else null
                decoders.put(JSONObject().put("codec", name).put("decoder", info.name).put("hw", hw))
                if (type == "video/hevc") {
                    val caps = info.getCapabilitiesForType(type)
                    if (caps.profileLevels.any { it.profile == android.media.MediaCodecInfo.CodecProfileLevel.HEVCProfileMain10HDR10 }) main10 = true
                }
            }
        }
        @Suppress("DEPRECATION")
        val display = (ctx.getSystemService(Context.DISPLAY_SERVICE) as android.hardware.display.DisplayManager).getDisplay(Display.DEFAULT_DISPLAY)
        @Suppress("DEPRECATION")
        val hdrTypes = display?.hdrCapabilities?.supportedHdrTypes ?: IntArray(0)
        val hdrDisplay = hdrTypes.contains(Display.HdrCapabilities.HDR_TYPE_HDR10)
        val caps = JSONObject()
            .put("containers", JSONArray(listOf("mp4", "mkv", "webm")))
            .put("videoCodecs", JSONArray(video.toList()))
            .put("audioCodecs", JSONArray(audio.toList()))
            .put("hls", true)
            .put("hdr", hdrDisplay && main10)
            .put("maxHeight", JSONObject.NULL)
            .put("maxBitrate", JSONObject.NULL)
            .put("maxAudioChannels", 2)
        return JSONObject().put("capabilities", caps).put("decoders", decoders)
            .put("hdrDisplay", hdrDisplay).put("hevcMain10Hdr10", main10)
    }

    fun ensurePlayer(ctx: Context): ExoPlayer {
        player?.let { return it }
        val app = ctx.applicationContext
        val f = DefaultHttpDataSource.Factory().setUserAgent("TruckBedShell/0 (c1-spike)").setAllowCrossProtocolRedirects(true)
        http = f
        val p = ExoPlayer.Builder(app)
            .setMediaSourceFactory(DefaultMediaSourceFactory(app).setDataSourceFactory(f))
            .setAudioAttributes(AudioAttributes.Builder().setUsage(C.USAGE_MEDIA).setContentType(C.AUDIO_CONTENT_TYPE_MOVIE).build(), true)
            .setHandleAudioBecomingNoisy(true)
            .build()
        p.addListener(listener)
        p.addAnalyticsListener(analytics)
        player = p
        Log.i(TAG, "ExoPlayer created")
        return p
    }

    /** Called by each shell's plugin once it has the activity and WebView. */
    @SuppressLint("RequiresFeature")
    fun attach(act: Activity, wv: WebView) {
        activity = act
        webView = wv
        val caps = capabilities(act)
        Log.i(TAG, "capabilities $caps")
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(wv, "window.__truckbedCaps=$caps;", setOf("*"))
        } else Log.w(TAG, "DOCUMENT_START_SCRIPT unsupported: capabilities not injected")
        // A PlayerView behind the WebView, in a FrameLayout that takes the WebView's place.
        main.post {
            val parent = wv.parent as ViewGroup
            val index = parent.indexOfChild(wv)
            val lp = wv.layoutParams
            parent.removeView(wv)
            val frame = FrameLayout(act)
            val pv = PlayerView(act).apply {
                useController = false
                resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
                setShutterBackgroundColor(Color.BLACK)
                setBackgroundColor(Color.BLACK)
                visibility = android.view.View.GONE
            }
            frame.addView(pv, FrameLayout.LayoutParams(-1, -1))
            frame.addView(wv, FrameLayout.LayoutParams(-1, -1))
            parent.addView(frame, index, lp)
            playerView = pv
            // Registered last, so it runs before the framework's own Back handling (wry/Tauri, Capacitor).
            (act as? androidx.activity.ComponentActivity)?.onBackPressedDispatcher?.addCallback(act, object : androidx.activity.OnBackPressedCallback(true) {
                override fun handleOnBackPressed() = onBack(act)
            })
            Log.i(TAG, "attached: WebView parent ${parent.javaClass.name}, PlayerView behind it; ${WebViewCompat.getCurrentWebViewPackage(act)?.versionName}")
        }
    }

    /** One entry point for both frameworks' IPC: fire-and-forget, run on the main thread. */
    fun call(method: String, args: JSONObject) {
        main.post {
            try {
                dispatch(method, args)
            } catch (e: Exception) {
                Log.e(TAG, "call $method failed", e)
            }
        }
    }

    private fun dispatch(method: String, a: JSONObject) {
        val act = activity
        when (method) {
            "mark" -> Log.i(TAG, "mark t=${SystemClock.uptimeMillis()} $a")
            "load" -> {
                val p = ensurePlayer(act ?: return)
                val url = a.getString("url")
                CookieManager.getInstance().getCookie(url)?.let { http?.setDefaultRequestProperties(mapOf("Cookie" to it)) }
                hasVideo = a.optBoolean("hasVideo", true)
                val subs = a.optJSONArray("subtitles") ?: JSONArray()
                val item = MediaItem.Builder().setUri(url)
                    .setMediaMetadata(MediaMetadata.Builder().setTitle(a.optString("title", "TruckBed")).setArtist("TruckBed").build())
                    .setSubtitleConfigurations((0 until subs.length()).map {
                        val s = subs.getJSONObject(it)
                        MediaItem.SubtitleConfiguration.Builder(android.net.Uri.parse(s.getString("url")))
                            .setMimeType(MimeTypes.TEXT_VTT).setId(s.getString("key"))
                            .setLanguage(s.optString("language").ifEmpty { null }).setLabel(s.optString("label")).build()
                    })
                if (a.optString("kind") == "hls") item.setMimeType(MimeTypes.APPLICATION_M3U8)
                levels = emptyList(); level = -1; playingLevel = -1; error = null; readySent = false; seekPending = false
                p.trackSelectionParameters = p.trackSelectionParameters.buildUpon().clearOverrides()
                    .setMaxVideoBitrate(Int.MAX_VALUE).setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true).build()
                p.setMediaItem(item.build(), (a.optDouble("startSec", 0.0) * 1000).toLong())
                p.prepare()
                p.playWhenReady = true
                active = true
                playerView?.player = p
                playerView?.visibility = android.view.View.VISIBLE
                webView?.setBackgroundColor(Color.TRANSPARENT)
                connectSession(act)
                Log.i(TAG, "load ${a.optString("kind")} $url start=${a.optDouble("startSec")}")
                tick()
            }
            "play" -> player?.play()
            "pause" -> player?.pause()
            "seek" -> { seekPending = true; player?.seekTo((a.getDouble("sec") * 1000).toLong()) }
            "setVolume" -> player?.volume = a.getDouble("volume").toFloat()
            "setLevel" -> {
                val p = player ?: return
                level = a.getInt("index")
                val b = p.trackSelectionParameters.buildUpon().clearOverridesOfType(C.TRACK_TYPE_VIDEO)
                levels.getOrNull(level)?.let { b.setOverrideForType(TrackSelectionOverride(it.first, it.second)) }
                p.trackSelectionParameters = b.build()
                emit("stream")
            }
            "setLevelCap" -> {
                val p = player ?: return
                val cap = levels.getOrNull(a.getInt("index"))?.third?.bitrate ?: Int.MAX_VALUE
                p.trackSelectionParameters = p.trackSelectionParameters.buildUpon().setMaxVideoBitrate(cap).build()
            }
            "setSubtitle" -> {
                val p = player ?: return
                val key = if (a.isNull("key")) null else a.getString("key")
                val b = p.trackSelectionParameters.buildUpon().clearOverridesOfType(C.TRACK_TYPE_TEXT)
                    .setTrackTypeDisabled(C.TRACK_TYPE_TEXT, key == null)
                if (key != null) {
                    for (g in p.currentTracks.groups) {
                        if (g.type != C.TRACK_TYPE_TEXT) continue
                        for (i in 0 until g.length) if (g.getTrackFormat(i).id?.endsWith(key) == true) {
                            b.setOverrideForType(TrackSelectionOverride(g.mediaTrackGroup, i))
                        }
                    }
                }
                p.trackSelectionParameters = b.build()
            }
            "destroy" -> {
                active = false
                player?.let { it.stop(); it.clearMediaItems() }
                playerView?.visibility = android.view.View.GONE
                webView?.setBackgroundColor(Color.BLACK)
                Log.i(TAG, "destroy")
            }
        }
    }

    /** Binding a MediaController starts the MediaSessionService (notification, lock screen, background). */
    private fun connectSession(ctx: Context) {
        if (controller != null) return
        val token = SessionToken(ctx, ComponentName(ctx, PlaybackService::class.java))
        controller = MediaController.Builder(ctx, token).buildAsync().also {
            it.addListener({ Log.i(TAG, "MediaController connected") }, main::post)
        }
    }

    private fun state(): JSONObject {
        val p = player ?: return JSONObject()
        val counters = p.videoDecoderCounters
        counters?.ensureUpdated()
        val lv = JSONArray()
        levels.forEach { lv.put(JSONObject().put("height", it.third.height).put("bitrate", it.third.bitrate)) }
        val dur = p.duration
        return JSONObject()
            .put("currentTime", p.currentPosition / 1000.0)
            .put("duration", if (dur == C.TIME_UNSET) 0.0 else dur / 1000.0)
            .put("paused", !p.playWhenReady)
            .put("ended", p.playbackState == Player.STATE_ENDED)
            .put("loading", p.playbackState == Player.STATE_BUFFERING)
            .put("bufferedEnd", p.bufferedPosition / 1000.0)
            .put("levels", lv).put("level", level).put("playingLevel", playingLevel)
            .put("error", error ?: JSONObject.NULL)
            .put("decoder", decoder)
            .put("stats", JSONObject()
                .put("dropped", counters?.droppedBufferCount ?: 0)
                .put("decoded", (counters?.renderedOutputBufferCount ?: 0) + (counters?.droppedBufferCount ?: 0) + (counters?.skippedOutputBufferCount ?: 0)))
    }

    private fun emit(vararg events: String) {
        val wv = webView ?: return
        val msg = JSONObject().put("state", state()).put("events", JSONArray(events.toList()))
        wv.evaluateJavascript("window.__truckbedNative&&window.__truckbedNative.emit($msg)", null)
    }

    private val ticker = Runnable { tick() }
    private fun tick() {
        main.removeCallbacks(ticker)
        if (!active) return
        if (player?.isPlaying == true) emit()
        main.postDelayed(ticker, 500)
    }

    private val listener = object : Player.Listener {
        override fun onPlaybackStateChanged(state: Int) {
            val ev = mutableListOf<String>()
            if (state == Player.STATE_READY && !readySent) { readySent = true; ev.add("ready") }
            if (state == Player.STATE_READY && seekPending) { seekPending = false; ev.add("seeked") }
            if (state == Player.STATE_ENDED) ev.add("ended")
            Log.i(TAG, "state $state ${ev.joinToString()}")
            emit(*ev.toTypedArray())
        }

        override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
            emit(if (playWhenReady) "play" else "pause")
        }

        override fun onIsPlayingChanged(isPlaying: Boolean) {
            Log.i(TAG, "isPlaying $isPlaying")
            updatePip()
        }

        override fun onTracksChanged(tracks: Tracks) {
            val list = mutableListOf<Triple<TrackGroup, Int, Format>>()
            var videoGroups = 0
            for (g in tracks.groups) {
                if (g.type != C.TRACK_TYPE_VIDEO) continue
                videoGroups++
                for (i in 0 until g.length) if (g.isTrackSupported(i)) list.add(Triple(g.mediaTrackGroup, i, g.getTrackFormat(i)))
            }
            levels = if (list.size > 1) list.sortedBy { it.third.bitrate } else emptyList()
            Log.i(TAG, "tracks: ${list.size} playable video tracks in $videoGroups groups: ${list.map { "${it.third.height}p@${it.third.bitrate} ${it.third.codecs}" }}")
            if (hasVideo && videoGroups > 0 && list.isEmpty() && error == null) {
                error = JSONObject().put("kind", "unsupported").put("code", "no-picture").put("detail", "no decoder for the video track")
                emit("stream", "error")
            } else emit("stream")
        }

        override fun onPlayerError(e: PlaybackException) {
            val network = e.errorCode in 2000..2999
            error = JSONObject().put("kind", if (network) "network" else "unsupported")
                .put("detail", "${e.errorCodeName}: ${e.message}${e.cause?.let { " ($it)" } ?: ""}")
            Log.w(TAG, "error $error")
            emit("error")
        }
    }

    private val analytics = object : AnalyticsListener {
        override fun onVideoInputFormatChanged(t: AnalyticsListener.EventTime, format: Format, r: DecoderReuseEvaluation?) {
            // HLS declares BANDWIDTH (peak) per variant; the chunk format carries a different bitrate: match by height.
            playingLevel = levels.indexOfFirst { it.third.height == format.height }
            Log.i(TAG, "video format ${format.width}x${format.height} ${format.codecs} @${format.bitrate} -> level $playingLevel")
            if (format.width > 0 && format.height > 0) videoSize = Rational(format.width, format.height)
            emit("stream")
        }

        override fun onVideoDecoderInitialized(t: AnalyticsListener.EventTime, name: String, initializedTimestampMs: Long, initializationDurationMs: Long) {
            decoder = name
            Log.i(TAG, "video decoder $name")
        }

        override fun onAudioDecoderInitialized(t: AnalyticsListener.EventTime, name: String, initializedTimestampMs: Long, initializationDurationMs: Long) {
            Log.i(TAG, "audio decoder $name")
        }
    }

    // ---- Activity hooks (called from each shell's MainActivity) ----

    private fun pipParams(): PictureInPictureParams? {
        if (Build.VERSION.SDK_INT < 26) return null
        val r = videoSize.toFloat().coerceIn(0.42f, 2.39f)
        val b = PictureInPictureParams.Builder().setAspectRatio(if (r == videoSize.toFloat()) videoSize else Rational((r * 1000).toInt(), 1000))
        // Android 12+: the system enters PiP itself on the Home gesture while playing.
        if (Build.VERSION.SDK_INT >= 31) b.setAutoEnterEnabled(player?.isPlaying == true && hasVideo)
        return b.build()
    }

    private fun updatePip() {
        val act = activity ?: return
        if (Build.VERSION.SDK_INT >= 26) pipParams()?.let { act.setPictureInPictureParams(it) }
    }

    /** Leaving the app (Home) while video plays: picture in picture (pre-12 path; 12+ auto-enters). */
    fun onUserLeaveHint(act: Activity) {
        if (Build.VERSION.SDK_INT in 26..30 && player?.isPlaying == true && hasVideo) {
            act.enterPictureInPictureMode(pipParams()!!)
        }
    }

    /** In PiP only the video shows: the WebView (the controls) hides. */
    fun onPipChanged(inPip: Boolean) {
        Log.i(TAG, "pip $inPip")
        webView?.visibility = if (inPip) android.view.View.INVISIBLE else android.view.View.VISIBLE
    }

    /** System Back: the page's history first (overlays and the player push entries), else to the background. */
    fun onBack(act: Activity) {
        val wv = webView
        if (wv != null && wv.canGoBack()) {
            Log.i(TAG, "back: history.back from ${wv.url}")
            wv.goBack()
        } else {
            Log.i(TAG, "back: first page (${wv?.url}), moveTaskToBack")
            act.moveTaskToBack(true)
        }
    }
}
