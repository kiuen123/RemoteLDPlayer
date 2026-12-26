package com.myldremote.media

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import com.myldremote.data.DownlinkMessage
import java.util.ArrayDeque

/**
 * Asynchronous hardware H.264 decoder rendering directly to a SurfaceView surface.
 * - Enables KEY_LOW_LATENCY on API 30+
 * - Reconfigures on every new Config message
 * - On codec error: requests a fresh IDR and drops P-frames until the next IDR arrives
 */
class HardwareVideoDecoder(
    private val onNeedKeyframe: () -> Unit,
    private val onVideoSizeChanged: (width: Int, height: Int) -> Unit,
    private val onFrameRendered: () -> Unit,
    private val onCodecError: () -> Unit,
) {
    private val lock = Any()
    private val frameQueue = ArrayDeque<QueuedFrame>()
    private val inputIndices = ArrayDeque<Int>()

    private var codecThread: HandlerThread? = null
    private var codecHandler: Handler? = null
    private var codec: MediaCodec? = null
    private var surface: Surface? = null
    private var currentConfig: DownlinkMessage.Config? = null
    private var awaitingIdr = true

    private data class QueuedFrame(
        val data: ByteArray,
        val ptsUs: Long,
        val isKeyFrame: Boolean,
    )

    fun attachSurface(newSurface: Surface) {
        synchronized(lock) {
            surface = newSurface
            startThreadLocked()
            val cfg = currentConfig
            if (cfg != null) {
                reconfigureLocked(cfg)
                onNeedKeyframe()
            }
        }
    }

    /** Ignores a surface that has already been replaced: on rotation the new one can arrive first. */
    fun detachSurface(old: Surface) {
        synchronized(lock) {
            if (surface !== old) return
            releaseCodecLocked()
            surface = null
            frameQueue.clear()
            inputIndices.clear()
            awaitingIdr = true
        }
    }

    fun handleMessage(msg: DownlinkMessage) {
        when (msg) {
            is DownlinkMessage.Config -> {
                synchronized(lock) {
                    currentConfig = msg
                    onVideoSizeChanged(msg.width, msg.height)
                    awaitingIdr = true
                    frameQueue.clear()
                    if (surface != null) {
                        startThreadLocked()
                        reconfigureLocked(msg)
                    }
                }
            }

            is DownlinkMessage.Idr -> {
                synchronized(lock) {
                    val cfg = currentConfig
                    if (codec == null && surface != null && cfg != null) {
                        reconfigureLocked(cfg)
                    }
                    if (codec == null) return
                    // After reconfigureLocked, which waits for an IDR: this is that IDR.
                    awaitingIdr = false
                    if (frameQueue.size >= MAX_QUEUE_SIZE) {
                        frameQueue.clear()
                    }
                    frameQueue.addLast(QueuedFrame(msg.annexB, msg.ptsUs, isKeyFrame = true))
                    drainLocked()
                }
            }

            is DownlinkMessage.PFrame -> {
                synchronized(lock) {
                    if (awaitingIdr || codec == null) return
                    if (frameQueue.size >= MAX_QUEUE_SIZE) {
                        // Drop chain until next IDR to prevent corrupt frames.
                        frameQueue.clear()
                        awaitingIdr = true
                        onNeedKeyframe()
                        return
                    }
                    frameQueue.addLast(QueuedFrame(msg.annexB, msg.ptsUs, isKeyFrame = false))
                    drainLocked()
                }
            }

            else -> Unit
        }
    }

    fun release() {
        synchronized(lock) {
            releaseCodecLocked()
            surface = null
            currentConfig = null
            frameQueue.clear()
            inputIndices.clear()
            codecThread?.quitSafely()
            codecThread = null
            codecHandler = null
        }
    }

    private fun startThreadLocked() {
        if (codecThread != null) return
        val thread = HandlerThread("ldr-mediacodec").apply { start() }
        codecThread = thread
        codecHandler = Handler(thread.looper)
    }

    private fun reconfigureLocked(cfg: DownlinkMessage.Config) {
        releaseCodecLocked()
        val targetSurface = surface ?: return
        val width = cfg.width.coerceAtLeast(16)
        val height = cfg.height.coerceAtLeast(16)

        var created: MediaCodec? = null
        try {
            val decoder = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            created = decoder
            val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
                setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, width * height)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
            }

            decoder.setCallback(object : MediaCodec.Callback() {
                override fun onInputBufferAvailable(mc: MediaCodec, index: Int) {
                    synchronized(lock) {
                        if (codec !== mc) return
                        inputIndices.addLast(index)
                        drainLocked()
                    }
                }

                override fun onOutputBufferAvailable(
                    mc: MediaCodec,
                    index: Int,
                    info: MediaCodec.BufferInfo,
                ) {
                    synchronized(lock) {
                        if (codec !== mc) return
                        try {
                            mc.releaseOutputBuffer(index, true)
                            onFrameRendered()
                        } catch (_: Exception) {
                            handleErrorLocked()
                        }
                    }
                }

                override fun onError(mc: MediaCodec, e: MediaCodec.CodecException) {
                    synchronized(lock) {
                        if (codec !== mc) return
                        handleErrorLocked()
                    }
                }

                override fun onOutputFormatChanged(mc: MediaCodec, format: MediaFormat) {
                    // Codecs report padded sizes such as 1280x736 here; Config has the real one.
                }
            }, codecHandler)

            decoder.configure(format, targetSurface, null, 0)
            decoder.start()
            codec = decoder
            awaitingIdr = true
        } catch (_: Exception) {
            // It never became `codec`, so nothing else releases it.
            try {
                created?.release()
            } catch (_: Exception) {
                // Ignore release failure during teardown.
            }
            handleErrorLocked()
        }
    }

    private fun drainLocked() {
        val mc = codec ?: return
        while (inputIndices.isNotEmpty() && frameQueue.isNotEmpty()) {
            val idx = inputIndices.removeFirst()
            val frame = frameQueue.removeFirst()
            try {
                val inputBuf = mc.getInputBuffer(idx)
                if (inputBuf == null) {
                    mc.queueInputBuffer(idx, 0, 0, 0L, 0)
                    continue
                }
                inputBuf.clear()
                if (frame.data.size > inputBuf.remaining()) {
                    // Too large for input buffer; recover cleanly on next IDR.
                    mc.queueInputBuffer(idx, 0, 0, 0L, 0)
                    awaitingIdr = true
                    frameQueue.clear()
                    onNeedKeyframe()
                    return
                }
                inputBuf.put(frame.data)
                val flags = if (frame.isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                mc.queueInputBuffer(idx, 0, frame.data.size, frame.ptsUs, flags)
            } catch (_: Exception) {
                handleErrorLocked()
                return
            }
        }
    }

    private fun handleErrorLocked() {
        releaseCodecLocked()
        frameQueue.clear()
        inputIndices.clear()
        awaitingIdr = true
        onCodecError()
        onNeedKeyframe()
    }

    private fun releaseCodecLocked() {
        val mc = codec
        codec = null
        inputIndices.clear()
        if (mc != null) {
            try {
                mc.stop()
            } catch (_: Exception) {
                // Ignore stop failure during teardown.
            }
            try {
                mc.release()
            } catch (_: Exception) {
                // Ignore release failure during teardown.
            }
        }
    }

    private companion object {
        const val MAX_QUEUE_SIZE = 16
    }
}
