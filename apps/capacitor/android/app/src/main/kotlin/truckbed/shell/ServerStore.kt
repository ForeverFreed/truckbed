package truckbed.shell

import android.content.Context
import android.net.Uri

/**
 * The server the shell opens, kept across launches. While the viewer is switching servers the
 * remembered one stays stored (the picker offers the way back) but isn't opened.
 */
object ServerStore {
    private const val PREFS = "truckbed"
    private const val SERVER = "server"
    private const val PICKING = "picking"
    private const val UNREACHABLE = "unreachable"

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** The last server chosen, or null before the first one. */
    fun remembered(context: Context): String? = prefs(context).getString(SERVER, null)

    /** The server whose UI to open, or null when the picker should show. */
    fun active(context: Context): String? =
        if (prefs(context).getBoolean(PICKING, false)) null else remembered(context)

    fun choose(context: Context, url: String) {
        prefs(context).edit().putString(SERVER, url).putBoolean(PICKING, false).putBoolean(UNREACHABLE, false).commit()
    }

    /** The next launch shows the picker; with [unreachable], because the remembered server didn't answer. */
    fun pick(context: Context, unreachable: Boolean = false) {
        prefs(context).edit().putBoolean(PICKING, true).putBoolean(UNREACHABLE, unreachable).commit()
    }

    /** Whether the picker is showing because the server didn't answer. Said once: reading it clears it. */
    fun takeUnreachable(context: Context): Boolean {
        val unreachable = prefs(context).getBoolean(UNREACHABLE, false)
        if (unreachable) prefs(context).edit().putBoolean(UNREACHABLE, false).apply()
        return unreachable
    }
}

/** A server URL as the shell stores it (scheme, host, port, path; no trailing slash), or null if it isn't http(s). */
fun normalizeServerUrl(url: String): String? {
    val uri = Uri.parse(url.trim())
    val scheme = uri.scheme?.lowercase()
    val host = uri.host?.lowercase()
    if ((scheme != "http" && scheme != "https") || host.isNullOrEmpty() || uri.userInfo != null) return null
    return originOf(uri)!! + (uri.path ?: "").trimEnd('/')
}

/** `scheme://host[:port]` of an http(s) URL, as origin rules and comparisons need it; null for anything else. */
fun originOf(uri: Uri): String? {
    val scheme = uri.scheme?.lowercase()
    val host = uri.host?.lowercase()
    if ((scheme != "http" && scheme != "https") || host.isNullOrEmpty()) return null
    val defaultPort = if (scheme == "https") 443 else 80
    // An IPv6 host comes without its brackets.
    val authority = if (host.contains(':')) "[$host]" else host
    return if (uri.port == -1 || uri.port == defaultPort) "$scheme://$authority" else "$scheme://$authority:${uri.port}"
}
