package com.myldremote.data

import android.os.SystemClock
import com.myldremote.domain.ConnectRefusal
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.TicketFailures
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import okio.ByteString.Companion.toByteString
import java.util.concurrent.TimeUnit

sealed interface SocketConnectionState {
    data object Disconnected : SocketConnectionState
    data object Connecting : SocketConnectionState
    data object Connected : SocketConnectionState
    data class Reconnecting(val attempt: Int) : SocketConnectionState

    /** Final: no more attempts until the client is started again. */
    data class Refused(val reason: ConnectRefusal) : SocketConnectionState
}

/**
 * Manages one binary WebSocket session for a remote LDPlayer instance.
 * Sends Hello immediately after open, Ping every 5s, and reconnects with
 * bounded exponential backoff while started, until the host refuses for good.
 */
class RemoteSocketClient(
    private val hostApi: HostApi,
    private val instanceId: String,
    private val helloProvider: () -> UplinkMessage.Hello,
    private val onVideoMessage: (DownlinkMessage) -> Unit,
    private val webSocketFactory: WebSocket.Factory = hostApi.okHttpClient.newBuilder()
        .readTimeout(0, TimeUnit.MILLISECONDS)
        // A host that vanished without closing fails the socket, which starts a reconnect.
        .pingInterval(10, TimeUnit.SECONDS)
        .build(),
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _connectionState = MutableStateFlow<SocketConnectionState>(SocketConnectionState.Disconnected)
    val connectionState: StateFlow<SocketConnectionState> = _connectionState.asStateFlow()

    private val _rttMs = MutableStateFlow<Long?>(null)
    val rttMs: StateFlow<Long?> = _rttMs.asStateFlow()

    private val _events = MutableSharedFlow<DownlinkMessage>(extraBufferCapacity = 64)
    val events: SharedFlow<DownlinkMessage> = _events.asSharedFlow()

    /** One start(), until its stop(). Whatever outlives its stop() is no longer [current]. */
    private class Run {
        @Volatile
        var socket: WebSocket? = null
        var job: Job? = null

        /** Set when the host answers Hello with a refusal that no retry can change. */
        @Volatile
        var refusal: ConnectRefusal? = null
    }

    private val lock = Any()

    @Volatile
    private var current: Run? = null

    private val ticketFailures = TicketFailures()

    fun start() {
        synchronized(lock) {
            if (current != null) return
            val run = Run()
            current = run
            _connectionState.value = SocketConnectionState.Connecting
            run.job = scope.launch { connectLoop(run) }
        }
    }

    fun stop() {
        synchronized(lock) {
            val run = current ?: return
            current = null
            run.job?.cancel()
            run.socket?.close(1000, "client_stop")
            _connectionState.value = SocketConnectionState.Disconnected
            _rttMs.value = null
        }
    }

    fun send(msg: UplinkMessage): Boolean {
        val ws = current?.socket ?: return false
        return ws.sendMessage(msg)
    }

    private fun WebSocket.sendMessage(msg: UplinkMessage): Boolean = try {
        val bytes = BinaryCodec.encodeUplink(msg)
        send(bytes.toByteString(0, bytes.size))
    } catch (_: Exception) {
        false
    }

    /** Runs [block] only while [run] is the current one; stop() cannot come in between. */
    private inline fun ifCurrent(run: Run, block: () -> Unit): Boolean = synchronized(lock) {
        if (current !== run) return@synchronized false
        block()
        true
    }

    private suspend fun connectLoop(run: Run) {
        var attempt = 0
        while (true) {
            ifCurrent(run) {
                _connectionState.value = if (attempt == 0) {
                    SocketConnectionState.Connecting
                } else {
                    SocketConnectionState.Reconnecting(attempt)
                }
            }

            val url = try {
                hostApi.buildWebSocketUrl(instanceId, hostApi.requestWsTicket(instanceId).ticket)
            } catch (e: Exception) {
                // A cancelled request can end with any exception, not just CancellationException.
                currentCoroutineContext().ensureActive()
                val refusal = ticketFailures.onFailure(e, SystemClock.elapsedRealtime())
                if (refusal != null) {
                    ifCurrent(run) { _connectionState.value = SocketConnectionState.Refused(refusal) }
                    return
                }
                null
            }

            // A socket that closes at once was refused (for example no free slot): keep backing off.
            val stable = url != null && runSocket(run, url)
            run.refusal?.let { refusal ->
                ifCurrent(run) { _connectionState.value = SocketConnectionState.Refused(refusal) }
                return
            }
            if (stable) attempt = 0 else attempt += 1

            val backoffMs = (1000L shl attempt.coerceAtMost(4)).coerceAtMost(15_000L)
            ifCurrent(run) {
                _connectionState.value = SocketConnectionState.Reconnecting(attempt.coerceAtLeast(1))
            }
            delay(backoffMs)
        }
    }

    /** Holds one socket until it ends. Returns whether it stayed open for a while. */
    private suspend fun runSocket(run: Run, url: String): Boolean {
        val opened = CompletableDeferred<Boolean>()
        val closed = CompletableDeferred<Unit>()
        val listener = SessionListener(run, opened, closed)

        var created: WebSocket? = null
        val started = ifCurrent(run) {
            created = webSocketFactory.newWebSocket(Request.Builder().url(url).build(), listener)
            run.socket = created
        }
        val ws = created
        if (!started || ws == null) throw CancellationException("stopped")

        try {
            if (!opened.await()) return false
            ticketFailures.onConnected()
            val openedAt = SystemClock.elapsedRealtime()
            coroutineScope {
                val ping = launch {
                    while (true) {
                        ws.sendMessage(UplinkMessage.Ping(SystemClock.elapsedRealtime()))
                        delay(PING_INTERVAL_MS)
                    }
                }
                closed.await()
                ping.cancel()
            }
            return SystemClock.elapsedRealtime() - openedAt > STABLE_MS
        } finally {
            run.socket = null
            ws.close(1000, "client_stop")
        }
    }

    private inner class SessionListener(
        private val run: Run,
        private val opened: CompletableDeferred<Boolean>,
        private val closed: CompletableDeferred<Unit>,
    ) : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            val accepted = ifCurrent(run) {
                webSocket.sendMessage(helloProvider())
                _connectionState.value = SocketConnectionState.Connected
            }
            if (!accepted) webSocket.close(1000, "background")
            opened.complete(accepted)
        }

        override fun onMessage(webSocket: WebSocket, bytes: ByteString) {
            if (current !== run) return
            val msg = try {
                BinaryCodec.decodeDownlink(bytes.toByteArray())
            } catch (_: ProtocolException) {
                return
            }
            when (msg) {
                is DownlinkMessage.Config,
                is DownlinkMessage.Idr,
                is DownlinkMessage.PFrame,
                -> onVideoMessage(msg)

                is DownlinkMessage.Pong -> {
                    val now = SystemClock.elapsedRealtime()
                    if (msg.clientTime in 1..now) {
                        ifCurrent(run) { _rttMs.value = now - msg.clientTime }
                    }
                }

                is DownlinkMessage.Unknown -> Unit

                is DownlinkMessage.ServerHello -> {
                    if (msg.result == ErrorCodes.PROTOCOL_VERSION) {
                        run.refusal = ConnectRefusal.PROTOCOL_VERSION
                        closed.complete(Unit)
                    } else {
                        _events.tryEmit(msg)
                    }
                }

                else -> {
                    _events.tryEmit(msg)
                }
            }
        }

        override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
            webSocket.close(code, reason)
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = ended()

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = ended()

        private fun ended() {
            opened.complete(false)
            closed.complete(Unit)
        }
    }

    private companion object {
        const val PING_INTERVAL_MS = 5_000L
        const val STABLE_MS = 10_000L
    }
}
