package truckbed.shell

import android.content.Intent
import android.graphics.Color
import android.net.Uri
import android.util.Log
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.getcapacitor.BridgeWebViewClient
import com.getcapacitor.JSObject
import com.getcapacitor.Plugin
import com.getcapacitor.PluginCall
import com.getcapacitor.PluginMethod
import com.getcapacitor.WebViewListener
import com.getcapacitor.annotation.CapacitorPlugin
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL
import javax.net.ssl.SSLException
import kotlin.concurrent.thread
import org.json.JSONObject

/**
 * The page's way into native code, as the Capacitor plugin `TruckBedShell`.
 *
 * For pages of the chosen server it injects assets/shell.js at document start, which builds
 * `window.truckbedShell` (apps/ui/src/platform/bridge.ts) on top of these methods. The bundled
 * server picker (www/) uses [probe], [connect] and [server].
 */
@CapacitorPlugin(name = "TruckBedShell")
class ShellPlugin : Plugin() {
    override fun load() {
        val server = ServerStore.active(context) ?: return
        val origin = originOf(Uri.parse(server)) ?: return
        val web = bridge.webView
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            // Without it nothing can run before the UI's own scripts; the UI then plays in the page.
            Log.w(TAG, "this WebView can't run a script at document start: no native player")
            return
        }
        PlayerHost.attach(activity, web, Color.parseColor(MainActivity.PAGE_BACKGROUND)) { message ->
            notifyListeners("player", message)
        }
        val init = JSObject().put("name", SHELL_NAME).put("capabilities", Capabilities.read(context))
        val shell = context.assets.open("shell.js").bufferedReader().use { it.readText() }
        // Only the chosen server's pages get the bridge, never a page it links or redirects to.
        WebViewCompat.addDocumentStartJavaScript(web, "window.__truckbedInit=$init;\n$shell", setOf(origin))
        // The server's page itself didn't load (the server is off, or this device is on another
        // network): back to the picker, which says so and offers to try again. Requests the page
        // makes later are the UI's own business.
        bridge.webViewClient = object : BridgeWebViewClient(bridge) {
            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                super.onReceivedError(view, request, error)
                if (request.isForMainFrame) unreachable()
            }

