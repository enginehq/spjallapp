package `is`.spjalla.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.graphics.ImageFormat
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics as Has
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.util.Range
import android.util.Size
import android.view.Surface
import java.nio.ByteBuffer

/**
 * The phone's cameras, one at a time. Whether one is wanted, whether the app is on the screen, and
 * what is open: only the camera's own thread knows and changes any of it, one thing after the other.
 */
object Camera {
    /** What Rust asked for, under a number of its own. */
    private class Wanted(
        val number: Long,
        val activity: Activity,
        val manager: CameraManager,
        val id: String,
        val size: Size,
        val rates: Range<Int>?,
        /** How the camera lies in the phone, and which way it looks. */
        val lies: Int,
        val back: Boolean,
    )

    private val handler = Handler(HandlerThread("spjalla camera").also { it.start() }.looper)

    // Of that thread. Android lets nobody film from behind another app, so a camera that is wanted
    // is closed meanwhile.
    private var wanted: Wanted? = null
    private var inFront = false
    private var run: Run? = null

    fun front(on: Boolean) {
        handler.post {
            inFront = on
            settle()
        }
    }

    /** "front" and "back", as far as they are there. */
    @JvmStatic
    fun all(): Array<String> {
        val manager = Phone.activity?.getSystemService(CameraManager::class.java)
        return listOf("front", "back").filter { manager != null && find(manager, it) != null }
            .toTypedArray()
    }

    /** Says what is wrong, if that can be known at once. The rest comes with [ended]. */
    @JvmStatic
    fun start(number: Long, which: String): String? {
        val new = try {
            want(number, which) ?: return "there is no camera"
        } catch (e: Exception) {
            return e.message ?: e.toString()
        }
        handler.post {
            wanted = new
            settle()
        }
        return null
    }

    @JvmStatic
    fun stop(number: Long) {
        handler.post {
            if (wanted?.number == number) wanted = null
            settle()
        }
    }

    /** Makes what is open be what should be. The next one waits until the last one is closed. */
    private fun settle() {
        val should = wanted.takeIf { inFront }
        val now = run
        if (now != null) {
            if (now.of !== should) now.close()
        } else if (should != null) {
            val new = Run(should)
            run = new
            new.open()
        }
    }

    /** From when a camera is opened until it is closed again. */
    private class Run(val of: Wanted) : CameraDevice.StateCallback() {
        private val reader =
            ImageReader.newInstance(of.size.width, of.size.height, ImageFormat.YUV_420_888, 3)
        private var device: CameraDevice? = null
        private var over = false

        // Asked for in Rust, and looked at once more below: it can be taken back.
        @SuppressLint("MissingPermission")
        fun open() {
            reader.setOnImageAvailableListener({ send() }, handler)
            try {
                check(Phone.allows(of.activity, Manifest.permission.CAMERA)) {
                    "the camera is not allowed"
                }
                of.manager.openCamera(of.id, this, handler)
            } catch (e: Exception) {
                over = true
                gone()
                failed(e.toString())
            }
        }

        /** One that is still being opened is closed as soon as it is open. */
        fun close() {
            over = true
            device?.close()
        }

        private fun gone() {
            reader.close()
            if (run === this) run = null
        }

        private fun failed(why: String) {
            Log.w(Phone.TAG, "the camera: $why")
            // What went wrong behind another app is tried again when somebody is back.
            if (inFront && wanted === of) {
                wanted = null
                ended(of.number, why)
            }
            settle()
        }

        override fun onOpened(camera: CameraDevice) {
            device = camera
            if (over) return camera.close()
            try {
                val request = camera.createCaptureRequest(CameraDevice.TEMPLATE_RECORD)
                request.addTarget(reader.surface)
                of.rates?.let { request.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, it) }
                @Suppress("DEPRECATION")
                camera.createCaptureSession(listOf(reader.surface), Session(request), handler)
            } catch (e: Exception) {
                failed(e.toString())
            }
        }

