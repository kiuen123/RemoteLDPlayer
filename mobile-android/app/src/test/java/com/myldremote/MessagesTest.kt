package com.myldremote

import com.myldremote.domain.ApiException
import com.myldremote.domain.ErrorCodes
import com.myldremote.ui.codeTextId
import com.myldremote.ui.formatNumber
import com.myldremote.ui.hostIsOff
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MessagesTest {
    @Test
    fun codesHaveTheirOwnText() {
        assertEquals(R.string.code_lease_held_by_other, codeTextId(ErrorCodes.LEASE_HELD_BY_OTHER))
        assertEquals(R.string.code_protocol_version, codeTextId(ErrorCodes.PROTOCOL_VERSION))
        assertNull(codeTextId(999))
    }

    @Test
    fun onlySilenceAndProxyErrorsMeanThatTheHostIsOff() {
        assertTrue(hostIsOff(ApiException.NetworkError("refused")))
        assertTrue(hostIsOff(ApiException.HttpError(502, ErrorCodes.INTERNAL, "HTTP 502")))
        assertFalse(hostIsOff(ApiException.HttpError(503, ErrorCodes.CAPTURE_FAILED, "CAPTURE_FAILED")))
        assertFalse(hostIsOff(ApiException.HttpError(500, ErrorCodes.INTERNAL, "INTERNAL")))
    }

    @Test
    fun numbersAreVietnamese() {
        assertEquals("23,8", formatNumber(23.81))
        assertEquals("1.850", formatNumber(1850.0))
    }
}
