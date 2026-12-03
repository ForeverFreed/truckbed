package dev.nitrate.c1.tauri

import android.content.res.Configuration
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.media3.common.util.UnstableApi
import dev.nitrate.shell.NitrateMedia

@UnstableApi
class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }

  override fun onUserLeaveHint() {
    super.onUserLeaveHint()
    NitrateMedia.onUserLeaveHint(this)
  }

  override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
    super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
    NitrateMedia.onPipChanged(isInPictureInPictureMode)
  }
}
