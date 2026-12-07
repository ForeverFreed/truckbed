package truckbed.shell

import android.content.res.Configuration
import android.os.Bundle
import android.view.View
import androidx.activity.OnBackPressedCallback
import com.getcapacitor.BridgeActivity
import com.getcapacitor.CapConfig
import org.json.JSONObject

/**
 * The shell's one screen: a WebView showing the chosen server's own UI, or the bundled server
 * picker while there is none (docs/decisions.md, "TV and mobile apps load the UI from the
 * server"). [ShellPlugin] gives the page its native bridge.
 */
class MainActivity : BridgeActivity() {
    /** The window's insets, full screen and the screen's turning. Made at first use: it reads the activity's resources. */
    val screen by lazy { Screen(this) }

    override fun onCreate(savedInstanceState: Bundle?) {
        registerPlugin(ShellPlugin::class.java)
        // With a server, Capacitor treats that server as the app's own origin; without one it
        // serves the picker from the bundled pages.
        config = CapConfig.Builder(this)
            .setServerUrl(ServerStore.active(this))
            .setBackgroundColor(PAGE_BACKGROUND)
            .setAppendedUserAgentString("TruckBedAndroid/${BuildConfig.VERSION_NAME}")
            .setWebContentsDebuggingEnabled(BuildConfig.DEBUG)
            // Capacitor's own log has a line for every player event, several a second.
            .setLoggingEnabled(false)
            // The UI is dark in any system theme, so the system bars' icons are always the light
            // ones. The window's insets are [Screen]'s, not Capacitor's.
            .setPluginsConfiguration(JSONObject().put("SystemBars", JSONObject().put("style", "DARK").put("insetsHandling", "disable")))
            .create()
        super.onCreate(savedInstanceState)
        screen.install()
        // Pulled past its end, a WebView stretches everything it shows, fixed bars included.
        bridge.webView.overScrollMode = View.OVER_SCROLL_NEVER

        // Back walks the page's history (the UI's overlays and its player are history entries);
        // on the first page it puts the app in the background instead of closing it.
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val web = bridge?.webView
                if (web != null && web.canGoBack()) web.goBack() else moveTaskToBack(true)
            }
        })
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        screen.onConfigurationChanged(newConfig)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) screen.onWindowFocus()
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        PlayerHost.onUserLeaveHint(this)
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        PlayerHost.onPipChanged(isInPictureInPictureMode)
        // Back from the small window: full screen follows how the phone is held again.
        if (!isInPictureInPictureMode) screen.onConfigurationChanged(newConfig)
    }

    override fun onDestroy() {
        PlayerHost.detach(this)
        super.onDestroy()
    }

    companion object {
        /** The UI's page colour (`--bg` in apps/ui/src/styles/tokens.css), shown until a page has drawn. */
        const val PAGE_BACKGROUND = "#0E0F11"
    }
}
