package com.myldremote

import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.LeaseMode
import com.myldremote.domain.LeaseState
import com.myldremote.domain.endsTouchGesture
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LeaseStateTest {

    @Test
    fun leaseDrivenStrictlyByServerHelloAndStatus() {
        var state = LeaseState()
        assertEquals(LeaseMode.VIEW_ONLY, state.mode)
        assertFalse(state.canControl)

        // ServerHello with lease=0 stays VIEW_ONLY
        state = state.onServerHello(leaseFlag = 0, result = ErrorCodes.OK)
        assertEquals(LeaseMode.VIEW_ONLY, state.mode)

        // Status LEASE_GRANTED switches to CONTROLLING
        state = state.onStatus(ErrorCodes.LEASE_GRANTED)
        assertEquals(LeaseMode.CONTROLLING, state.mode)
        assertTrue(state.canControl)

        // Unrelated status codes do not drop control
        state = state.onStatus(ErrorCodes.QUALITY_CHANGED)
        assertEquals(LeaseMode.CONTROLLING, state.mode)

        // Status LEASE_LOST switches back to VIEW_ONLY
        state = state.onStatus(ErrorCodes.LEASE_LOST)
        assertEquals(LeaseMode.VIEW_ONLY, state.mode)
        assertFalse(state.canControl)
    }

    @Test
    fun serverHelloWithLeaseFlagGrantsControlOnlyWhenOk() {
        val granted = LeaseState().onServerHello(leaseFlag = 1, result = ErrorCodes.OK)
        assertEquals(LeaseMode.CONTROLLING, granted.mode)

        val denied = LeaseState().onServerHello(leaseFlag = 1, result = ErrorCodes.LEASE_HELD_BY_OTHER)
        assertEquals(LeaseMode.VIEW_ONLY, denied.mode)

        val afterDisconnect = granted.onDisconnected()
        assertEquals(LeaseMode.VIEW_ONLY, afterDisconnect.mode)
    }

    @Test
    fun refusedOrLostLeaseEndsTheGesture() {
        assertTrue(endsTouchGesture(ErrorCodes.LEASE_HELD_BY_OTHER))
        assertTrue(endsTouchGesture(ErrorCodes.LEASE_LOST))
        assertFalse(endsTouchGesture(ErrorCodes.LEASE_GRANTED))
        assertFalse(endsTouchGesture(ErrorCodes.QUALITY_CHANGED))
    }
}
