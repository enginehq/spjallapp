package app.spjall

import android.content.Intent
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
                Os.setenv("SPJALLAPP_ARGS", it.joinToString("\n"), true)
            }
        }
        // Only one of us can have the chats.
        Waiting.over()
        super.onCreate(savedInstanceState)
        Ringing.pressed(this, intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        Ringing.pressed(this, intent)
    }

    override fun onStart() {
        super.onStart()
        Phone.front(true)
    }

    override fun onResume() {
        super.onResume()
        Newer.goOn(this)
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
        // most, so that nobody opens the app again in a process that is about to end. Android then
        // begins `Waiting` anew, in the next one.
        bye()
        exitProcess(0)
    }

    override fun onRequestPermissionsResult(code: Int, asked: Array<out String>, answers: IntArray) {
        super.onRequestPermissionsResult(code, asked, answers)
        Phone.answered(code)
    }

    override fun onActivityResult(code: Int, result: Int, data: Intent?) {
        when {
            code == Taking.CODE -> Taking.closed(result)
            !Waiting.answered(code) -> super.onActivityResult(code, result, data)
        }
    }

    /** Leaves the call and closes the chats: in crates/android/src/lib.rs. */
    private external fun bye()
}
