package truckbed.shell

import android.app.Activity
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.text.TextUtils
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.Button
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.coordinatorlayout.widget.CoordinatorLayout
import androidx.core.view.AccessibilityDelegateCompat
import androidx.core.view.ViewCompat
import androidx.core.view.accessibility.AccessibilityNodeInfoCompat

/**
 * The phone tab bar (`ShellBridge.tabBar`), drawn by the app below the page instead of inside
 * it: it stays where it is whatever the page does, and a tap answers with Android's own ripple
 * and a haptic tick. The page says which tabs there are and which is current ([set]) and does
 * the navigating when one is tapped ([onSelect]); the bar looks like the web UI's own.
 *
 * [Screen] places it ([place]): above the page, down to the screen's bottom edge, and out of
 * the way of the keyboard.
 */
class TabBar(private val activity: Activity, private val web: WebView, private val onSelect: (id: String) -> Unit) {
    /** `icon` is one of the names in `ShellTab` (apps/ui/src/platform/bridge.ts). */
    data class Tab(val id: String, val label: String, val icon: String)

    /** The page asked for the bar. */
    var wanted = false
        private set

    private var tabs = emptyList<Tab>()
    private var current: String? = null

    private val bar = LinearLayout(activity).apply {
        orientation = LinearLayout.HORIZONTAL
        setBackgroundColor(activity.getColor(R.color.surface))
        visibility = View.GONE
        // Touches between the tabs stop here, not on the page behind.
        isClickable = true
    }

    /** Accent for the current tab, secondary text for the others. */
    private val tint = ColorStateList(
        arrayOf(intArrayOf(android.R.attr.state_selected), intArrayOf()),
        intArrayOf(activity.getColor(R.color.accent_text), activity.getColor(R.color.text_secondary)),
    )

    init {
        val params = CoordinatorLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT)
        params.gravity = Gravity.BOTTOM
        (web.parent as CoordinatorLayout).addView(bar, params)
    }

    /** The tabs to show with [current] marked, or no bar at all with `tabs` null. */
    fun set(tabs: List<Tab>?, current: String?) {
        wanted = tabs != null
        if (tabs != null && tabs != this.tabs) {
            this.tabs = tabs
            build()
        }
        this.current = current
        mark()
        // [Screen] decides whether it shows, and hands the bottom edge over.
        ViewCompat.requestApplyInsets(activity.window.decorView)
    }

    /**
     * Shows or hides the bar. Shown, it covers the system's bottom inset itself ([bottomInset]
     * pixels, under its tabs) and the page ends above it.
     */
    fun place(visible: Boolean, bottomInset: Int) {
        bar.visibility = if (visible) View.VISIBLE else View.GONE
        bar.setPadding(0, 0, 0, bottomInset)
        val params = web.layoutParams as ViewGroup.MarginLayoutParams
        val margin = if (visible) dp(HEIGHT_DP) + bottomInset else 0
        if (params.bottomMargin != margin) {
            params.bottomMargin = margin
            web.layoutParams = params
        }
    }

    private fun build() {
        bar.removeAllViews()
        for (tab in tabs) {
            val item = LinearLayout(activity).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER
                background = RippleDrawable(ColorStateList.valueOf(activity.getColor(R.color.press)), null, ColorDrawable(Color.WHITE))
                isClickable = true
                isFocusable = true
                contentDescription = tab.label
                setOnClickListener {
                    it.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
                    // Marked at once; the page confirms (or corrects) with its next `set`.
                    current = tab.id
                    mark()
                    onSelect(tab.id)
                }
            }
            // To a screen reader a tab is a button that says when it is the selected one.
            ViewCompat.setAccessibilityDelegate(item, object : AccessibilityDelegateCompat() {
                override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfoCompat) {
                    super.onInitializeAccessibilityNodeInfo(host, info)
                    info.className = Button::class.java.name
                }
            })
            item.addView(
                ImageView(activity).apply {
                    setImageResource(ICONS[tab.icon] ?: R.drawable.ic_tab_other)
                    imageTintList = tint
                    isDuplicateParentStateEnabled = true
                },
                LinearLayout.LayoutParams(dp(ICON_DP), dp(ICON_DP)),
            )
            item.addView(
                TextView(activity).apply {
                    text = tab.label
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, LABEL_SP)
                    setTextColor(tint)
                    typeface = if (Build.VERSION.SDK_INT >= 28) Typeface.create(Typeface.DEFAULT, 600, false) else Typeface.DEFAULT_BOLD
                    maxLines = 1
                    ellipsize = TextUtils.TruncateAt.END
                    includeFontPadding = false
                    isDuplicateParentStateEnabled = true
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                },
                LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { topMargin = dp(GAP_DP) },
            )
            bar.addView(item, LinearLayout.LayoutParams(0, dp(HEIGHT_DP), 1f))
        }
    }

    private fun mark() {
        tabs.forEachIndexed { i, tab -> bar.getChildAt(i)?.isSelected = tab.id == current }
    }

    private fun dp(value: Int) = (value * activity.resources.displayMetrics.density + 0.5f).toInt()

    private companion object {
        /** The web UI's tab bar (`--tabbar-h`, `--icon-lg`, `--space-1`, `--text-micro` in tokens.css). */
        const val HEIGHT_DP = 64
        const val ICON_DP = 24
        const val GAP_DP = 4
        const val LABEL_SP = 11f

        val ICONS = mapOf(
            "home" to R.drawable.ic_tab_home,
            "search" to R.drawable.ic_tab_search,
            "libraries" to R.drawable.ic_tab_libraries,
            "profile" to R.drawable.ic_tab_profile,
        )
    }
}
