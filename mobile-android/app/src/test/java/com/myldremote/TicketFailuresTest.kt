package com.myldremote

import com.myldremote.domain.ApiException
import com.myldremote.domain.ConnectRefusal
import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.TicketFailures
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class TicketFailuresTest {
    private val grace = TicketFailures.NOT_FOUND_GRACE_MS

    private fun http(status: Int) = ApiException.HttpError(status, ErrorCodes.INTERNAL, "HTTP $status")

    @Test
    fun refusalsAreFinal() {
        val failures = TicketFailures()
        assertEquals(ConnectRefusal.SESSION_EXPIRED, failures.onFailure(ApiException.SessionExpired(), 0))
        assertEquals(ConnectRefusal.SESSION_EXPIRED, failures.onFailure(http(401), 0))
        assertEquals(ConnectRefusal.FORBIDDEN, failures.onFailure(http(403), 0))
        assertEquals(ConnectRefusal.NOT_FOUND, failures.onFailure(http(404), 0))
    }

    @Test
    fun temporaryFailuresAreRetried() {
        val failures = TicketFailures()
        assertNull(failures.onFailure(ApiException.NetworkError("down"), 0))
        assertNull(failures.onFailure(http(429), 0))
        assertNull(failures.onFailure(http(500), 0))
    }

    @Test
    fun notFoundAfterAConnectionIsRetriedForAWhile() {
        val failures = TicketFailures()
        failures.onConnected()
        assertNull(failures.onFailure(http(404), 1_000))
        assertNull(failures.onFailure(http(404), 1_000 + grace - 1))
        assertEquals(ConnectRefusal.NOT_FOUND, failures.onFailure(http(404), 1_000 + grace))
    }

    @Test
    fun anotherOutcomeStartsTheWaitAgain() {
        val failures = TicketFailures()
        failures.onConnected()
        assertNull(failures.onFailure(http(404), 0))
        assertNull(failures.onFailure(ApiException.NetworkError("down"), grace))
        assertNull(failures.onFailure(http(404), grace + 1))
        failures.onConnected()
        assertNull(failures.onFailure(http(404), 3 * grace))
    }
}
