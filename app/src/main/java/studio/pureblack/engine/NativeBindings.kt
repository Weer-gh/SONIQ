package studio.pureblack.engine

import androidx.annotation.Keep

/** Stable JNI ABI. Native code duplicates both kinds of borrowed file descriptor before returning. */
@Keep
object NativeBindings {
    val loadError: String? by lazy {
        try {
            System.loadLibrary("soniq_engine_android")
            null
        } catch (e: UnsatisfiedLinkError) {
            android.util.Log.e("SoniqEngine", "Cannot load native audio engine", e)
            e.message ?: e.javaClass.simpleName
        } catch (e: SecurityException) {
            android.util.Log.e("SoniqEngine", "Native engine load not allowed", e)
            e.message ?: e.javaClass.simpleName
        }
    }
    val available: Boolean get() = loadError == null
    @JvmStatic external fun nCreate(): Long
    @JvmStatic external fun nDestroy(h: Long)
    @JvmStatic external fun nCommand(h: Long, json: String): String?
    @JvmStatic external fun nLoadFd(h: Long, fd: Int, offset: Long, length: Long, startMs: Long, autoplay: Boolean, next: Boolean): String?
    @JvmStatic external fun nAttachUsb(h: Long, fd: Int, id: Int, name: String): String?
    @JvmStatic external fun nSnapshot(h: Long): String
    @JvmStatic external fun nImportPreset(text: String): String
    @JvmStatic external fun nExportPreset(configJson: String): String
}
