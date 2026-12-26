package com.myldremote.ui.remote

import android.content.res.Resources
import android.os.SystemClock
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.myldremote.R
import com.myldremote.data.BinaryCodec
import com.myldremote.data.DownlinkMessage
import com.myldremote.data.HostApi
import com.myldremote.data.PreferencesStore
import com.myldremote.data.RemoteSocketClient
import com.myldremote.data.UplinkMessage
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.Instance
import com.myldremote.domain.LeaseState
import com.myldremote.domain.PictureSize
import com.myldremote.domain.QualityState
import com.myldremote.domain.endsTouchGesture
import com.myldremote.input.MultiTouchMapper
import com.myldremote.media.HardwareVideoDecoder
import com.myldremote.ui.codeText
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import java.util.concurrent.atomic.AtomicInteger

/** Android encodes the picture by itself, so there is nothing to choose. */
private const val ENCODER_AUTO = 0

/** Codes about the picture. They are over when the next picture configuration arrives. */
private val STREAM_ERRORS = setOf(
    ErrorCodes.INSTANCE_NOT_RUNNING,
    ErrorCodes.SOURCE_CHANGED,
    ErrorCodes.CAPTURE_FAILED,
    ErrorCodes.WINDOW_MINIMIZED,
    ErrorCodes.ACTION_UNSUPPORTED,
)

/** Frames that were on their way when the notice came do not mean that the picture is back. */
private const val PICTURE_GRACE_MS = 1_000L

private class Notice(val text: String, private val code: Int, private val sinceMs: Long) {
    val fromStream: Boolean get() = code in STREAM_ERRORS

    /** A command that is not supported says nothing about the picture, which goes on meanwhile. */
    fun endsWithPicture(nowMs: Long): Boolean =
        fromStream && code != ErrorCodes.ACTION_UNSUPPORTED && nowMs - sinceMs > PICTURE_GRACE_MS
}

/**
 * One viewed instance: its connection, decoder and what the server says about them.
 * Control needs no request: the server gives it to whoever may operate the instance and acts first.
 */
