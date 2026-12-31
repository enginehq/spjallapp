package app.spjall

import android.app.Activity
import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Person
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.Icon
import android.media.AudioAttributes
import android.media.RingtoneManager
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/**
 * A call that comes while nobody looks at the app: the phone rings as for any other, with its own
 * sound, also when it is locked. crates/app/src/android.rs says when, and is told what they press.
 */
object Ringing {
    private const val CHANNEL = "ringing"
    private const val CHAT = "chat"
    private const val EVENT = "event"
    private const val NAME = "name"
    private const val WORDS = "words"
    const val ANSWER = "app.spjall.ANSWER"
    const val DECLINE = "app.spjall.DECLINE"

    /** The screens that show a call now. */
    private var screen: RingingActivity? = null

    private fun notices(context: Context) = context.getSystemService(NotificationManager::class.java)

    private fun channel(context: Context) {
        val sound = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_NOTIFICATION_RINGTONE)
            .setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION)
            .build()
        val name = context.getString(R.string.ringing)
        val channel = NotificationChannel(CHANNEL, name, NotificationManager.IMPORTANCE_HIGH)
        channel.setSound(RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE), sound)
        channel.enableVibration(true)
        channel.vibrationPattern = longArrayOf(0, 900, 900)
        channel.lockscreenVisibility = Notification.VISIBILITY_PUBLIC
        notices(context).createNotificationChannel(channel)
    }

    @JvmStatic
    fun show(context: Context, chat: String, event: String, name: String, words: String) {
        channel(context)
        fun about(intent: Intent) = intent.putExtra(CHAT, chat).putExtra(EVENT, event)
            .putExtra(NAME, name).putExtra(WORDS, words)
        // Each call has its own: another one with the same number would replace it.
        val number = chat.hashCode()
        val how = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val answer = PendingIntent.getActivity(
            context, number, about(Intent(context, MainActivity::class.java).setAction(ANSWER)), how
        )
        val decline = PendingIntent.getBroadcast(
            context, number, about(Intent(context, Declines::class.java).setAction(DECLINE)), how
        )
        val full = about(Intent(context, RingingActivity::class.java))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_USER_ACTION)
        val screen = PendingIntent.getActivity(context, number, full, how)
        val notice = Notification.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.in_a_call)
            .setContentTitle(name)
            .setContentText(words)
            .setContentIntent(screen)
            .setFullScreenIntent(screen, true)
            .setCategory(Notification.CATEGORY_CALL)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setOngoing(true)
            // Should we be gone before the call is.
            .setTimeoutAfter(90_000)
        if (Build.VERSION.SDK_INT >= 31) {
            val who = Person.Builder().setName(name).setImportant(true).build()
            notice.style = Notification.CallStyle.forIncomingCall(who, decline, answer)
        } else {
            fun action(icon: Int, words: Int, what: PendingIntent) = Notification.Action.Builder(
                Icon.createWithResource(context, icon), context.getString(words), what
            ).build()
            notice.addAction(action(R.drawable.hang_up, R.string.decline, decline))
            notice.addAction(action(R.drawable.phone, R.string.answer, answer))
        }
        val made = notice.build()
        // Until somebody does something about it.
        made.flags = made.flags or Notification.FLAG_INSISTENT
        try {
            notices(context).notify(chat, 3, made)
        } catch (e: Exception) {
            Log.w(Phone.TAG, "a call rings, but nobody hears it: $e")
        }
    }

    @JvmStatic
    fun over(context: Context, chat: String) {
        notices(context).cancel(chat, 3)
        screen?.let { it.runOnUiThread { it.over(chat) } }
    }

    /** What was pressed, if this is from there. To be told once the Rust side is there. */
    fun pressed(context: Context, intent: Intent?) {
        val yes = when (intent?.action) {
            ANSWER -> true
            DECLINE -> false
            else -> return
        }
        val chat = intent.getStringExtra(CHAT) ?: return
        val event = intent.getStringExtra(EVENT) ?: return
        // A second look at the same intent, after the screen was turned say, is no second press.
        intent.action = null
        over(context, chat)
        answer(chat, event, yes)
    }

    /** In crates/android/src/lib.rs. */
    @JvmStatic private external fun answer(chat: String, event: String, yes: Boolean)

    class Declines : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = pressed(context, intent)
    }

    /** The whole screen, for a phone that is locked or not in use. It shows nothing of the chats. */
    class RingingActivity : Activity() {
        private var chat: String? = null

        override fun onCreate(savedInstanceState: Bundle?) {
            super.onCreate(savedInstanceState)
            if (Build.VERSION.SDK_INT >= 27) {
                setShowWhenLocked(true)
                setTurnScreenOn(true)
            } else {
                @Suppress("DEPRECATION")
                window.addFlags(
                    WindowManager.LayoutParams.FLAG_SHOW_WHEN_LOCKED
                        or WindowManager.LayoutParams.FLAG_TURN_SCREEN_ON
                )
            }
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            screen = this
            draw(intent)
        }

        override fun onNewIntent(intent: Intent) {
            super.onNewIntent(intent)
            setIntent(intent)
            draw(intent)
        }

        override fun onStart() {
            super.onStart()
            // It was over before this was there.
            val rings = notices(this).activeNotifications.any { it.tag == chat && it.id == 3 }
            if (!rings) finish()
        }

        override fun onDestroy() {
            if (screen === this) screen = null
            super.onDestroy()
        }

        fun over(chat: String) {
            if (chat == this.chat) finish()
        }

        private fun size(dp: Int) = (dp * resources.displayMetrics.density).toInt()

        private fun line(words: String?, size: Float, color: Int) = TextView(this).apply {
            text = words
            setTextColor(color)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, size)
            gravity = Gravity.CENTER
            maxLines = 3
        }

        /** A round button with its word under it. */
        private fun button(words: Int, icon: Int, color: Int, press: () -> Unit): View {
            val round = ImageView(this).apply {
                setImageResource(icon)
                setPadding(size(20), size(20), size(20), size(20))
                background = GradientDrawable().apply {
                    shape = GradientDrawable.OVAL
                    setColor(color)
                }
            }
            val all = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER_HORIZONTAL
                addView(round, LinearLayout.LayoutParams(size(72), size(72)))
                val under = LinearLayout.LayoutParams(-2, -2).apply { topMargin = size(10) }
                val word = line(getString(words), 15f, Color.WHITE)
                // The button has it already.
                word.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                addView(word, under)
                contentDescription = getString(words)
                isClickable = true
                isFocusable = true
            }
            all.setOnClickListener { press() }
            return all
        }

        private fun draw(intent: Intent) {
            chat = intent.getStringExtra(CHAT)
            val all = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                gravity = Gravity.CENTER_HORIZONTAL
                setBackgroundColor(0xFF16181C.toInt())
                setPadding(size(24), size(120), size(24), size(72))
            }
            all.addView(line(intent.getStringExtra(NAME), 32f, Color.WHITE))
            val under = LinearLayout.LayoutParams(-1, -2).apply { topMargin = size(8) }
            all.addView(line(intent.getStringExtra(WORDS), 17f, 0xFFB4BAC4.toInt()), under)
            all.addView(View(this), LinearLayout.LayoutParams(-1, 0, 1f))
            val both = LinearLayout(this)
            val half = LinearLayout.LayoutParams(0, -2, 1f)
            val red = 0xFFD93A3A.toInt()
            val green = 0xFF1F7A45.toInt()
            both.addView(button(R.string.decline, R.drawable.hang_up, red) { press(DECLINE) }, half)
            both.addView(button(R.string.answer, R.drawable.phone, green) { press(ANSWER) }, half)
            all.addView(both, LinearLayout.LayoutParams(-1, -2))
            setContentView(all)
        }

        private fun press(what: String) {
            val said = Intent(intent).setAction(what)
            if (what == DECLINE) {
                pressed(this, said)
                return finish()
            }
            // The chats are behind the phone's lock.
            val open = {
                startActivity(said.setClass(this, MainActivity::class.java))
                finish()
            }
            val keyguard = getSystemService(KeyguardManager::class.java)
            if (!keyguard.isKeyguardLocked) return open()
            keyguard.requestDismissKeyguard(this, object : KeyguardManager.KeyguardDismissCallback() {
                override fun onDismissSucceeded() = open()
                override fun onDismissError() = open()
            })
        }
    }
}
