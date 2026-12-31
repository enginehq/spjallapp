package app.spjall

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ContentProvider
import android.content.ContentValues
import android.content.Intent
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.util.Log
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID
import java.util.concurrent.CompletableFuture

/** Photos and videos from the phone's own camera, for a chat: crates/app/src/android.rs asks. */
object Taking {
    const val CODE = 0x5F01

    private class One(val file: File) {
        /** Nobody can guess it, and it is good for this one only. */
        val name = UUID.randomUUID().toString()
        val done = CompletableFuture<Boolean>()
    }

    @Volatile private var one: One? = null

    /** The file that the camera writes to, if this is its name. */
    fun file(name: String?) = one?.takeIf { it.name == name }?.file

    /** Opens the camera and waits until it is closed. Whether there is something at `path` then. */
    @JvmStatic
    fun take(film: Boolean, path: String): Boolean {
        val activity = Phone.activity ?: return false
        // Android refuses the other camera to an app that has one itself and may not use it.
        if (!Phone.ask(Manifest.permission.CAMERA)) return false
        val taken = One(File(path))
        // One that was left open is over: there is only one camera.
        one?.done?.complete(false)
        one = taken
        val to = Uri.parse("content://${activity.packageName}.taken/${taken.name}")
        val action =
            if (film) MediaStore.ACTION_VIDEO_CAPTURE else MediaStore.ACTION_IMAGE_CAPTURE
        val camera = Intent(action)
            .putExtra(MediaStore.EXTRA_OUTPUT, to)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
        camera.clipData = ClipData.newRawUri(null, to)
        activity.runOnUiThread {
            try {
                activity.startActivityForResult(camera, CODE)
            } catch (e: Exception) {
                Log.w(Phone.TAG, "the camera does not open: $e")
                taken.done.complete(false)
            }
        }
        val there = taken.done.get() && taken.file.length() > 0
        if (one === taken) one = null
        activity.revokeUriPermission(
            to, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        )
        return there
    }

    fun closed(result: Int) {
        one?.done?.complete(result == Activity.RESULT_OK)
    }
}

/** Lets the phone's camera write into the one file that we wait for, and into no other. */
class TakenProvider : ContentProvider() {
    override fun onCreate() = true

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val file = Taking.file(uri.lastPathSegment) ?: throw FileNotFoundException()
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.parseMode(mode))
    }

    override fun getType(uri: Uri) = null

    override fun query(
        uri: Uri, columns: Array<out String>?, where: String?, with: Array<out String>?, by: String?
    ) = null

    override fun insert(uri: Uri, values: ContentValues?) = null

    override fun delete(uri: Uri, where: String?, with: Array<out String>?) = 0

    override fun update(uri: Uri, values: ContentValues?, where: String?, with: Array<out String>?) = 0
}
