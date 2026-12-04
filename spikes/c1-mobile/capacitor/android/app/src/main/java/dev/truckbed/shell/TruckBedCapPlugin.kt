package dev.truckbed.shell

import android.annotation.SuppressLint
import android.util.Log
import androidx.media3.common.util.UnstableApi
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.annotation.CapacitorPlugin
import org.json.JSONObject

/**
 * C1 spike: Capacitor's side of the bridge. JS calls `Capacitor.Plugins.TruckBedShell.call({method, args})`.
 * Capacitor has no app-level "initialization script" API, so shell.js is injected here, natively.
 */
@UnstableApi
@CapacitorPlugin(name = "TruckBedShell")
class TruckBedCapPlugin : Plugin() {
    @SuppressLint("RequiresFeature")
    override fun load() {
        val wv = bridge.webView
        TruckBedMedia.attach(activity, wv)
        val js = activity.assets.open("truckbed/shell.js").bufferedReader().readText()
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(wv, "window.__truckbedShellName='capacitor-android';\n$js", setOf("*"))
            Log.i(TruckBedMedia.TAG, "shell.js injected at document start; Capacitor origins ${bridge.allowedOriginRules}")
        }
    }

    @PluginMethod
    fun call(call: PluginCall) {
        val d = call.data
        TruckBedMedia.call(d.getString("method")!!, d.optJSONObject("args") ?: JSONObject())
        call.resolve()
    }

    /** The picker's Connect: remember the server and restart the bridge with it as server.url. */
    @PluginMethod
    fun connect(call: PluginCall) {
        val url = call.getString("url")!!.trimEnd('/')
        activity.getSharedPreferences("truckbed", 0).edit().putString("server", url).commit()
        Log.i(TruckBedMedia.TAG, "connect $url: recreating the activity with server.url")
        call.resolve()
        activity.runOnUiThread { activity.recreate() }
    }
}
