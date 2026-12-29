package `is`.spjalla.app

import android.content.pm.ApplicationInfo
import android.os.Bundle
import android.system.Os
import dev.rune.RuneActivity
import kotlin.system.exitProcess

/** The app's only screen: Rune draws all of it. */
class MainActivity : RuneActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        Phone.activity = this
        // How tests say what a computer is told on the command line. An app from a store has no ear
        // for it.
        if (applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0) {
            intent.getStringArrayExtra("args")?.let {
                Os.setenv("SPJALLA_ARGS", it.joinToString("\n"), true)
            }
        }
        super.onCreate(savedInstanceState)
    }

    override fun onStart() {
        super.onStart()
        Phone.front(true)
    }

    override fun onStop() {
        Phone.front(false)
        super.onStop()
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isChangingConfigurations) return
        Phone.activity = null
        // The Rust side is started once in a process, and what it has open is of this one. The
        // others in a call are told first. That keeps this thread waiting for a few seconds at the
        // most, so that nobody opens the app again in a process that is about to end.
        bye()
        exitProcess(0)
    }

    override fun onRequestPermissionsResult(code: Int, asked: Array<out String>, answers: IntArray) {
        super.onRequestPermissionsResult(code, asked, answers)
        Phone.answered(code)
    }

    /** Leaves the call and closes the chats: in crates/android/src/lib.rs. */
    private external fun bye()
}
