package com.myldremote

import com.myldremote.domain.ErrorCodes
import com.myldremote.domain.QualityState
import org.junit.Assert.assertEquals
import org.junit.Test

class QualityStateTest {
    private val start = QualityState(1).onConfirmed(2)

    @Test
    fun refusalGoesBackToTheConfirmedQuality() {
        val chosen = start.onChosen(4)
        assertEquals(4, chosen.shown)
        for (code in listOf(ErrorCodes.FORBIDDEN, ErrorCodes.LEASE_HELD_BY_OTHER, ErrorCodes.RATE_LIMITED)) {
            assertEquals(2, chosen.onStatus(code, 0).shown)
        }
    }

    @Test
    fun acceptedChangeIsTheNewConfirmedQuality() {
        val changed = start.onChosen(4).onStatus(ErrorCodes.QUALITY_CHANGED, 0x0402)
        assertEquals(4, changed.confirmed)
        val refused = changed.onChosen(0).onStatus(ErrorCodes.FORBIDDEN, 0)
        assertEquals(4, refused.shown)
    }

    @Test
    fun otherStatusesKeepTheChoice() {
        val chosen = start.onChosen(4)
        assertEquals(chosen, chosen.onStatus(ErrorCodes.LEASE_GRANTED, 0))
    }
}
