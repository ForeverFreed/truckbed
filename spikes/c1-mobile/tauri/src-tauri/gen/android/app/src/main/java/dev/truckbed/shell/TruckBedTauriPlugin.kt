package dev.truckbed.shell

import android.app.Activity
import android.webkit.WebView
import androidx.media3.common.util.UnstableApi
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin
import org.json.JSONObject

/** C1 spike: Tauri's side of the bridge. JS calls `invoke("plugin:truckbed|call", {method, args})`. */
@UnstableApi
@TauriPlugin
class TruckBedTauriPlugin(private val activity: Activity) : Plugin(activity) {
    override fun load(webView: WebView) {
        TruckBedMedia.attach(activity, webView)
    }

    @Command
    fun call(invoke: Invoke) {
        val a = JSONObject(invoke.getRawArgs())
        TruckBedMedia.call(a.getString("method"), a.optJSONObject("args") ?: JSONObject())
        invoke.resolve()
    }
}
