package app.spjall

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit

/**
 * Messages and calls also come while the app is closed. Android leaves a process alone that has a
 * service with a notice, and in it the chats go on without the window: crates/app/src/waiting.rs.
 * Nobody else hears of them that way, as Google would if it were to wake the phone.
 */
class Waiting : Service() {
    companion object {
        private const val NOTICE = 2
        private const val ASK = 0x5F02
        private const val WANTED = "waits"
        /** A connection may have died while the phone slept, and nobody noticed. */
        private val LOOKS = TimeUnit.MINUTES.toMillis(15)

        private fun kept(context: Context) = context.getSharedPreferences("app", Context.MODE_PRIVATE)

        /** Whether it is to wait from now on, also after the phone was turned off and on. */
        @JvmStatic
        fun want(context: Context, on: Boolean) {
            kept(context).edit().putBoolean(WANTED, on).apply()
            if (on) begin(context) else context.stopService(Intent(context, Waiting::class.java))
        }

        fun begin(context: Context) {
            if (!kept(context).getBoolean(WANTED, false)) return
            try {
                context.startForegroundService(Intent(context, Waiting::class.java))
            } catch (e: Exception) {
                Log.w(Phone.TAG, "nothing comes while the app is closed: $e")
            }
        }

        /** Whether Android lets the app use the network while the phone sleeps. */
        @JvmStatic
        fun may(context: Context) = context.getSystemService(PowerManager::class.java)
            .isIgnoringBatteryOptimizations(context.packageName)

        private var asked: CompletableFuture<Unit>? = null

        /** Asks for that, and waits for the answer. */
        @JvmStatic
        fun ask(): Boolean {
            val activity = Phone.activity ?: return false
            if (may(activity)) return true
            val answer = CompletableFuture<Unit>()
            asked = answer
            val page = Uri.fromParts("package", activity.packageName, null)
            activity.runOnUiThread {
                try {
                    activity.startActivityForResult(
                        Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, page), ASK
                    )
                } catch (e: Exception) {
                    Log.w(Phone.TAG, "Android does not ask: $e")
                    answer.complete(Unit)
                }
            }
            try {
                answer.get(60, TimeUnit.SECONDS)
            } catch (e: Exception) {
                Log.w(Phone.TAG, "no answer yet: $e")
            }
            return may(activity)
        }

        fun answered(code: Int) = (code == ASK).also { if (it) asked?.complete(Unit) }

        private val lock = Any()
        private var runs = false
        private var opened = false

        /** The app opens, and has the chats for itself from now on. Before its Rust side starts. */
        fun over() = synchronized(lock) {
            opened = true
            if (runs) stop()
            runs = false
        }

        private fun run(context: Context): Unit = synchronized(lock) {
            if (opened || runs) return@synchronized
            System.loadLibrary("spjallapp_android")
            runs = start(context.applicationContext, context.filesDir.path)
        }

        /** Both in crates/android/src/lib.rs. */
        @JvmStatic private external fun start(context: Context, files: String): Boolean
        @JvmStatic private external fun stop()

        /** The connection may be dead: to be made anew. */
        @JvmStatic private external fun hurry()

        /** The phone may sleep again right after this, so it is kept awake for as long as it takes. */
        fun look(context: Context) {
            if (!runs && !opened) return
            context.getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "spjallapp:look")
                .acquire(TimeUnit.SECONDS.toMillis(15))
            hurry()
        }

        private fun again(context: Context) = PendingIntent.getBroadcast(
            context, 0, Intent(context, Look::class.java), PendingIntent.FLAG_IMMUTABLE
        )

        private fun wake(context: Context, on: Boolean) {
            val alarms = context.getSystemService(AlarmManager::class.java)
            if (!on) return alarms.cancel(again(context))
            alarms.setAndAllowWhileIdle(
                AlarmManager.ELAPSED_REALTIME_WAKEUP,
                SystemClock.elapsedRealtime() + LOOKS,
                again(context),
            )
        }
    }

    /** Every now and then, and it asks to be woken once more. */
    class Look : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (!kept(context).getBoolean(WANTED, false)) return
            wake(context, true)
            look(context)
        }
    }

    /** The phone was turned on, or the app is a newer one now. */
    class Begins : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            when (intent.action) {
                Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> begin(context)
            }
        }
    }

    override fun onBind(intent: Intent?) = null

    private var network: ConnectivityManager.NetworkCallback? = null

    override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
        try {
            if (Build.VERSION.SDK_INT >= 34) {
                startForeground(NOTICE, notice(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            } else {
                startForeground(NOTICE, notice())
            }
        } catch (e: Exception) {
            // Without leave to use the network while the phone sleeps, only an app that somebody
            // looks at may begin this.
            Log.w(Phone.TAG, "nothing comes while the app is closed: $e")
            stopSelf()
            return START_NOT_STICKY
        }
        wake(this, true)
        if (network == null) watch()
        // With the window it goes on by itself.
        if (Phone.activity == null) Thread { run(this) }.start()
        return START_STICKY
    }

    /** Another network: what went over the last one is gone. */
    private fun watch() {
        val watch = object : ConnectivityManager.NetworkCallback() {
            private var last: Network? = null

            override fun onAvailable(now: Network) {
                val new = last != null && last != now
                last = now
                if (new) look(this@Waiting)
            }
        }
        try {
            getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(watch)
            network = watch
        } catch (e: Exception) {
            Log.w(Phone.TAG, "whether the network changes is not known: $e")
        }
    }

    private fun notice(): Notification {
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(
                "waiting", getString(R.string.waiting), NotificationManager.IMPORTANCE_MIN
            ).apply { setShowBadge(false) }
        )
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        return Notification.Builder(this, "waiting")
            .setSmallIcon(R.drawable.in_a_call)
            .setContentTitle(getString(R.string.waiting))
            .setContentIntent(open)
            .setOngoing(true)
            .setVisibility(Notification.VISIBILITY_SECRET)
            .setCategory(Notification.CATEGORY_SERVICE)
            .build()
    }

    override fun onDestroy() {
        network?.let {
            getSystemService(ConnectivityManager::class.java).unregisterNetworkCallback(it)
        }
        if (!kept(this).getBoolean(WANTED, false)) wake(this, false)
        Thread {
            synchronized(lock) {
                if (runs) stop()
                runs = false
            }
        }.start()
        super.onDestroy()
    }
}
