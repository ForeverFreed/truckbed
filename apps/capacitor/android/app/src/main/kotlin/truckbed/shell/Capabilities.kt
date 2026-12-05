package truckbed.shell

import android.content.Context
import android.hardware.display.DisplayManager
import android.media.MediaCodecInfo.CodecProfileLevel
import android.media.MediaCodecList
import android.view.Display
import com.getcapacitor.JSArray
import com.getcapacitor.JSObject

/**
 * What Media3 can play on this device, in the shape of the API's `ClientCapabilities`. The
 * page merges it over what the WebView detected (`playbackCapabilities` in assets/shell.js) and
 * sends it with each playback request, so the server only converts what the device can't decode.
 */
object Capabilities {
    private val codecs = mapOf(
        "video/avc" to "h264",
        "video/hevc" to "hevc",
        "video/av01" to "av1",
        "video/x-vnd.on2.vp9" to "vp9",
        "audio/mp4a-latm" to "aac",
        "audio/mpeg" to "mp3",
        "audio/opus" to "opus",
        "audio/flac" to "flac",
        "audio/ac3" to "ac3",
        "audio/eac3" to "eac3",
    )

    fun read(context: Context): JSObject {
        val video = sortedSetOf<String>()
        val audio = sortedSetOf<String>()
        var hevcHdr10 = false
        for (info in MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos) {
            if (info.isEncoder) continue
            for (type in info.supportedTypes) {
                val name = codecs[type.lowercase()] ?: continue
                if (type.startsWith("video/")) video.add(name) else audio.add(name)
                if (name == "hevc") {
                    val profiles = info.getCapabilitiesForType(type).profileLevels
                    if (profiles.any { it.profile == CodecProfileLevel.HEVCProfileMain10HDR10 }) hevcHdr10 = true
                }
            }
        }
        return JSObject()
            .put("containers", JSArray(listOf("mp4", "mkv", "webm")))
            .put("videoCodecs", JSArray(video.toList()))
            .put("audioCodecs", JSArray(audio.toList()))
            .put("hls", true)
            // Media3 starts a new decoder when a stream changes codec.
            .put("codecSwitch", true)
            // HDR only when the screen shows HDR10 and a decoder takes it; otherwise the server tone-maps.
            .put("hdr", hevcHdr10 && displayShowsHdr10(context))
            // Stereo: the server mixes surround down. Surround output is unverified on real devices.
            .put("maxAudioChannels", 2)
            // WebVTT is always available; `ass` and `pgs` would be listed here.
            .put("subtitleFormats", JSArray())
    }

    private fun displayShowsHdr10(context: Context): Boolean {
        val display = context.getSystemService(DisplayManager::class.java)?.getDisplay(Display.DEFAULT_DISPLAY)
        @Suppress("DEPRECATION") // Display.Mode.supportedHdrTypes replaces it from API 34 only.
        val types = display?.hdrCapabilities?.supportedHdrTypes ?: return false
        return types.contains(Display.HdrCapabilities.HDR_TYPE_HDR10)
    }
}
