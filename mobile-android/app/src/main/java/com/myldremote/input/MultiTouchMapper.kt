package com.myldremote.input

import com.myldremote.data.BinaryCodec
import com.myldremote.data.UplinkMessage

data class VideoRect(
    val left: Float,
    val top: Float,
    val width: Float,
    val height: Float,
)

data class NormalizedPoint(
    val x: Float,
    val y: Float,
)

data class PointerSample(
    val pointerId: Int,
    val x: Float,
    val y: Float,
    val pressure: Int,
)

/**
 * Maps view coordinates into normalized [0, 1] coordinates relative to the
 * letterboxed video picture (never the black/neutral letterbox bars).
 * Tracks active pointers so every ended/cancelled gesture always releases all pointers.
 */
class MultiTouchMapper {
    private val activePointers = linkedSetOf<Int>()
    private val lastPositions = mutableMapOf<Int, NormalizedPoint>()

    fun computeVideoRect(
        viewWidth: Float,
        viewHeight: Float,
        videoWidth: Int,
        videoHeight: Int,
    ): VideoRect {
        if (viewWidth <= 0f || viewHeight <= 0f || videoWidth <= 0 || videoHeight <= 0) {
            return VideoRect(0f, 0f, viewWidth.coerceAtLeast(0f), viewHeight.coerceAtLeast(0f))
        }
        val viewAspect = viewWidth / viewHeight
        val videoAspect = videoWidth.toFloat() / videoHeight.toFloat()
        return if (viewAspect > videoAspect) {
            // Pillarbox: bars on left and right.
            val drawW = viewHeight * videoAspect
            val left = (viewWidth - drawW) / 2f
            VideoRect(left = left, top = 0f, width = drawW, height = viewHeight)
        } else {
            // Letterbox: bars on top and bottom.
            val drawH = viewWidth / videoAspect
            val top = (viewHeight - drawH) / 2f
            VideoRect(left = 0f, top = top, width = viewWidth, height = drawH)
        }
    }

    fun mapToNormalized(
        viewX: Float,
        viewY: Float,
        rect: VideoRect,
        clampOutside: Boolean = true,
    ): NormalizedPoint? {
        if (rect.width <= 0f || rect.height <= 0f) return null
        val nx = (viewX - rect.left) / rect.width
        val ny = (viewY - rect.top) / rect.height
        if (!nx.isFinite() || !ny.isFinite()) return null
        if (!clampOutside && (nx < 0f || nx > 1f || ny < 0f || ny > 1f)) {
            return null
        }
        return NormalizedPoint(
            x = nx.coerceIn(0f, 1f),
            y = ny.coerceIn(0f, 1f),
        )
    }

    fun onDown(sample: PointerSample, rect: VideoRect): UplinkMessage.Touch? {
        val pt = mapToNormalized(sample.x, sample.y, rect, clampOutside = false) ?: return null
        activePointers.add(sample.pointerId)
        lastPositions[sample.pointerId] = pt
        return UplinkMessage.Touch(
            act = BinaryCodec.TOUCH_DOWN,
            pointerId = sample.pointerId,
            x = pt.x,
            y = pt.y,
            pressure = sample.pressure.coerceIn(0, 0xFFFF),
        )
    }

    fun onMove(samples: List<PointerSample>, rect: VideoRect): List<UplinkMessage.Touch> =
        samples.mapNotNull { sample ->
            if (sample.pointerId !in activePointers) return@mapNotNull null
            val pt = mapToNormalized(sample.x, sample.y, rect, clampOutside = true) ?: return@mapNotNull null
            lastPositions[sample.pointerId] = pt
            UplinkMessage.Touch(
                act = BinaryCodec.TOUCH_MOVE,
                pointerId = sample.pointerId,
                x = pt.x,
                y = pt.y,
                pressure = sample.pressure.coerceIn(0, 0xFFFF),
            )
        }

    fun onUp(sample: PointerSample, rect: VideoRect): UplinkMessage.Touch? {
        if (!activePointers.remove(sample.pointerId)) return null
        val pt = mapToNormalized(sample.x, sample.y, rect, clampOutside = true)
            ?: lastPositions[sample.pointerId]
            ?: NormalizedPoint(0f, 0f)
        lastPositions.remove(sample.pointerId)
        return UplinkMessage.Touch(
            act = BinaryCodec.TOUCH_UP,
            pointerId = sample.pointerId,
            x = pt.x,
            y = pt.y,
            pressure = 0,
        )
    }

    /**
     * Releases every currently active pointer with TOUCH_UP or TOUCH_CANCEL.
     */
    fun releaseAll(cancel: Boolean): List<UplinkMessage.Touch> {
        val act = if (cancel) BinaryCodec.TOUCH_CANCEL else BinaryCodec.TOUCH_UP
        val messages = activePointers.map { id ->
            val pt = lastPositions[id] ?: NormalizedPoint(0f, 0f)
            UplinkMessage.Touch(
                act = act,
                pointerId = id,
                x = pt.x,
                y = pt.y,
                pressure = 0,
            )
        }
        activePointers.clear()
        lastPositions.clear()
        return messages
    }

    fun activePointerIds(): Set<Int> = activePointers.toSet()
}