            override fun onReceivedHttpError(view: WebView, request: WebResourceRequest, response: WebResourceResponse) {
                super.onReceivedHttpError(view, request, response)
                if (request.isForMainFrame) unreachable()
            }
        }
        bridge.addWebViewListener(object : WebViewListener() {
            // A page that loads anew (a reload, the error page) has no player screen open.
            override fun onPageStarted(webView: WebView) {
                PlayerHost.stop()
                screen.setPlayerOpen(false)
                screen.tabBar?.set(null, null)
            }
        })
        // `ShellBridge.tabBar`: the page hears a tap as the `tab` event.
        screen.tabBar = TabBar(activity, web) { id -> notifyListeners("tab", JSObject().put("id", id)) }
        // Full screen belongs to the player screen: on a phone held sideways it starts with it.
        PlayerHost.onActive = { active -> screen.setPlayerOpen(active) }
        // `ShellBridge.fullscreen`'s state. Kept for a page that isn't listening yet.
        screen.onFullscreen = { on -> notifyListeners("fullscreen", JSObject().put("on", on), true) }
        // `ShellBridge.safeArea`, in CSS pixels. Kept for a page that isn't listening yet.
        val density = context.resources.displayMetrics.density
        screen.onPageInsets = { insets ->
            val edges = JSObject()
                .put("top", insets.top / density)
                .put("right", insets.right / density)
                .put("bottom", insets.bottom / density)
                .put("left", insets.left / density)
            notifyListeners("safeArea", edges, true)
        }
    }

    private val screen: Screen
        get() = (activity as MainActivity).screen

    /** A call from the page's `Player`: `{ method, args }`. */
    @PluginMethod
    fun player(call: PluginCall) {
        val method = call.getString("method") ?: return call.reject("method is missing")
        PlayerHost.call(method, call.getObject("args", JSObject())!!)
        call.resolve()
    }

    /** `ShellBridge.pipHint`. */
    @PluginMethod
    fun pipHint(call: PluginCall) {
        val eligible = call.getBoolean("eligible", false) == true
        activity.runOnUiThread { PlayerHost.setPipEligible(eligible) }
        call.resolve()
    }

    /** `ShellBridge.fullscreen.toggle`: see [Screen.toggleFullscreen]. The state comes back as the `fullscreen` event. */
    @PluginMethod
    fun toggleFullscreen(call: PluginCall) {
        activity.runOnUiThread { screen.toggleFullscreen(PlayerHost.landscapeVideo) }
        call.resolve()
    }

    /** `ShellBridge.tabBar.set`: `{ tabs: [{ id, label, icon }], current }`, or `{ tabs: null }` for no bar. */
    @PluginMethod
    fun tabBar(call: PluginCall) {
        val tabs = call.getArray("tabs", null)?.let { list ->
            (0 until list.length()).map { list.getJSONObject(it) }.map { TabBar.Tab(it.getString("id"), it.getString("label"), it.optString("icon")) }
        }
        val current = call.getString("current")
        activity.runOnUiThread { screen.tabBar?.set(tabs, current) }
        call.resolve()
    }

    /** `ShellBridge.changeServer`: back to the picker, which still offers the current server. */
    @PluginMethod
    fun changeServer(call: PluginCall) {
        call.resolve()
        ServerStore.pick(context)
        restart()
    }

    private fun unreachable() {
        ServerStore.pick(context, unreachable = true)
        restart()
    }

    /** The picker asks which server is remembered, and whether it's here because that one didn't answer. */
    @PluginMethod
    fun server(call: PluginCall) {
        call.resolve(
            JSObject()
                .put("url", ServerStore.remembered(context) ?: JSONObject.NULL)
                .put("unreachable", ServerStore.takeUnreachable(context)),
        )
    }

    /**
     * The picker asks whether a TruckBed server answers at `url`, by reading the server's public
     * `GET /api/v1/system/info`. Resolves with `{ ok: true, name, version }`, or `{ ok: false,
     * reason }` where `reason` is `unreachable`, `tls`, `not-truckbed`, or `moved` with the
     * redirect's target in `to`.
     */
    @PluginMethod
    fun probe(call: PluginCall) {
        val url = call.getString("url")?.let(::normalizeServerUrl) ?: return call.reject("url is not a server address")
        // Off Capacitor's plugin thread: a server that doesn't answer would hold up every other call.
        thread(name = "truckbed-probe") { call.resolve(probe(url)) }
    }

    private fun probe(url: String): JSObject {
        fun failed(reason: String) = JSObject().put("ok", false).put("reason", reason)
        return try {
            val connection = URL("$url/api/v1/system/info").openConnection() as HttpURLConnection
            connection.connectTimeout = PROBE_TIMEOUT_MS
            connection.readTimeout = PROBE_TIMEOUT_MS
            connection.instanceFollowRedirects = false
            connection.setRequestProperty("Accept", "application/json")
            try {
                when (val status = connection.responseCode) {
                    200 -> {
                        val info = JSONObject(connection.inputStream.bufferedReader().use { it.readText() })
                        if (!info.has("apiVersion")) failed("not-truckbed")
                        else JSObject().put("ok", true).put("name", info.optString("name")).put("version", info.optString("version"))
                    }
                    // A redirect (often http to https): the picker asks again at the address it leads to.
                    in 300..399 -> {
                        val target = connection.getHeaderField("Location")
                            ?.let { URL(URL(url), it).toString().substringBefore("/api/v1/system/info") }
                            ?.let(::normalizeServerUrl)
                        if (target == null || target == url) failed("not-truckbed") else failed("moved").put("to", target)
                    }
                    else -> {
                        Log.i(TAG, "probe $url: HTTP $status")
                        failed("not-truckbed")
                    }
                }
            } finally {
                connection.disconnect()
            }
        } catch (e: SSLException) {
            Log.i(TAG, "probe $url: $e")
            failed("tls")
        } catch (e: IOException) {
            Log.i(TAG, "probe $url: $e")
            failed("unreachable")
        } catch (e: org.json.JSONException) {
            failed("not-truckbed")
        }
    }

    /** The picker's Connect: remember the server and reopen the shell with its UI. */
    @PluginMethod
    fun connect(call: PluginCall) {
        val url = call.getString("url")?.let(::normalizeServerUrl) ?: return call.reject("url is not a server address")
        call.resolve()
        ServerStore.choose(context, url)
        restart()
    }

    /**
     * Starts the activity afresh. Capacitor fixes the app's origin (the server, or the bundled
     * picker) when the activity is created, so a different server means a new activity.
     */
    private fun restart() {
        activity.runOnUiThread {
            activity.startActivity(Intent.makeRestartActivityTask(activity.componentName))
        }
    }

    private companion object {
        const val TAG = "TruckBedShell"

        /** `ShellBridge.name`: shows in the UI's playback info. */
        const val SHELL_NAME = "android"
        const val PROBE_TIMEOUT_MS = 4000
    }
}
