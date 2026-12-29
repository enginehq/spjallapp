package app.spjall

import android.Manifest
import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import android.view.WindowManager
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/** What the Rust side asks of the phone, in crates/call/src/android.rs. From threads of its own. */
object Phone {
    const val TAG = "Spjallapp"
    private const val FIRST = 0x5370
    private const val LAST = 0x5FFF

    @Volatile var activity: Activity? = null
    @Volatile var inFront = false
        private set

    /** The app is on the screen from now on, or not. */
    fun front(on: Boolean) {
        inFront = on
        Camera.front(on)
        // A call that could not have the phone's sound or its service before tries again.
        if (on && Sound.back()) activity?.let(::serve)
    }

    fun allows(context: Context, permission: String) =
        context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** Whether the user has allowed it. They are not asked. */
    @JvmStatic
    fun may(permission: String) = activity?.let { allows(it, permission) } ?: false

    /** Opens the app's own page in the phone's settings. */
    @JvmStatic
    fun settings() {
        val activity = activity ?: return
        val page = Uri.fromParts("package", activity.packageName, null)
        activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, page))
    }

    private class Question(val permission: String, val code: Int) {
        val answer = CompletableFuture<Unit>()
    }

    /**
     * What Android asks the user now, until they answer, also when nobody waits for that any more.
     * Android shows one question at a time, and refuses the next unseen.
     */
    private var open: Question? = null
    private var number = FIRST

    /**
     * Whether the user allows it. Asks if they have not said yet, and waits for the answer, but not
     * for ever: whoever answers later than that is not asked again.
     */
    @JvmStatic
    fun ask(permission: String): Boolean {
        val until = System.nanoTime() + TimeUnit.SECONDS.toNanos(60)
        while (true) {
            val activity = activity ?: return false
            if (allows(activity, permission)) return true
            val question = question(activity, permission)
            try {
                question.answer.get(until - System.nanoTime(), TimeUnit.NANOSECONDS)
            } catch (e: Exception) {
                Log.w(TAG, "$permission: no answer yet: $e")
                return allows(activity, permission)
            }
            // Another one was open, and now it is this one's turn.
            if (question.permission == permission) return allows(activity, permission)
        }
    }

    /** The one that is open, or this one, which is shown then. */
    @Synchronized
    private fun question(activity: Activity, permission: String): Question {
        open?.let { return it }
        // Each has a number of its own: a late answer is not taken for the answer to the next.
        val question = Question(permission, number)
        number = if (number == LAST) FIRST else number + 1
        open = question
        activity.runOnUiThread { activity.requestPermissions(arrayOf(permission), question.code) }
        return question
    }

    @Synchronized
    fun answered(code: Int) {
        val question = open?.takeIf { it.code == code } ?: return
        open = null
        question.answer.complete(Unit)
    }

    /**
     * Before a call's sound begins, and after it has ended: other sound stops, there is no echo, it
     * goes on behind other apps, and the screen stays on. Says what is wrong, if anything is. Also
     * for a call that is on, when the microphone has been allowed. Whether there can be sound yet is
     * for [Sound.isOurs] to say.
     */
    @JvmStatic
    fun call(on: Boolean): String? {
        val activity = activity ?: return if (on) "the app is not open" else null
        if (on) {
            Sound.begin(activity)
            // Android starts nothing that uses the microphone for an app that nobody sees: then
            // `front` does it. Asked after `begin`, so that one of the two always does.
            if (inFront) serve(activity)
        } else {
            activity.stopService(Intent(activity, CallService::class.java))
            Sound.end(activity)
        }
        stayAwake(activity, on)
        return null
    }

    /** Without it the call still works, for as long as the app is on the screen. */
    private fun serve(activity: Activity) {
        try {
            activity.startService(Intent(activity, CallService::class.java))
        } catch (e: Exception) {
            Log.w(TAG, "the call would end when another app is opened: $e")
        }
    }

    private fun stayAwake(activity: Activity, on: Boolean) = activity.runOnUiThread {
        val awake = WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
        if (on) activity.window.addFlags(awake) else activity.window.clearFlags(awake)
    }
}

/** While it runs, Android leaves the app and its microphone alone. It does nothing itself. */
class CallService : Service() {
    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
        val notices = getSystemService(NotificationManager::class.java)
        notices.createNotificationChannel(
            NotificationChannel("call", getString(R.string.calls), NotificationManager.IMPORTANCE_LOW)
        )
        val back = PendingIntent.getActivity(
            this, 0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val notice = Notification.Builder(this, "call")
            .setSmallIcon(R.drawable.in_a_call)
            .setContentTitle(getString(R.string.in_a_call))
            .setContentIntent(back)
            .setOngoing(true)
            .setCategory(Notification.CATEGORY_CALL)
            .build()
        // Whoever did not allow the microphone still hears the others.
        val speaks = Phone.allows(this, Manifest.permission.RECORD_AUDIO)
        try {
            if (Build.VERSION.SDK_INT >= 30) {
                startForeground(
                    1, notice,
                    if (speaks) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                    else ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
                )
            } else {
                startForeground(1, notice)
            }
            // Android 15 may only now let us have the phone's sound.
            Sound.back()
        } catch (e: Exception) {
            Log.w(Phone.TAG, "the call would end when another app is opened: $e")
            stopSelf()
        }
        return START_NOT_STICKY
    }
}
