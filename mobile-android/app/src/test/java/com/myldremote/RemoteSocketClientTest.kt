package com.myldremote

import com.myldremote.data.BinaryCodec
import com.myldremote.data.HostApi
import com.myldremote.data.InMemoryTokenStore
import com.myldremote.data.RemoteSocketClient
import com.myldremote.data.SocketConnectionState
import com.myldremote.data.UplinkMessage
import com.myldremote.domain.AuthTokens
import com.myldremote.domain.ConnectRefusal
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.decodeHex
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class RemoteSocketClientTest {

    private class FakeSocket(private val request: Request) : WebSocket {
        @Volatile
        var closed = false

        override fun request() = request
        override fun queueSize() = 0L
        override fun send(text: String) = !closed
        override fun send(bytes: ByteString) = !closed
        override fun close(code: Int, reason: String?): Boolean {
            closed = true
            return true
        }

        override fun cancel() {
            closed = true
        }
    }

    private class FakeSockets : WebSocket.Factory {
        val opened = CopyOnWriteArrayList<FakeSocket>()
        var hello: ByteString? = null

        override fun newWebSocket(request: Request, listener: WebSocketListener): WebSocket {
            val socket = FakeSocket(request)
            opened.add(socket)
            listener.onOpen(socket, response(request, 101))
            hello?.let { listener.onMessage(socket, it) }
            return socket
        }
    }

    private val sockets = FakeSockets()
    private var client: RemoteSocketClient? = null

    /** [answer] gets the number of the ticket request, from 1, and returns the HTTP status. */
    private fun client(answer: (Int) -> Int): RemoteSocketClient {
        val calls = AtomicInteger()
        val http = OkHttpClient.Builder()
            .addInterceptor { chain -> response(chain.request(), answer(calls.incrementAndGet())) }
            .build()
        val api = HostApi(InMemoryTokenStore(AuthTokens("a", "r")), { "https://host.test" }, false, http)
        return RemoteSocketClient(
            hostApi = api,
            instanceId = "1",
            helloProvider = { UplinkMessage.Hello(BinaryCodec.PROTOCOL_VERSION, 0, 1, 0, 1280, 720) },
            onVideoMessage = {},
            webSocketFactory = sockets,
        ).also { client = it }
    }

    private fun RemoteSocketClient.await(state: SocketConnectionState) = runBlocking {
        withTimeout(5_000) { connectionState.first { it == state } }
    }

    @After
    fun stop() {
        client?.stop()
    }

    private fun oldRequestLeavesNewConnectionAlone(finishOld: () -> Int) {
        val oldAsked = CountDownLatch(1)
        val oldMayEnd = CountDownLatch(1)
        val client = client { call ->
            if (call == 1) {
                oldAsked.countDown()
                oldMayEnd.await(5, TimeUnit.SECONDS)
                finishOld()
            } else {
                200
            }
        }
        client.start()
        assertTrue(oldAsked.await(5, TimeUnit.SECONDS))
        client.stop()
        client.start()
        client.await(SocketConnectionState.Connected)

        oldMayEnd.countDown()
        Thread.sleep(300)

        assertEquals(SocketConnectionState.Connected, client.connectionState.value)
        assertEquals(1, sockets.opened.size)
        assertFalse(sockets.opened[0].closed)
        assertTrue(client.send(UplinkMessage.KeyframeRequest))
    }

    @Test
    fun lateTicketOfAStoppedRunIsIgnored() = oldRequestLeavesNewConnectionAlone { 200 }

    @Test
    fun lateFailureOfAStoppedRunIsIgnored() = oldRequestLeavesNewConnectionAlone { throw IOException("late") }

    @Test
    fun lateRefusalOfAStoppedRunIsIgnored() = oldRequestLeavesNewConnectionAlone { 403 }

    @Test
    fun stopClosesTheSocketAndStartOpensANewOne() {
        val client = client { 200 }
        client.start()
        client.await(SocketConnectionState.Connected)
        client.stop()
        assertEquals(SocketConnectionState.Disconnected, client.connectionState.value)
        assertTrue(sockets.opened[0].closed)
        assertFalse(client.send(UplinkMessage.KeyframeRequest))
        client.start()
        client.await(SocketConnectionState.Connected)
        assertEquals(2, sockets.opened.size)
    }

    @Test
    fun finalRefusalIsNotRetried() {
        val calls = AtomicInteger()
        val client = client {
            calls.incrementAndGet()
            403
        }
        client.start()
        client.await(SocketConnectionState.Refused(ConnectRefusal.FORBIDDEN))
        Thread.sleep(2_500) // longer than the first back-off
        assertEquals(1, calls.get())
        assertEquals(SocketConnectionState.Refused(ConnectRefusal.FORBIDDEN), client.connectionState.value)
    }

    @Test
    fun otherProtocolVersionIsNotRetried() {
        val calls = AtomicInteger()
        // ServerHello: 13-byte header, then proto 2, result 10 (PROTOCOL_VERSION) and seven more bytes.
        sockets.hello = ("06" + "00".repeat(8) + "0000000b" + "0002000a" + "00".repeat(7)).decodeHex()
        val client = client {
            calls.incrementAndGet()
            200
        }
        client.start()
        client.await(SocketConnectionState.Refused(ConnectRefusal.PROTOCOL_VERSION))
        Thread.sleep(2_500) // longer than the first back-off
        assertEquals(1, calls.get())
        assertTrue(sockets.opened.single().closed)
    }

    private companion object {
        fun response(request: Request, status: Int): Response = Response.Builder()
            .request(request)
            .protocol(Protocol.HTTP_1_1)
            .code(status)
            .message("")
            .body("""{"ticket":"t","expires_in":30}""".toResponseBody())
            .build()
    }
}
