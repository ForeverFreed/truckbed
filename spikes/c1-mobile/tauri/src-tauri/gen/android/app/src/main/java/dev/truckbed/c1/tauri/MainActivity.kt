package dev.truckbed.c1.tauri

import android.content.res.Configuration
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.media3.common.util.UnstableApi
import dev.truckbed.shell.TruckBedMedia

@UnstableApi
class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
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