@Stable
class RemoteSession(
    hostApi: HostApi,
    private val prefs: PreferencesStore,
    instance: Instance,
    private val resources: Resources,
    scope: CoroutineScope,
) {
    val macros = MacroState(hostApi, instance.id, resources, scope)

    /** Text that is not sent yet. */
    var draft by mutableStateOf("")

    var lease by mutableStateOf(LeaseState())
        private set
    var quality by mutableStateOf(QualityState(prefs.preferredPreset))
        private set
    private var pictureSize by mutableStateOf(
        PictureSize(instance.width.coerceAtLeast(1), instance.height.coerceAtLeast(1)),
    )
    val videoWidth: Int get() = pictureSize.width
    val videoHeight: Int get() = pictureSize.height

    /** A picture has been drawn since the connection was made. */
    var hasPicture by mutableStateOf(false)
        private set
    var fps by mutableIntStateOf(0)
        private set
    var bitrateKbps by mutableStateOf<Long?>(null)
        private set
    var macroRunning by mutableStateOf(false)
        private set

    /** The connection, the decoder and the screen each run on their own thread. */
    private val lock = Any()
    private var notice by mutableStateOf<Notice?>(null)
    private var pictureBroken by mutableStateOf(false)
    val message: String?
        get() = notice?.text ?: if (pictureBroken) resources.getString(R.string.picture_broken) else null

    /** Differs for every notice, also when the text is the same again. */
    val messageKey: Any? get() = notice ?: pictureBroken

    /** The message is about a state that lasts, not about something that just happened. */
    val messageLasts: Boolean get() = notice?.fromStream ?: pictureBroken

    val touchMapper = MultiTouchMapper()
    private val renderedFrames = AtomicInteger()
    private var nextRequest = 1
    private val requests = mutableMapOf<Int, String>()

    val decoder = HardwareVideoDecoder(
        onNeedKeyframe = { requestKeyframe() },
        onVideoSizeChanged = ::onConfig,
        onFrameRendered = {
            renderedFrames.incrementAndGet()
            hasPicture = true
            pictureBroken = false
            onPicture()
        },
        onCodecError = { pictureBroken = true },
    )

    val client = RemoteSocketClient(
        hostApi = hostApi,
        instanceId = instance.id,
        helloProvider = {
            // Runs when a connection opens, before its first message.
            synchronized(lock) { pictureSize = pictureSize.onConnected() }
            UplinkMessage.Hello(
                proto = BinaryCodec.PROTOCOL_VERSION,
                mode = 0, // Always enter in view mode; the first touch or button takes the lease.
                preset = quality.shown,
                encoder = ENCODER_AUTO,
                viewW = videoWidth,
                viewH = videoHeight,
            )
        },
        onVideoMessage = { msg -> decoder.handleMessage(msg) },
    )

    fun reconnect() {
        client.stop()
        client.start()
    }

    fun release() {
        client.stop()
        decoder.release()
    }

    fun onDisconnected() {
        lease = lease.onDisconnected()
        macroRunning = false
        hasPicture = false
        bitrateKbps = null
        requests.clear()
    }

    fun sendTouches(messages: List<UplinkMessage.Touch>) {
        for (message in messages) client.send(message)
    }

    fun action(action: Int, label: String) {
        client.send(UplinkMessage.Action(track(label), action))
    }

    fun stopMacro() {
        val request = track(resources.getString(R.string.macro_stop))
        client.send(UplinkMessage.Macro(BinaryCodec.MACRO_STOP, request, name = ""))
    }

    /** False when the connection took none of it. */
    fun sendText(text: String): Boolean =
        BinaryCodec.splitText(text).all { client.send(UplinkMessage.Text(it)) }

    fun chooseQuality(preset: Int) {
        quality = quality.onChosen(preset)
        prefs.preferredPreset = preset
        client.send(UplinkMessage.Quality(preset, ENCODER_AUTO))
    }

    /** Counts the frames drawn here, once a second. */
    suspend fun measureFps() {
        var lastTick = SystemClock.elapsedRealtime()
        while (currentCoroutineContext().isActive) {
            delay(1_000L)
            val now = SystemClock.elapsedRealtime()
            fps = (renderedFrames.getAndSet(0) * 1000L / (now - lastTick).coerceAtLeast(1L)).toInt()
            lastTick = now
        }
    }

    /** Takes every message that is not video, strictly as the server says it. */
    suspend fun handleEvents() {
        client.events.collect { msg ->
            when (msg) {
                is DownlinkMessage.ServerHello -> onServerHello(msg)
                is DownlinkMessage.Status -> onStatus(msg)
                is DownlinkMessage.Stats -> bitrateKbps = msg.bitrateKbps
                is DownlinkMessage.ActionResult -> {
                    val label = requests.remove(msg.reqId) ?: resources.getString(R.string.command)
                    if (msg.result != ErrorCodes.OK) {
                        val reason = resources.codeText(msg.result)
                        show(resources.getString(R.string.error_with_subject, label, reason))
                    }
                }
                else -> Unit
            }
        }
    }

    private fun onServerHello(msg: DownlinkMessage.ServerHello) {
        lease = lease.onServerHello(msg.lease, msg.result)
        // If a macro plays, the server says so right after this message.
        macroRunning = false
        if (msg.result != ErrorCodes.OK) {
            // A refusal carries no real quality and size.
            show(resources.codeText(msg.result))
            return
        }
        show(null)
        quality = quality.onConfirmed(msg.preset)
        synchronized(lock) { pictureSize = pictureSize.onHello(msg.width, msg.height) }
    }

    private fun onStatus(msg: DownlinkMessage.Status) {
        lease = lease.onStatus(msg.code)
        quality = quality.onStatus(msg.code, msg.arg)
        if (endsTouchGesture(msg.code)) {
            // The rest of this gesture is dropped; the next touch asks for the lease again.
            sendTouches(touchMapper.releaseAll(cancel = true))
        }
        when (msg.code) {
            ErrorCodes.LEASE_GRANTED -> show(null)
            ErrorCodes.LEASE_LOST, ErrorCodes.QUALITY_CHANGED -> Unit // the next touch takes the lease back
            ErrorCodes.MACRO_RUNNING -> {
                macroRunning = true
                show(null)
            }
            ErrorCodes.MACRO_ENDED -> {
                macroRunning = false
                val text = when (msg.arg.toInt()) {
                    0 -> R.string.macro_finished
                    1 -> R.string.macro_stopped
                    else -> R.string.macro_failed
                }
                show(resources.getString(text))
            }
            else -> show(resources.codeText(msg.code), msg.code)
        }
    }

    /** [code] is the status it comes from, for notices that end by themselves. */
    private fun show(text: String?, code: Int = ErrorCodes.OK) = synchronized(lock) {
        notice = text?.let { Notice(it, code, SystemClock.elapsedRealtime()) }
    }

    /** Called for every picture configuration, on the thread of the connection. */
    private fun onConfig(width: Int, height: Int) = synchronized(lock) {
        pictureSize = pictureSize.onConfig(width, height)
        if (notice?.fromStream == true) notice = null
    }

    /** Called for every drawn frame, on the thread of the decoder. */
    private fun onPicture() = synchronized(lock) {
        if (notice?.endsWithPicture(SystemClock.elapsedRealtime()) == true) notice = null
    }

    private fun requestKeyframe() {
        client.send(UplinkMessage.KeyframeRequest)
    }

    private fun track(label: String): Int {
        val id = nextRequest
        nextRequest = id % 0xFFFF + 1
        requests[id] = label
        return id
    }
}
