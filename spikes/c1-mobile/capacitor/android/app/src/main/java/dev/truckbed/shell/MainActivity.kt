package dev.truckbed.shell

import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.media3.common.util.UnstableApi
import com.getcapacitor.BridgeActivity
import com.getcapacitor.CapConfig

@UnstableApi
class MainActivity : BridgeActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        registerPlugin(TruckBedCapPlugin::class.java)
        // A remembered server becomes server.url, so Capacitor injects its bridge for that origin.
        getSharedPreferences("truckbed", 0).getString("server", null)?.let { url ->
            config = CapConfig.Builder(this)
                .setServerUrl(url)
                .setAllowNavigation(arrayOf(Uri.parse(url).host!!))
                .setAllowMixedContent(true)
                .setWebContentsDebuggingEnabled(true)
                .setLoggingEnabled(true)
                .create()
        }
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        TruckBedMedia.onUserLeaveHint(this)
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        TruckBedMedia.onPipChanged(isInPictureInPictureMode)
    }
}
