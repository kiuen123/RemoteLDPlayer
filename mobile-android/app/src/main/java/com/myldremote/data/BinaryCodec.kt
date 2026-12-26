package com.myldremote.data

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.charset.CodingErrorAction

sealed interface UplinkMessage {
    data class Touch(
        val act: Int,
        val pointerId: Int,
        val x: Float,
        val y: Float,
        val pressure: Int,
    ) : UplinkMessage

    data class Scroll(
        val x: Float,
        val y: Float,
        val dx: Int,
        val dy: Int,
    ) : UplinkMessage

    data class Key(
        val act: Int,
        val scancode: Int,
    ) : UplinkMessage

    data class Text(val text: String) : UplinkMessage

    data class Quality(val preset: Int, val encoder: Int) : UplinkMessage

    data class Hello(
        val proto: Int = BinaryCodec.PROTOCOL_VERSION,
        val mode: Int,
        val preset: Int,
        val encoder: Int,
        val viewW: Int,
        val viewH: Int,
    ) : UplinkMessage

    data object KeyframeRequest : UplinkMessage

    data class Ping(val clientTime: Long) : UplinkMessage

    data class Lease(val act: Int) : UplinkMessage

    data class Action(val reqId: Int, val action: Int) : UplinkMessage

    data class Macro(
        val act: Int,
        val reqId: Int,
        val name: String,
    ) : UplinkMessage
}

sealed interface DownlinkMessage {
    val ptsUs: Long

    data class Config(
        override val ptsUs: Long,
        val width: Int,
        val height: Int,
        val fps: Int,
        val codec: String,
        val annexB: ByteArray,
    ) : DownlinkMessage

    data class Idr(
        override val ptsUs: Long,
        val annexB: ByteArray,
    ) : DownlinkMessage

    data class PFrame(
        override val ptsUs: Long,
        val annexB: ByteArray,
    ) : DownlinkMessage

    data class Stats(
        override val ptsUs: Long,
        val fpsX10: Int,
        val bitrateKbps: Long,
        val dropped: Long,
        val encoder: Int,
        val viewers: Int,
    ) : DownlinkMessage

    data class ServerHello(
        override val ptsUs: Long,
        val proto: Int,
        val result: Int,
        val lease: Int,
        val preset: Int,
        val encoder: Int,
        val width: Int,
        val height: Int,
    ) : DownlinkMessage

    data class Status(
        override val ptsUs: Long,
        val code: Int,
        val arg: Long,
    ) : DownlinkMessage

    data class Pong(
        override val ptsUs: Long,
        val clientTime: Long,
    ) : DownlinkMessage

    data class ActionResult(
        override val ptsUs: Long,
        val reqId: Int,
        val result: Int,
    ) : DownlinkMessage

    data class Unknown(
        val type: Int,
        override val ptsUs: Long,
        val payloadLen: Int,
    ) : DownlinkMessage
}

class ProtocolException(message: String) : IllegalArgumentException(message)

object BinaryCodec {
    const val PROTOCOL_VERSION = 1

    const val DOWN_CONFIG = 0x01
    const val DOWN_IDR = 0x02
    const val DOWN_PFRAME = 0x03
    const val DOWN_STATS = 0x05
    const val DOWN_SERVER_HELLO = 0x06
    const val DOWN_STATUS = 0x07
    const val DOWN_PONG = 0x08
    const val DOWN_ACTION_RESULT = 0x0A

    const val UP_TOUCH = 0x10
    const val UP_SCROLL = 0x11
    const val UP_KEY = 0x12
    const val UP_TEXT = 0x13
    const val UP_QUALITY = 0x14
    const val UP_HELLO = 0x15
    const val UP_KEYFRAME_REQUEST = 0x16
    const val UP_PING = 0x17
    const val UP_LEASE = 0x18
    const val UP_ACTION = 0x19
    const val UP_MACRO = 0x1A

    const val TOUCH_DOWN = 0
    const val TOUCH_MOVE = 1
    const val TOUCH_UP = 2
    const val TOUCH_CANCEL = 3

    const val MACRO_STOP = 0

    private const val DOWN_HEADER_LEN = 13
    private const val MAX_TEXT_BYTES = 1024

    /** Parts that each fit into one Text message; never cuts a character in two. */
    fun splitText(text: String): List<String> {
        val parts = mutableListOf<String>()
        var start = 0
        var size = 0
        var i = 0
        while (i < text.length) {
            val next = text.offsetByCodePoints(i, 1)
            val bytes = text.substring(i, next).toByteArray(Charsets.UTF_8).size
            if (size + bytes > MAX_TEXT_BYTES) {
                parts += text.substring(start, i)
                start = i
                size = 0
            }
            size += bytes
            i = next
        }
        if (start < text.length) parts += text.substring(start)
        return parts
    }

