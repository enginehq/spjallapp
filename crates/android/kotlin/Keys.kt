package app.spjall

import android.content.Context
import dev.rune.RuneCredentials

/** What Rune keeps for the app, for when there is no window yet that Rune could ask by. */
object Keys {
    /** Null when there is nothing. `bound` is what the secret belongs to. */
    @JvmStatic
    fun read(context: Context, name: String, bound: ByteArray): ByteArray? {
        val (said, secret) = RuneCredentials.getOrCreate(context).get(name, bound)
        if (said == "missing") return null
        check(said == "ok") { "$said" }
        return secret as ByteArray
    }
}
