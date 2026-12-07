package truckbed.shell

import android.app.Activity
import android.content.pm.ActivityInfo
import android.os.Build
import android.view.WindowManager
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/**
 * The window's edges: where the page and the video sit, and full screen.
 *
 * The window always reaches the screen's edges. Outside full screen the page and the video
 * are padded clear of the system bars and the camera cutout, so the page needs no insets of
 * its own. In full screen (`ShellBridge.fullscreen`) the bars hide and nothing is padded: the
 * video fills the whole screen, under the cutout too, and the page hears what its controls
 * must keep clear of through [onPageInsets] (`ShellBridge.safeArea`).
 */
class Screen(private val activity: Activity) {
    var fullscreen = false
        private set

    /** The insets (in pixels) the page must keep clear of by itself: none outside full screen. */
    var onPageInsets: ((Insets) -> Unit)? = null
    private var pageInsets = Insets.NONE

    /** Takes over the window's insets. Called once, when the activity is created. */
    fun install() {
        val window = activity.window
        WindowCompat.setDecorFitsSystemWindows(window, false)
        ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { view, insets ->
            val edges = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            // The keyboard takes the bottom edge while it shows.
            val keyboard = if (insets.isVisible(WindowInsetsCompat.Type.ime())) insets.getInsets(WindowInsetsCompat.Type.ime()).bottom else null
            if (fullscreen) {
                view.setPadding(0, 0, 0, keyboard ?: 0)
                report(if (keyboard == null) edges else Insets.of(edges.left, edges.top, edges.right, 0))
            } else {
                view.setPadding(edges.left, edges.top, edges.right, keyboard ?: edges.bottom)
                report(Insets.NONE)
            }
            // The padding (or the page) has dealt with them: the WebView gets none, so its own
            // safe-area values stay at zero.
            WindowInsetsCompat.Builder(insets)
                .setInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout(), Insets.NONE)
                .build()
        }
    }

    private fun report(insets: Insets) {
        if (insets == pageInsets) return
        pageInsets = insets
        onPageInsets?.invoke(insets)
    }

    /**
     * Enters or leaves full screen. The system bars hide (a swipe from an edge shows them for a
     * moment), and with [landscape] (the video is wider than tall) the screen turns sideways.
     */
    fun setFullscreen(on: Boolean, landscape: Boolean) {
        if (on == fullscreen) return
        fullscreen = on
        val window = activity.window
        // Before Android 15 a window stays out of the cutout unless it asks.
        if (Build.VERSION.SDK_INT in 28..34) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    if (on) WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                    else WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
            }
        }
        applyBars()
        activity.requestedOrientation = when {
            !on -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            landscape -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            else -> activity.requestedOrientation
        }
        window.decorView.requestApplyInsets()
    }

    /** The window has focus again: the system may have brought the bars back meanwhile (a dialog, another app). */
    fun onWindowFocus() {
        if (fullscreen) applyBars()
    }

    private fun applyBars() {
        val window = activity.window
        val bars = WindowCompat.getInsetsController(window, window.decorView)
        if (fullscreen) {
            bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            bars.hide(WindowInsetsCompat.Type.systemBars())
        } else {
            bars.show(WindowInsetsCompat.Type.systemBars())
        }
    }
}