    fun encodeUplink(msg: UplinkMessage): ByteArray = when (msg) {
        is UplinkMessage.Touch -> {
            require(msg.act in 0..3) { "Invalid touch act: ${msg.act}" }
            require(msg.x.isFinite() && msg.y.isFinite()) { "Touch coordinates must be finite" }
            val buf = be(14)
            buf.put(UP_TOUCH.toByte())
            buf.put(msg.act.toByte())
            buf.putShort(msg.pointerId.toShort())
            buf.putFloat(msg.x.coerceIn(0f, 1f))
            buf.putFloat(msg.y.coerceIn(0f, 1f))
            buf.putShort(msg.pressure.coerceIn(0, 0xFFFF).toShort())
            buf.array()
        }

        is UplinkMessage.Scroll -> {
            require(msg.x.isFinite() && msg.y.isFinite()) { "Scroll coordinates must be finite" }
            val buf = be(14)
            buf.put(UP_SCROLL.toByte())
            buf.put(0)
            buf.putFloat(msg.x.coerceIn(0f, 1f))
            buf.putFloat(msg.y.coerceIn(0f, 1f))
            buf.putShort(msg.dx.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort())
            buf.putShort(msg.dy.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort())
            buf.array()
        }

        is UplinkMessage.Key -> {
            require(msg.act in 0..1) { "Invalid key act: ${msg.act}" }
            val buf = be(4)
            buf.put(UP_KEY.toByte())
            buf.put(msg.act.toByte())
            buf.putShort((msg.scancode and 0xFFFF).toShort())
            buf.array()
        }

        is UplinkMessage.Text -> {
            val utf8 = msg.text.toByteArray(Charsets.UTF_8)
            require(utf8.size in 1..MAX_TEXT_BYTES) { "Text UTF-8 length must be 1..1024, got ${utf8.size}" }
            val buf = be(3 + utf8.size)
            buf.put(UP_TEXT.toByte())
            buf.putShort(utf8.size.toShort())
            buf.put(utf8)
            buf.array()
        }

        is UplinkMessage.Quality -> {
            require(msg.preset in 0..4) { "Invalid preset: ${msg.preset}" }
            require(msg.encoder in 0..2) { "Invalid encoder: ${msg.encoder}" }
            val buf = be(3)
            buf.put(UP_QUALITY.toByte())
            buf.put(msg.preset.toByte())
            buf.put(msg.encoder.toByte())
            buf.array()
        }

        is UplinkMessage.Hello -> {
            require(msg.mode in 0..1) { "Invalid mode: ${msg.mode}" }
            require(msg.preset in 0..4) { "Invalid preset: ${msg.preset}" }
            require(msg.encoder in 0..2) { "Invalid encoder: ${msg.encoder}" }
            val buf = be(10)
            buf.put(UP_HELLO.toByte())
            buf.putShort((msg.proto and 0xFFFF).toShort())
            buf.put(msg.mode.toByte())
            buf.put(msg.preset.toByte())
            buf.put(msg.encoder.toByte())
            buf.putShort(msg.viewW.coerceIn(0, 0xFFFF).toShort())
            buf.putShort(msg.viewH.coerceIn(0, 0xFFFF).toShort())
            buf.array()
        }

        UplinkMessage.KeyframeRequest -> byteArrayOf(UP_KEYFRAME_REQUEST.toByte())

        is UplinkMessage.Ping -> {
            val buf = be(9)
            buf.put(UP_PING.toByte())
            buf.putLong(msg.clientTime)
            buf.array()
        }

        is UplinkMessage.Lease -> {
            require(msg.act in 0..1) { "Invalid lease act: ${msg.act}" }
            byteArrayOf(UP_LEASE.toByte(), msg.act.toByte())
        }

        is UplinkMessage.Action -> {
            require(msg.action in 1..6) { "Invalid action: ${msg.action}" }
            val buf = be(5)
            buf.put(UP_ACTION.toByte())
            buf.putShort((msg.reqId and 0xFFFF).toShort())
            buf.putShort((msg.action and 0xFFFF).toShort())
            buf.array()
        }

        is UplinkMessage.Macro -> {
            require(msg.act in 0..1) { "Invalid macro act: ${msg.act}" }
            val utf8 = msg.name.toByteArray(Charsets.UTF_8)
            require(utf8.size in 0..255) { "Macro name UTF-8 length must be 0..255, got ${utf8.size}" }
            val buf = be(6 + utf8.size)
            buf.put(UP_MACRO.toByte())
            buf.put(msg.act.toByte())
            buf.putShort((msg.reqId and 0xFFFF).toShort())
            buf.putShort(utf8.size.toShort())
            buf.put(utf8)
            buf.array()
        }
    }

