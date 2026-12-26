package com.myldremote

import com.myldremote.data.BinaryCodec
import com.myldremote.data.DownlinkMessage
import com.myldremote.data.ProtocolException
import com.myldremote.data.UplinkMessage
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.float
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.File

class BinaryCodecTest {

    private val json = Json { ignoreUnknownKeys = true }

    private fun loadVectors(): JsonObject {
        val candidates = listOf(
            File("../../protocol/test-vectors/vectors.json"),
            File("../protocol/test-vectors/vectors.json"),
        )
        val file = candidates.firstOrNull { it.exists() }
            ?: error("Could not locate protocol/test-vectors/vectors.json from ${File(".").absolutePath}")
        return json.parseToJsonElement(file.readText(Charsets.UTF_8)).jsonObject
    }

    @Test
    fun validVectorsMatchExactly() {
        val root = loadVectors()
        val valid = root.getValue("valid").jsonArray
        assertTrue("Expected valid vectors", valid.isNotEmpty())

        for (item in valid) {
            val obj = item.jsonObject
            val name = obj.getValue("name").jsonPrimitive.content
            val dir = obj.getValue("dir").jsonPrimitive.content
            val expectedHex = obj.getValue("hex").jsonPrimitive.content.lowercase()
            val expectedBytes = expectedHex.hexToBytes()
            val fields = obj.getValue("fields").jsonObject
            val type = fields.getValue("type").jsonPrimitive.content

            if (dir == "up") {
                val msg = buildUplink(type, fields)
                val encoded = BinaryCodec.encodeUplink(msg)
                assertEquals("encode mismatch for $name", expectedHex, encoded.toHex())
                val decoded = BinaryCodec.decodeUplink(expectedBytes)
                assertEquals("decode mismatch for $name", msg, decoded)
            } else if (dir == "down") {
                val decoded = BinaryCodec.decodeDownlink(expectedBytes)
                verifyDownlink(name, type, fields, decoded)
            } else {
                fail("Unknown direction '$dir' in vector $name")
            }
        }
    }

    @Test
    fun invalidUplinkVectorsRejected() {
        val root = loadVectors()
        val invalid = root.getValue("invalid_uplink").jsonArray
        assertTrue("Expected invalid_uplink vectors", invalid.isNotEmpty())

        for (item in invalid) {
            val obj = item.jsonObject
            val name = obj.getValue("name").jsonPrimitive.content
            val bytes = obj.getValue("hex").jsonPrimitive.content.hexToBytes()
            try {
                BinaryCodec.decodeUplink(bytes)
                fail("Expected ProtocolException for invalid vector '$name'")
            } catch (_: ProtocolException) {
                // Expected.
            }
        }
    }

    @Test
    fun unknownDownlinkTypeIgnoredSafely() {
        // Header: type=0x09 (keymap reserved), pts=0, payload_len=2, payload=0x01,0x02
        val bytes = "090000000000000000000000020102".hexToBytes()
        val msg = BinaryCodec.decodeDownlink(bytes)
        assertTrue(msg is DownlinkMessage.Unknown)
        assertEquals(0x09, (msg as DownlinkMessage.Unknown).type)
        assertEquals(2, msg.payloadLen)
    }

    @Test
    fun everyServerPresetRoundTrips() {
        for (preset in 0..4) {
            val quality = UplinkMessage.Quality(preset, encoder = 2)
            assertEquals(quality, BinaryCodec.decodeUplink(BinaryCodec.encodeUplink(quality)))
            val hello = UplinkMessage.Hello(mode = 0, preset = preset, encoder = 0, viewW = 1920, viewH = 1080)
            assertEquals(hello, BinaryCodec.decodeUplink(BinaryCodec.encodeUplink(hello)))
        }
    }

    @Test
    fun qualityOutsideServerRangeRejected() {
        // Encoder 3 (Android itself) is only ever reported by the server, never requested.
        for ((preset, encoder) in listOf(5 to 0, 1 to 3)) {
            assertThrows(IllegalArgumentException::class.java) {
                BinaryCodec.encodeUplink(UplinkMessage.Quality(preset, encoder))
            }
            assertThrows(ProtocolException::class.java) {
                BinaryCodec.decodeUplink(byteArrayOf(0x14, preset.toByte(), encoder.toByte()))
            }
        }
    }

