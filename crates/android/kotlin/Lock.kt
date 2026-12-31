package app.spjall

import android.os.Build

/** While the app has a lock, Android's switcher between apps shows nothing of the chats. */
object Lock {
    /** Whether this Android can do that alone. Older ones hide the app from every picture. */
    @JvmStatic
    fun hide(on: Boolean): Boolean {
        if (Build.VERSION.SDK_INT < 33) return false
        val activity = Phone.activity ?: return true
        activity.runOnUiThread { activity.setRecentsScreenshotEnabled(!on) }
        return true
    }
}
