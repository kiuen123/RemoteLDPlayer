package com.myldremote

import com.myldremote.domain.PictureSize
import org.junit.Assert.assertEquals
import org.junit.Test

class PictureSizeTest {
    private fun PictureSize.size() = width to height
    private val start = PictureSize(1280, 720)

    @Test
    fun lateHelloDoesNotReplaceTheSizeOfAConfig() {
        val configured = start.onConnected().onConfig(720, 1280)
        assertEquals(720 to 1280, configured.onHello(1280, 720).size())
        assertEquals(1920 to 1080, configured.onConfig(1920, 1080).size())
    }

    @Test
    fun helloCountsUntilTheFirstConfigOfAConnection() {
        assertEquals(640 to 360, start.onHello(640, 360).size())
        assertEquals(640 to 360, start.onConfig(720, 1280).onConnected().onHello(640, 360).size())
    }

    @Test
    fun emptySizesAreIgnored() {
        assertEquals(1280 to 720, start.onHello(0, 0).size())
        assertEquals(1280 to 720, start.onConfig(0, 720).size())
    }
}