    private fun buildUplink(type: String, f: JsonObject): UplinkMessage = when (type) {
        "touch" -> UplinkMessage.Touch(
            act = f.getValue("act").jsonPrimitive.int,
            pointerId = f.getValue("pointer_id").jsonPrimitive.int,
            x = f.getValue("x").jsonPrimitive.float,
            y = f.getValue("y").jsonPrimitive.float,
            pressure = f.getValue("pressure").jsonPrimitive.int,
        )

        "scroll" -> UplinkMessage.Scroll(
            x = f.getValue("x").jsonPrimitive.float,
            y = f.getValue("y").jsonPrimitive.float,
            dx = f.getValue("dx").jsonPrimitive.int,
            dy = f.getValue("dy").jsonPrimitive.int,
        )

        "key" -> UplinkMessage.Key(
            act = f.getValue("act").jsonPrimitive.int,
            scancode = f.getValue("scancode").jsonPrimitive.int,
        )

        "text" -> UplinkMessage.Text(f.getValue("text").jsonPrimitive.content)

        "quality" -> UplinkMessage.Quality(
            preset = f.getValue("preset").jsonPrimitive.int,
            encoder = f.getValue("encoder").jsonPrimitive.int,
        )

        "hello" -> UplinkMessage.Hello(
            proto = f.getValue("proto").jsonPrimitive.int,
            mode = f.getValue("mode").jsonPrimitive.int,
            preset = f.getValue("preset").jsonPrimitive.int,
            encoder = f.getValue("encoder").jsonPrimitive.int,
            viewW = f.getValue("view_w").jsonPrimitive.int,
            viewH = f.getValue("view_h").jsonPrimitive.int,
        )

        "keyframe_request" -> UplinkMessage.KeyframeRequest

        "ping" -> UplinkMessage.Ping(f.getValue("client_time").jsonPrimitive.long)

        "lease" -> UplinkMessage.Lease(f.getValue("act").jsonPrimitive.int)

        "action" -> UplinkMessage.Action(
            reqId = f.getValue("req_id").jsonPrimitive.int,
            action = f.getValue("action").jsonPrimitive.int,
        )

        "macro" -> UplinkMessage.Macro(
            act = f.getValue("act").jsonPrimitive.int,
            reqId = f.getValue("req_id").jsonPrimitive.int,
            name = f.getValue("name").jsonPrimitive.content,
        )

        else -> error("Unsupported uplink vector type: $type")
    }

    private fun verifyDownlink(name: String, type: String, f: JsonObject, msg: DownlinkMessage) {
        when (type) {
            "config" -> {
                val c = msg as DownlinkMessage.Config
                assertEquals(name, f.getValue("width").jsonPrimitive.int, c.width)
                assertEquals(name, f.getValue("height").jsonPrimitive.int, c.height)
                assertEquals(name, f.getValue("fps").jsonPrimitive.int, c.fps)
                assertEquals(name, f.getValue("codec").jsonPrimitive.content, c.codec)
                assertArrayEquals(name, f.getValue("annexb_hex").jsonPrimitive.content.hexToBytes(), c.annexB)
            }

            "idr" -> {
                val idr = msg as DownlinkMessage.Idr
                assertEquals(name, f.getValue("pts_us").jsonPrimitive.long, idr.ptsUs)
                assertArrayEquals(name, f.getValue("annexb_hex").jsonPrimitive.content.hexToBytes(), idr.annexB)
            }

            "p_frame" -> {
                val p = msg as DownlinkMessage.PFrame
                assertEquals(name, f.getValue("pts_us").jsonPrimitive.long, p.ptsUs)
                assertArrayEquals(name, f.getValue("annexb_hex").jsonPrimitive.content.hexToBytes(), p.annexB)
            }

            "stats" -> {
                val s = msg as DownlinkMessage.Stats
                assertEquals(name, f.getValue("fps_x10").jsonPrimitive.int, s.fpsX10)
                assertEquals(name, f.getValue("bitrate_kbps").jsonPrimitive.long, s.bitrateKbps)
                assertEquals(name, f.getValue("dropped").jsonPrimitive.long, s.dropped)
                assertEquals(name, f.getValue("encoder").jsonPrimitive.int, s.encoder)
                assertEquals(name, f.getValue("viewers").jsonPrimitive.int, s.viewers)
            }

            "server_hello" -> {
                val h = msg as DownlinkMessage.ServerHello
                assertEquals(name, f.getValue("proto").jsonPrimitive.int, h.proto)
                assertEquals(name, f.getValue("result").jsonPrimitive.int, h.result)
                assertEquals(name, f.getValue("lease").jsonPrimitive.int, h.lease)
                assertEquals(name, f.getValue("preset").jsonPrimitive.int, h.preset)
                assertEquals(name, f.getValue("encoder").jsonPrimitive.int, h.encoder)
                assertEquals(name, f.getValue("width").jsonPrimitive.int, h.width)
                assertEquals(name, f.getValue("height").jsonPrimitive.int, h.height)
            }

            "status" -> {
                val st = msg as DownlinkMessage.Status
                assertEquals(name, f.getValue("code").jsonPrimitive.int, st.code)
                assertEquals(name, f.getValue("arg").jsonPrimitive.long, st.arg)
            }

            "pong" -> {
                val p = msg as DownlinkMessage.Pong
                assertEquals(name, f.getValue("client_time").jsonPrimitive.long, p.clientTime)
            }

            "action_result" -> {
                val ar = msg as DownlinkMessage.ActionResult
                assertEquals(name, f.getValue("req_id").jsonPrimitive.int, ar.reqId)
                assertEquals(name, f.getValue("result").jsonPrimitive.int, ar.result)
            }

            else -> error("Unsupported downlink vector type: $type")
        }
    }

    private fun String.hexToBytes(): ByteArray {
        val clean = this.lowercase()
        if (clean.isEmpty()) return ByteArray(0)
        return ByteArray(clean.length / 2) { i ->
            clean.substring(i * 2, i * 2 + 2).toInt(16).toByte()
        }
    }

    private fun ByteArray.toHex(): String = joinToString("") { "%02x".format(it) }

    @Test
    fun longTextIsSplitBetweenCharacters() {
        val text = "a" + "ệ".repeat(400) + "😀".repeat(100)
        val parts = BinaryCodec.splitText(text)
        assertEquals(text, parts.joinToString(""))
        assertTrue(parts.all { it.toByteArray().size in 1..1024 && !it.last().isHighSurrogate() })
        assertEquals(emptyList<String>(), BinaryCodec.splitText(""))
    }
}