        private inner class Session(val request: CaptureRequest.Builder) :
            CameraCaptureSession.StateCallback() {
            override fun onConfigured(session: CameraCaptureSession) {
                if (over) return
                try {
                    session.setRepeatingRequest(request.build(), null, handler)
                } catch (e: Exception) {
                    failed(e.toString())
                }
            }

            override fun onConfigureFailed(session: CameraCaptureSession) {
                if (!over) failed("it cannot be used now")
            }
        }

        // Another app took it. That is often the one that somebody just went to: this one hears of
        // its leaving a little later.
        override fun onDisconnected(camera: CameraDevice) {
            device = camera
            handler.postDelayed({
                if (!over) {
                    close()
                    failed("another app uses it")
                }
            }, 1000)
            if (over) camera.close()
        }

        override fun onError(camera: CameraDevice, error: Int) {
            device = camera
            val before = over
            close()
            if (!before) failed("error $error")
        }

        override fun onClosed(camera: CameraDevice) {
            gone()
            settle()
        }

        private fun send() {
            if (over) return
            try {
                val image = reader.acquireLatestImage() ?: return
                image.use {
                    val (y, u, v) = it.planes
                    picture(
                        of.number,
                        y.buffer, y.rowStride, u.buffer, v.buffer, u.rowStride, u.pixelStride,
                        it.width, it.height, turn(),
                    )
                }
            } catch (e: IllegalStateException) {
                Log.w(Phone.TAG, "a picture of the camera: $e")
            }
        }

        /** By how much a picture must be turned, clockwise, to stand upright. */
        private fun turn(): Int {
            @Suppress("DEPRECATION")
            val held = when (of.activity.windowManager.defaultDisplay.rotation) {
                Surface.ROTATION_90 -> 90
                Surface.ROTATION_180 -> 180
                Surface.ROTATION_270 -> 270
                else -> 0
            }
            return (of.lies + (if (of.back) 360 - held else held)) % 360
        }
    }

    private fun find(manager: CameraManager, which: String): String? {
        val looks = if (which == "back") Has.LENS_FACING_BACK else Has.LENS_FACING_FRONT
        return manager.cameraIdList.find {
            manager.getCameraCharacteristics(it)[Has.LENS_FACING] == looks
        }
    }

    private fun want(number: Long, which: String): Wanted? {
        val activity = Phone.activity ?: return null
        val manager = activity.getSystemService(CameraManager::class.java)
        val id = find(manager, which) ?: return null
        val has = manager.getCameraCharacteristics(id)
        val sizes = has[Has.SCALER_STREAM_CONFIGURATION_MAP]
            ?.getOutputSizes(ImageFormat.YUV_420_888).orEmpty()
        // Not every phone encodes more than this in time.
        val fine = sizes.filter { it.width <= 1280 && it.height <= 1280 }
        val size = fine.filter { it.width * 9 == it.height * 16 }.maxByOrNull { it.width }
            ?: fine.maxByOrNull { it.width * it.height }
            ?: return null
        // Down to 15 a second where it is dark: fewer are brighter.
        val rates = has[Has.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES].orEmpty()
            .filter { it.upper == 30 && it.lower >= 15 }
            .minByOrNull { it.lower }
        val lies = has[Has.SENSOR_ORIENTATION] ?: 0
        return Wanted(number, activity, manager, id, size, rates, lies, which == "back")
    }

    /** In crates/call/src/android.rs. The buffers are only good until it returns. */
    @JvmStatic
    private external fun picture(
        number: Long,
        y: ByteBuffer, yStride: Int,
        u: ByteBuffer, v: ByteBuffer, uvStride: Int, uvStep: Int,
        width: Int, height: Int, turn: Int,
    )

    /** There too: no more pictures come. */
    @JvmStatic
    private external fun ended(number: Long, why: String)
}
