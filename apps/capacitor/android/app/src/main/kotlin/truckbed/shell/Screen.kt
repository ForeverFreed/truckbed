package truckbed.shell

import android.app.Activity
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.os.Build
import android.provider.Settings
import android.view.OrientationEventListener
import android.view.WindowManager
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

/**
 * The window's edges: where the page and the video sit, full screen, and which way the screen
 * is turned while the player is open.
 *
 * The window always reaches the screen's edges. Outside full screen the page and the video
 * are padded clear of the system bars and the camera cutout, so the page needs no insets of
 * its own. In full screen (`ShellBridge.fullscreen`) the bars hide and nothing is padded: the
 * video fills the whole screen, under the cutout too, and the page hears what its controls
 * must keep clear of through [onPageInsets] (`ShellBridge.safeArea`). The app's [tabBar]
 * takes the bottom edge while it shows.
 *
 * On a phone, full screen follows the way the phone is held while the player is open:
 * sideways is always full screen, and the full screen button turns the screen instead (see
 * [toggleFullscreen]). A tablet's button switches full screen where the tablet is.
 */
class Screen(private val activity: Activity) {
    var fullscreen = false
        private set

    /** The insets (in pixels) the page must keep clear of by itself: none outside full screen. */
    var onPageInsets: ((Insets) -> Unit)? = null

    /** The app's tab bar, placed here with the other edges. */
    var tabBar: TabBar? = null

    /** Full screen began or ended, by the button or by turning the phone. */
    var onFullscreen: ((Boolean) -> Unit)? = null

    private var pageInsets = Insets.NONE
    private var playerOpen = false

    /** Full screen picked with the button where it doesn't turn the screen (a tablet, an upright video). */
    private var picked = false
    private var landscape = activity.resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE

    /** The way the button turned the screen (an `ActivityInfo.SCREEN_ORIENTATION_*`), until the phone is held that way. */
    private var turned: Int? = null

    private val phone: Boolean
        get() = activity.resources.configuration.smallestScreenWidthDp < TABLET_MIN_WIDTH_DP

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
                tabBar?.place(visible = false, bottomInset = 0)
                report(if (keyboard == null) edges else Insets.of(edges.left, edges.top, edges.right, 0))
            } else {
                // The tab bar reaches the screen's bottom edge itself, and goes while the keyboard shows.
                val bar = tabBar?.wanted == true && keyboard == null
                view.setPadding(edges.left, edges.top, edges.right, if (bar) 0 else keyboard ?: edges.bottom)
                tabBar?.place(visible = bar, bottomInset = edges.bottom)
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

    /** The player screen opened or closed. Closing ends full screen and gives the screen's turning back to the system. */
    fun setPlayerOpen(open: Boolean) {
        if (open == playerOpen) return
        playerOpen = open
        if (!open) {
            picked = false
            turn(null)
        }
        update()
    }

    /**
     * The full screen button. On a phone it turns the screen: held upright, a video wider than
     * tall ([landscapeVideo]) goes sideways and so full screen; sideways, it goes back upright.
     * Elsewhere (a tablet, or an upright video on an upright phone) it switches full screen in place.
     */
    fun toggleFullscreen(landscapeVideo: Boolean) {
        if (!playerOpen) return
        when {
            phone && landscape -> {
                picked = false
                // With the system's auto-rotate off, the system's own choice is upright already.
                turn(if (autoRotate()) ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT else null)
            }
            phone && landscapeVideo && !fullscreen -> turn(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE)
            else -> picked = !picked
        }
        update()
    }

    /** The screen turned (or changed size). */
    fun onConfigurationChanged(config: Configuration) {
        landscape = config.orientation == Configuration.ORIENTATION_LANDSCAPE
        update()
    }

    /** The window has focus again: the system may have brought the bars back meanwhile (a dialog, another app). */
    fun onWindowFocus() {
        if (fullscreen) applyBars()
    }

    private fun update() {
        // Picture in picture is its own small window: its shape says nothing about how the phone is held.
        if (activity.isInPictureInPictureMode) return
        val wanted = playerOpen && (picked || (phone && landscape))
        if (wanted == fullscreen) return
        fullscreen = wanted
        val window = activity.window
        // Before Android 15 a window stays out of the cutout unless it asks.
        if (Build.VERSION.SDK_INT in 28..34) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    if (wanted) WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
                    else WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_DEFAULT
            }
        }
        applyBars()
        window.decorView.requestApplyInsets()
        onFullscreen?.invoke(wanted)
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

    // ---- Turning the screen ----

    private fun autoRotate() =
        Settings.System.getInt(activity.contentResolver, Settings.System.ACCELEROMETER_ROTATION, 0) == 1

    /**
     * Holds the screen [orientation] (null: the system decides again). The hold ends by itself
     * once the phone is held that way, so turning the phone works again afterwards; with the
     * system's auto-rotate off it stays, since the system would turn the screen straight back.
     */
    private fun turn(orientation: Int?) {
        turned = orientation
        activity.requestedOrientation = orientation ?: ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        if (orientation != null && autoRotate() && held.canDetectOrientation()) held.enable() else held.disable()
    }

    /** How the phone is held, from its sensors, while the button's turn is in force. */
    private val held = object : OrientationEventListener(activity) {
        override fun onOrientationChanged(degrees: Int) {
            if (degrees == ORIENTATION_UNKNOWN) return
            val sideways = degrees in 60..120 || degrees in 240..300
            val upright = degrees <= 30 || degrees >= 330
            val reached = when (turned) {
                ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE -> sideways
                ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT -> upright
                else -> true
            }
            if (reached) turn(null)
        }
    }

    private companion object {
        /** Android's own line between phones and tablets (the smallest side, in dp). */
        const val TABLET_MIN_WIDTH_DP = 600
    }
}