    fun decodeUplink(bytes: ByteArray): UplinkMessage {
        if (bytes.isEmpty()) throw ProtocolException("Empty uplink frame")
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN)
        val code = buf.get().toInt() and 0xFF
        return when (code) {
            UP_TOUCH -> {
                if (bytes.size != 14) throw ProtocolException("Touch must be 14 bytes")
                val act = buf.get().toInt() and 0xFF
                if (act !in 0..3) throw ProtocolException("Invalid touch act: $act")
                val pointerId = buf.short.toInt() and 0xFFFF
                val x = buf.float
                val y = buf.float
                if (!x.isFinite() || !y.isFinite()) throw ProtocolException("Non-finite touch coordinate")
                val pressure = buf.short.toInt() and 0xFFFF
                UplinkMessage.Touch(act, pointerId, x, y, pressure)
            }

            UP_SCROLL -> {
                if (bytes.size != 14) throw ProtocolException("Scroll must be 14 bytes")
                val reserved = buf.get().toInt() and 0xFF
                if (reserved != 0) throw ProtocolException("Scroll reserved byte must be 0")
                val x = buf.float
                val y = buf.float
                if (!x.isFinite() || !y.isFinite()) throw ProtocolException("Non-finite scroll coordinate")
                val dx = buf.short.toInt()
                val dy = buf.short.toInt()
                UplinkMessage.Scroll(x, y, dx, dy)
            }

            UP_KEY -> {
                if (bytes.size != 4) throw ProtocolException("Key must be 4 bytes")
                val act = buf.get().toInt() and 0xFF
                if (act !in 0..1) throw ProtocolException("Invalid key act: $act")
                UplinkMessage.Key(act, buf.short.toInt() and 0xFFFF)
            }

            UP_TEXT -> {
                if (bytes.size < 3) throw ProtocolException("Text too short")
                val len = buf.short.toInt() and 0xFFFF
                if (len !in 1..1024 || bytes.size != 3 + len) {
                    throw ProtocolException("Text length mismatch: $len vs ${bytes.size - 3}")
                }
                val slice = bytes.copyOfRange(3, 3 + len)
                UplinkMessage.Text(decodeStrictUtf8(slice))
            }

            UP_QUALITY -> {
                if (bytes.size != 3) throw ProtocolException("Quality must be 3 bytes")
                val preset = buf.get().toInt() and 0xFF
                val encoder = buf.get().toInt() and 0xFF
                if (preset !in 0..4 || encoder !in 0..2) throw ProtocolException("Invalid quality enum")
                UplinkMessage.Quality(preset, encoder)
            }

            UP_HELLO -> {
                if (bytes.size != 10) throw ProtocolException("Hello must be 10 bytes")
                val proto = buf.short.toInt() and 0xFFFF
                val mode = buf.get().toInt() and 0xFF
                val preset = buf.get().toInt() and 0xFF
                val encoder = buf.get().toInt() and 0xFF
                if (mode !in 0..1 || preset !in 0..4 || encoder !in 0..2) {
                    throw ProtocolException("Invalid hello enum")
                }
                val viewW = buf.short.toInt() and 0xFFFF
                val viewH = buf.short.toInt() and 0xFFFF
                UplinkMessage.Hello(proto, mode, preset, encoder, viewW, viewH)
            }

            UP_KEYFRAME_REQUEST -> {
                if (bytes.size != 1) throw ProtocolException("KeyframeRequest must be 1 byte")
                UplinkMessage.KeyframeRequest
            }

            UP_PING -> {
                if (bytes.size != 9) throw ProtocolException("Ping must be 9 bytes")
                UplinkMessage.Ping(buf.long)
            }

            UP_LEASE -> {
                if (bytes.size != 2) throw ProtocolException("Lease must be 2 bytes")
                val act = buf.get().toInt() and 0xFF
                if (act !in 0..1) throw ProtocolException("Invalid lease act: $act")
                UplinkMessage.Lease(act)
            }

            UP_ACTION -> {
                if (bytes.size != 5) throw ProtocolException("Action must be 5 bytes")
                val reqId = buf.short.toInt() and 0xFFFF
                val action = buf.short.toInt() and 0xFFFF
                if (action !in 1..6) throw ProtocolException("Invalid action: $action")
                UplinkMessage.Action(reqId, action)
            }

            UP_MACRO -> {
                if (bytes.size < 6) throw ProtocolException("Macro too short")
                val act = buf.get().toInt() and 0xFF
                if (act !in 0..1) throw ProtocolException("Invalid macro act: $act")
                val reqId = buf.short.toInt() and 0xFFFF
                val len = buf.short.toInt() and 0xFFFF
                if (len !in 0..255 || bytes.size != 6 + len) {
                    throw ProtocolException("Macro length mismatch: $len vs ${bytes.size - 6}")
                }
                val slice = bytes.copyOfRange(6, 6 + len)
                UplinkMessage.Macro(act, reqId, decodeStrictUtf8(slice))
            }

            else -> throw ProtocolException("Unknown uplink code: 0x${code.toString(16)}")
        }
    }

    fun decodeDownlink(bytes: ByteArray): DownlinkMessage {
        if (bytes.size < DOWN_HEADER_LEN) {
            throw ProtocolException("Downlink frame shorter than 13-byte header: ${bytes.size}")
        }
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN)
        val type = buf.get().toInt() and 0xFF
        val ptsUs = buf.long
        val payloadLen = buf.int.toLong() and 0xFFFFFFFFL
        val available = (bytes.size - DOWN_HEADER_LEN).toLong()
        if (payloadLen != available) {
            throw ProtocolException("Downlink payload length mismatch: header=$payloadLen actual=$available")
        }

        return when (type) {
            DOWN_CONFIG -> {
                if (available < 6) throw ProtocolException("Config payload too short")
                val width = buf.short.toInt() and 0xFFFF
                val height = buf.short.toInt() and 0xFFFF
                val fps = buf.get().toInt() and 0xFF
                val codecLen = buf.get().toInt() and 0xFF
                if (6 + codecLen > payloadLen) throw ProtocolException("Config codec length overflow")
                val codecBytes = ByteArray(codecLen)
                buf.get(codecBytes)
                val codec = String(codecBytes, Charsets.US_ASCII)
                val annexB = ByteArray((payloadLen - 6 - codecLen).toInt())
                buf.get(annexB)
                DownlinkMessage.Config(ptsUs, width, height, fps, codec, annexB)
            }

            DOWN_IDR -> {
                val annexB = bytes.copyOfRange(DOWN_HEADER_LEN, bytes.size)
                DownlinkMessage.Idr(ptsUs, annexB)
            }

            DOWN_PFRAME -> {
                val annexB = bytes.copyOfRange(DOWN_HEADER_LEN, bytes.size)
                DownlinkMessage.PFrame(ptsUs, annexB)
            }

            DOWN_STATS -> {
                if (available != 12L) throw ProtocolException("Stats payload must be 12 bytes")
                val fpsX10 = buf.short.toInt() and 0xFFFF
                val bitrateKbps = buf.int.toLong() and 0xFFFFFFFFL
                val dropped = buf.int.toLong() and 0xFFFFFFFFL
                val encoder = buf.get().toInt() and 0xFF
                val viewers = buf.get().toInt() and 0xFF
                DownlinkMessage.Stats(ptsUs, fpsX10, bitrateKbps, dropped, encoder, viewers)
            }

            DOWN_SERVER_HELLO -> {
                if (available != 11L) throw ProtocolException("ServerHello payload must be 11 bytes")
                val proto = buf.short.toInt() and 0xFFFF
                val result = buf.short.toInt() and 0xFFFF
                val lease = buf.get().toInt() and 0xFF
                val preset = buf.get().toInt() and 0xFF
                val encoder = buf.get().toInt() and 0xFF
                val width = buf.short.toInt() and 0xFFFF
                val height = buf.short.toInt() and 0xFFFF
                DownlinkMessage.ServerHello(ptsUs, proto, result, lease, preset, encoder, width, height)
            }

            DOWN_STATUS -> {
                if (available != 6L) throw ProtocolException("Status payload must be 6 bytes")
                val code = buf.short.toInt() and 0xFFFF
                val arg = buf.int.toLong() and 0xFFFFFFFFL
                DownlinkMessage.Status(ptsUs, code, arg)
            }

            DOWN_PONG -> {
                if (available != 8L) throw ProtocolException("Pong payload must be 8 bytes")
                DownlinkMessage.Pong(ptsUs, buf.long)
            }

            DOWN_ACTION_RESULT -> {
                if (available != 4L) throw ProtocolException("ActionResult payload must be 4 bytes")
                val reqId = buf.short.toInt() and 0xFFFF
                val result = buf.short.toInt() and 0xFFFF
                DownlinkMessage.ActionResult(ptsUs, reqId, result)
            }

            else -> DownlinkMessage.Unknown(type, ptsUs, payloadLen.toInt())
        }
    }

    private fun be(size: Int): ByteBuffer = ByteBuffer.allocate(size).order(ByteOrder.BIG_ENDIAN)

    private fun decodeStrictUtf8(bytes: ByteArray): String = try {
        Charsets.UTF_8.newDecoder()
            .onMalformedInput(CodingErrorAction.REPORT)
            .onUnmappableCharacter(CodingErrorAction.REPORT)
            .decode(ByteBuffer.wrap(bytes))
            .toString()
    } catch (e: Exception) {
        throw ProtocolException("Invalid UTF-8 payload")
    }
}
