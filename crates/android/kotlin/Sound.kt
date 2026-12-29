package `is`.spjalla.app

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log

/** Where a call's sound goes. Other sound stops meanwhile. */
object Sound {
    private const val LOUD = "loud"
    private const val EAR = "ear"
    private const val WORN = "worn"

    private val main = Handler(Looper.getMainLooper())

    /** While there is a call. */
    private var audio: AudioManager? = null
    /** Nobody else has the phone's sound. While it is false, the call neither plays nor records. */
    private var hasFocus = false
    /** What somebody chose, until something else is connected. */
    private var chosen: String? = null

    private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT)
        .setAudioAttributes(
            AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                .build()
        )
        // During a phone call, say, we get it when that is over.
        .setAcceptsDelayedFocusGain(true)
        .setOnAudioFocusChangeListener(::focusChanged, main)
        .build()

    private val watch = object : AudioDeviceCallback() {
        // Called with all there are when it begins, too.
        override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) {
            if (added.any { it.isSink && way(it.type) == WORN }) changed {
                chosen = null
                retry()
            }
        }

        override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = changed {}
    }

    /** Only newer phones say when the sound really goes another way. */
    private var heard: Any? = null

    /** Android's older way to a headset without a wire. It takes a moment, and it may fail. */
    private enum class Wireless { OFF, COMING, ON, FAILED }

    private var wireless = Wireless.OFF

    private val wirelessHeard = object : BroadcastReceiver() {
        override fun onReceive(context: Context, news: Intent) {
            // What was before we asked for anything.
            if (isInitialStickyBroadcast) return
            val state = news.getIntExtra(AudioManager.EXTRA_SCO_AUDIO_STATE, -1)
            val before = news.getIntExtra(AudioManager.EXTRA_SCO_AUDIO_PREVIOUS_STATE, -1)
            wirelessIs(state, before)
        }
    }

    private val wirelessLate = Runnable {
        if (synchronized(this) { wireless == Wireless.COMING }) changed(::wirelessFailed)
    }

    /** Whether the call's sound may be heard yet is for [isOurs] to say. */
    @Synchronized
    fun begin(activity: Activity) {
        if (audio != null) {
            back()
            return
        }
        val audio = activity.getSystemService(AudioManager::class.java)
        this.audio = audio
        hasFocus = false
        chosen = null
        wireless = Wireless.OFF
        audio.registerAudioDeviceCallback(watch, main)
        if (Build.VERSION.SDK_INT >= 31) {
            val listener = AudioManager.OnCommunicationDeviceChangedListener { moved() }
            audio.addOnCommunicationDeviceChangedListener(activity.mainExecutor, listener)
            heard = listener
        } else {
            val news = IntentFilter(AudioManager.ACTION_SCO_AUDIO_STATE_UPDATED)
            activity.applicationContext.registerReceiver(wirelessHeard, news, null, main)
        }
        back()
        main.post { moved() }
    }

    @Synchronized
    fun end(activity: Activity) {
        val audio = audio ?: return
        this.audio = null
        audio.unregisterAudioDeviceCallback(watch)
        if (Build.VERSION.SDK_INT >= 31) {
            (heard as? AudioManager.OnCommunicationDeviceChangedListener)
                ?.let(audio::removeOnCommunicationDeviceChangedListener)
            audio.clearCommunicationDevice()
        } else @Suppress("DEPRECATION") {
            activity.applicationContext.unregisterReceiver(wirelessHeard)
            audio.isSpeakerphoneOn = false
            hangUpWireless(audio)
        }
        audio.mode = AudioManager.MODE_NORMAL
        audio.abandonAudioFocusRequest(focus)
        hasFocus = false
    }

    /**
     * Has the phone's sound for the call, if it can: when the call begins, and when the app is on
     * the screen again, as an app that took it for good does not give it back. False without a call.
     */
    @Synchronized
    fun back(): Boolean {
        val audio = audio ?: return false
        // Android records nothing for an app that nobody has seen since its call began, and newer
        // ones do not give it the sound either.
        if (!hasFocus && Phone.inFront) {
            hasFocus = audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
            if (hasFocus) {
                retry()
                route()
            }
        }
        turned()
        return true
    }

    /** Whether the call may play and record now. */
    @JvmStatic
    @Synchronized
    fun isOurs() = audio != null && hasFocus

    /** The ways there are, the one that is used first. */
    @JvmStatic
    @Synchronized
    fun ways(): Array<String> {
        val audio = audio ?: return emptyArray()
        val now = if (Build.VERSION.SDK_INT >= 31) {
            audio.communicationDevice?.let { way(it.type) }
        } else {
            @Suppress("DEPRECATION")
            when {
                audio.isSpeakerphoneOn -> LOUD
                wireless == Wireless.ON || hasWired(audio) -> WORN
                else -> EAR
            }
        }
        return there(audio).sortedBy { it != now }.toTypedArray()
    }

    @JvmStatic
    fun choose(way: String) = changed {
        chosen = way
        retry()
    }

    /** In crates/call/src/android.rs: [ways] says something else now. */
    @JvmStatic
    private external fun moved()

    /** There as well: [isOurs] may say something else now. */
    @JvmStatic
    private external fun turned()

    private fun focusChanged(change: Int) {
        // A notice makes a sound, for which nobody has to be silent.
        if (change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK) return
        val gained = change == AudioManager.AUDIOFOCUS_GAIN
        synchronized(this) {
            val audio = audio ?: return
            Log.i(Phone.TAG, "the phone's sound is ${if (gained) "ours" else "somebody else's"}")
            hasFocus = gained
            if (gained) retry() else hangUpWireless(audio)
        }
        turned()
        // Whoever had it left it the way it was for them.
        if (gained) changed {}
    }

    private fun wirelessIs(state: Int, before: Int) = when (state) {
        AudioManager.SCO_AUDIO_STATE_CONNECTED -> changed {
            if (wireless == Wireless.COMING) wireless = Wireless.ON
            main.removeCallbacks(wirelessLate)
        }
        AudioManager.SCO_AUDIO_STATE_DISCONNECTED, AudioManager.SCO_AUDIO_STATE_ERROR -> changed {
            // While it is coming, a late word about the one before it says nothing.
            val late = before == AudioManager.SCO_AUDIO_STATE_CONNECTED
            if (wireless == Wireless.ON || wireless == Wireless.COMING && !late) wirelessFailed()
        }
        else -> {}
    }

    /** The sound goes another way then, until somebody chooses this one or connects it again. */
    private fun wirelessFailed() {
        Log.w(Phone.TAG, "the headset without a wire does not work")
        audio?.let(::hangUpWireless)
        wireless = Wireless.FAILED
    }

    private fun retry() {
        if (wireless == Wireless.FAILED) wireless = Wireless.OFF
    }

    @Suppress("DEPRECATION")
    private fun callWireless(audio: AudioManager) {
        if (wireless != Wireless.OFF) return
        wireless = Wireless.COMING
        main.postDelayed(wirelessLate, 8_000)
        audio.startBluetoothSco()
    }

    @Suppress("DEPRECATION")
    private fun hangUpWireless(audio: AudioManager) {
        if (wireless != Wireless.COMING && wireless != Wireless.ON) return
        wireless = Wireless.OFF
        main.removeCallbacks(wirelessLate)
        audio.stopBluetoothSco()
    }

    private fun changed(how: () -> Unit) {
        synchronized(this) {
            how()
            route()
        }
        moved()
    }

    private fun way(type: Int): String? = when (type) {
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> LOUD
        AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> EAR
        AudioDeviceInfo.TYPE_WIRED_HEADSET,
        AudioDeviceInfo.TYPE_WIRED_HEADPHONES,
        AudioDeviceInfo.TYPE_USB_HEADSET,
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO,
        AudioDeviceInfo.TYPE_BLE_HEADSET,
        AudioDeviceInfo.TYPE_HEARING_AID -> WORN
        else -> null
    }

    /** What is worn first: whoever put something in their ears wants to hear it there. */
    private fun there(audio: AudioManager): List<String> {
        val all = if (Build.VERSION.SDK_INT >= 31) audio.availableCommunicationDevices
        else outputs(audio).toList()
        val ways = all.mapNotNull { way(it.type) }.toSet()
        return listOf(WORN, LOUD, EAR).filter { it in ways }
    }

    private fun route() {
        val audio = audio ?: return
        // Whoever has the sound now has it go their way.
        if (!hasFocus) return
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        val there = there(audio).filter {
            it != WORN || wireless != Wireless.FAILED || hasWired(audio)
        }
        // Whoever wanted it in their ears does not want all the room to hear it instead.
        val quiet = EAR.takeIf { wireless == Wireless.FAILED && it in there }
        val best = chosen.takeIf { it in there } ?: quiet ?: there.firstOrNull() ?: return
        if (Build.VERSION.SDK_INT >= 31) {
            val all = audio.availableCommunicationDevices
            // As above: where it is now may be the loudspeaker.
            for (way in if (best == WORN) listOf(WORN, EAR) else listOf(best)) {
                val device = all.find { way(it.type) == way } ?: continue
                if (audio.setCommunicationDevice(device)) break
                Log.w(Phone.TAG, "the sound does not go to: $way")
            }
        } else @Suppress("DEPRECATION") {
            audio.isSpeakerphoneOn = best == LOUD
            val isThere = outputs(audio).any { it.type == AudioDeviceInfo.TYPE_BLUETOOTH_SCO }
            if (best == WORN && isThere) callWireless(audio) else hangUpWireless(audio)
        }
    }

    private fun outputs(audio: AudioManager) = audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS)

    private fun hasWired(audio: AudioManager) = outputs(audio)
        .any { way(it.type) == WORN && it.type != AudioDeviceInfo.TYPE_BLUETOOTH_SCO }
}
