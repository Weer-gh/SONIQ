package studio.pureblack.playback.nativeengine

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.os.Build

/**
 * Service-owned. Call all methods on the main looper. Opening an already permitted
 * device never asks for permission. Only a user gesture may call [request].
 * The native attach callback must duplicate fd synchronously, before returning.
 */
class UsbHostController(
    context: Context,
    private val onAttach: (fd: Int, deviceId: Int, name: String) -> Boolean,
    private val onDetach: (deviceId: Int) -> Unit,
    private val onIssue: (reason: String) -> Unit
) : AutoCloseable {
    private val app = context.applicationContext
    private val manager = app.getSystemService(UsbManager::class.java)
    private val permission = app.packageName + ".SONIQ_USB_PERMISSION"
    private var listening = false
    private var pending: Int? = null
    private var pendingIntent: PendingIntent? = null
    private var current: Int? = null
    private var connection: UsbDeviceConnection? = null

    private fun permitted(device: UsbDevice): Boolean =
        try { manager?.hasPermission(device) == true } catch (_: RuntimeException) { false }

    private fun devices(): List<UsbDevice> = try { manager?.deviceList?.values.orEmpty()
        .filter { device ->
            (0 until device.interfaceCount).any { i ->
                val intf = device.getInterface(i)
                intf.interfaceClass == UsbConstants.USB_CLASS_AUDIO && intf.interfaceSubclass == 2 &&
                    (0 until intf.endpointCount).any { j ->
                        val ep = intf.getEndpoint(j)
                        ep.direction == UsbConstants.USB_DIR_OUT && ep.type == UsbConstants.USB_ENDPOINT_XFER_ISOC
                    }
            }
        }.sortedBy { it.deviceId }
    } catch (_: RuntimeException) { emptyList() }

    // Reconcile against UsbManager, not an untrusted intent extra. This also handles
    // immutable permission PendingIntents on versions that omit the result extras.
    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (!listening) return
            val detected = devices()
            if (current != null && detected.none { it.deviceId == current }) disconnect()
            if (pending != null && detected.none { it.deviceId == pending }) clearPending()
            if (intent.action == permission) {
                val id = pending ?: return
                clearPending()
                val dev = detected.firstOrNull { it.deviceId == id } ?: return
                if (permitted(dev)) attach(dev) else onIssue("UsbPermissionMissing")
            } else if (current == null) {
                detected.firstOrNull { permitted(it) }?.let(::attach)
            }
        }
    }

    fun start() {
        if (listening) return
        val filter = IntentFilter().apply {
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
            addAction(permission)
        }
        if (Build.VERSION.SDK_INT >= 33) app.registerReceiver(receiver, filter, Context.RECEIVER_NOT_EXPORTED)
        else @Suppress("DEPRECATION") app.registerReceiver(receiver, filter)
        listening = true
        devices().firstOrNull { permitted(it) }?.let(::attach)
    }

    fun request() {
        if (!listening) start()
        if (current != null || pending != null) return
        val m = manager ?: return onIssue("UsbDeviceMissing")
        val dev = devices().firstOrNull() ?: return onIssue("UsbDeviceMissing")
        if (permitted(dev)) return attach(dev)
        val token = PendingIntent.getBroadcast(app, dev.deviceId, Intent(permission).setPackage(app.packageName),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_CANCEL_CURRENT)
        pending = dev.deviceId
        pendingIntent = token
        try { m.requestPermission(dev, token) } catch (_: RuntimeException) {
            clearPending(); onIssue("UsbPermissionMissing")
        }
    }

    private fun attach(dev: UsbDevice) {
        if (current != null) return
        val opened = try { manager?.openDevice(dev) } catch (_: RuntimeException) { null }
        if (opened == null) return onIssue("UsbOpenFailed")
        var accepted = false
        try {
            accepted = onAttach(opened.fileDescriptor, dev.deviceId, dev.productName ?: "USB Audio")
            if (accepted) { connection = opened; current = dev.deviceId }
            else onIssue("UsbDescriptorUnsupported")
        } catch (_: RuntimeException) {
            onIssue("UsbOpenFailed")
        } finally { if (!accepted) opened.close() }
    }

    private fun clearPending() { pendingIntent?.cancel(); pendingIntent = null; pending = null }
    private fun disconnect() {
        val id = current
        current = null
        try { if (id != null) onDetach(id) } finally { connection?.close(); connection = null }
    }
    override fun close() {
        if (listening) { app.unregisterReceiver(receiver); listening = false }
        clearPending(); disconnect()
    }
}
