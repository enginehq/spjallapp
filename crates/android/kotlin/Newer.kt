package app.spjall

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.util.Log
import java.io.File

/** Hands Android a new version of the app: crates/app/src/newer.rs has fetched and checked it. */
object Newer {
    /** What waits until they have said in the settings that we may bring new versions. */
    private var waits: File? = null

    @JvmStatic
    fun install(context: Context, path: String) {
        val file = File(path)
        val from = Phone.activity
        // Android would ask it itself, but takes it for a no when they come back.
        if (from != null && !context.packageManager.canRequestPackageInstalls()) {
            synchronized(this) { waits = file }
            val asks = Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES
            from.startActivity(Intent(asks, Uri.parse("package:" + context.packageName)))
            return
        }
        hand(context, file)
    }

    /** They are back in the app. */
    fun goOn(context: Context) {
        val file = synchronized(this) { waits.also { waits = null } } ?: return
        if (!context.packageManager.canRequestPackageInstalls()) {
            file.delete()
            return
        }
        Thread {
            try {
                hand(context.applicationContext, file)
            } catch (e: Exception) {
                Log.w(Phone.TAG, "the new version could not be handed over", e)
            }
        }.start()
    }

    private fun hand(context: Context, file: File) {
        val installer = context.packageManager.packageInstaller
        val how = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL)
        how.setAppPackageName(context.packageName)
        how.setSize(file.length())
        if (Build.VERSION.SDK_INT >= 31) {
            // They have said yes in the app already. The first time Android asks all the same.
            how.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
        }
        val number = installer.createSession(how)
        try {
            installer.openSession(number).use { session ->
                session.openWrite("app", 0, file.length()).use { to ->
                    file.inputStream().use { it.copyTo(to) }
                    session.fsync(to)
                }
                // Android writes into it what came of it.
                val said = PendingIntent.getBroadcast(
                    context, number, Intent(context, Said::class.java),
                    PendingIntent.FLAG_UPDATE_CURRENT
                        or if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0,
                )
                session.commit(said.intentSender)
            }
        } catch (e: Exception) {
            installer.abandonSession(number)
            throw e
        } finally {
            file.delete()
        }
    }

    class Said : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, -1)
            if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                @Suppress("DEPRECATION")
                val asks = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
                val from = Phone.activity
                if (from != null) from.startActivity(asks)
                else context.startActivity(asks.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                return
            }
            if (status != PackageInstaller.STATUS_SUCCESS) {
                val why = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)
                Log.w(Phone.TAG, "Android did not take the new version: $status $why")
            }
        }
    }
}
