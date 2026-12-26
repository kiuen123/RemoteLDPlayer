package com.myldremote

import com.myldremote.domain.Instance
import com.myldremote.domain.InstanceFilter
import com.myldremote.domain.parseTimes
import com.myldremote.domain.runningFirst
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class InstanceListTest {
    private fun instance(index: Int, state: String, notifications: Int? = null) = Instance(
        id = "ld9:$index", profile = "ld9", index = index, name = "Máy $index", state = state,
        width = 1280, height = 720, viewers = 0, streaming = false, notifications = notifications,
    )

    private val list = listOf(
        instance(0, "stopped"),
        instance(1, "running", notifications = 0),
        instance(2, "queued"),
        instance(3, "running", notifications = 2),
        instance(4, "starting"),
    )

    private fun List<Instance>.numbers() = map { it.index }

    @Test
    fun runningMachinesComeFirstAndKeepTheirOrder() {
        assertEquals(listOf(1, 3, 2, 4, 0), list.runningFirst().numbers())
    }

    @Test
    fun filters() {
        fun shown(filter: InstanceFilter) = list.filter(filter.has).numbers()
        assertEquals(listOf(0, 1, 2, 3, 4), shown(InstanceFilter.ALL))
        assertEquals(listOf(1, 3), shown(InstanceFilter.RUNNING))
        assertEquals(listOf(2, 4), shown(InstanceFilter.OPENING))
        assertEquals(listOf(0), shown(InstanceFilter.STOPPED))
        assertEquals(listOf(3), shown(InstanceFilter.NOTIFIED))
    }

    @Test
    fun repeatCount() {
        assertEquals(0, parseTimes("0"))
        assertEquals(9999, parseTimes(" 9999 "))
        for (bad in listOf("", "10000", "-1", "1.5", "99999999999")) assertNull(parseTimes(bad))
    }
}
