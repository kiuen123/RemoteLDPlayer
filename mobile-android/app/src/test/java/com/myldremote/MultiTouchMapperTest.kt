package com.myldremote

import com.myldremote.data.BinaryCodec
import com.myldremote.input.MultiTouchMapper
import com.myldremote.input.PointerSample
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MultiTouchMapperTest {

    @Test
    fun letterboxTopBottomMapsRelativeToPicture() {
        val mapper = MultiTouchMapper()
        // View is 1000x1000 square, video is 16:9 (1280x720) -> drawH=562.5, top=218.75
        val rect = mapper.computeVideoRect(1000f, 1000f, 1280, 720)
        assertEquals(0f, rect.left, 0.01f)
        assertEquals(1000f, rect.width, 0.01f)
        assertEquals(562.5f, rect.height, 0.01f)
        assertEquals(218.75f, rect.top, 0.01f)

        // Touch in top letterbox bar is ignored for down
        assertNull(mapper.onDown(PointerSample(1, 500f, 100f, 1000), rect))

        // Touch at picture center -> (0.5, 0.5)
        val center = mapper.onDown(PointerSample(1, 500f, 500f, 32000), rect)
        assertNotNull(center)
        assertEquals(0.5f, center!!.x, 0.001f)
        assertEquals(0.5f, center.y, 0.001f)
    }

    @Test
    fun pillarboxLeftRightMapsRelativeToPicture() {
        val mapper = MultiTouchMapper()
        // View is 1920x720, video is 1280x720 -> drawW=1280, left=320
        val rect = mapper.computeVideoRect(1920f, 720f, 1280, 720)
        assertEquals(320f, rect.left, 0.01f)
        assertEquals(0f, rect.top, 0.01f)
        assertEquals(1280f, rect.width, 0.01f)
        assertEquals(720f, rect.height, 0.01f)

        // Left edge of picture is x=320 -> normalized 0.0
        val left = mapper.mapToNormalized(320f, 0f, rect, clampOutside = false)!!
        assertEquals(0f, left.x, 0.001f)
        assertEquals(0f, left.y, 0.001f)

        // Right edge of picture is x=1600 -> normalized 1.0
        val right = mapper.mapToNormalized(1600f, 720f, rect, clampOutside = false)!!
        assertEquals(1f, right.x, 0.001f)
        assertEquals(1f, right.y, 0.001f)

        // Inside left pillarbox bar -> null when not clamping, 0.0 when clamping
        assertNull(mapper.mapToNormalized(100f, 360f, rect, clampOutside = false))
        assertEquals(0f, mapper.mapToNormalized(100f, 360f, rect, clampOutside = true)!!.x, 0.001f)
    }

    @Test
    fun releaseAllSendsUpOrCancelForEveryActivePointer() {
        val mapper = MultiTouchMapper()
        val rect = mapper.computeVideoRect(1280f, 720f, 1280, 720)

        assertNotNull(mapper.onDown(PointerSample(10, 100f, 100f, 5000), rect))
        assertNotNull(mapper.onDown(PointerSample(20, 640f, 360f, 5000), rect))
        assertEquals(setOf(10, 20), mapper.activePointerIds())

        val cancelled = mapper.releaseAll(cancel = true)
        assertEquals(2, cancelled.size)
        assertTrue(cancelled.all { it.act == BinaryCodec.TOUCH_CANCEL })
        assertEquals(setOf(10, 20), cancelled.map { it.pointerId }.toSet())
        assertTrue(mapper.activePointerIds().isEmpty())

        // Repeat with normal UP release
        assertNotNull(mapper.onDown(PointerSample(30, 200f, 200f, 1000), rect))
        val released = mapper.releaseAll(cancel = false)
        assertEquals(1, released.size)
        assertEquals(BinaryCodec.TOUCH_UP, released[0].act)
        assertEquals(30, released[0].pointerId)
    }
}
