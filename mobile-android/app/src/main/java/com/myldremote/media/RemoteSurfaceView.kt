package com.myldremote.media

import android.annotation.SuppressLint
import android.view.MotionEvent
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.widget.FrameLayout
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.viewinterop.AndroidView
import com.myldremote.data.UplinkMessage
import com.myldremote.input.MultiTouchMapper
import com.myldremote.input.PointerSample

/**
 * Hosts a letterboxed SurfaceView backed by HardwareVideoDecoder.
 * Multi-touch coordinates are normalized against the rendered video picture
 * (excluding letterbox/pillarbox bars).
 */
@SuppressLint("ClickableViewAccessibility")
@Composable
fun RemoteSurfaceView(
    videoWidth: Int,
    videoHeight: Int,
    canTouch: Boolean,
    mapper: MultiTouchMapper,
    onSurfaceAvailable: (Surface) -> Unit,
    onSurfaceDestroyed: (Surface) -> Unit,
    onTouchMessages: (List<UplinkMessage.Touch>) -> Unit,
    modifier: Modifier = Modifier,
) {
    var size by remember { mutableStateOf(IntSize.Zero) }

    AndroidView(
        modifier = modifier.onSizeChanged { size = it },
        factory = { context ->
            val container = FrameLayout(context)
            val surfaceView = SurfaceView(context).apply {
                keepScreenOn = true
                holder.addCallback(object : SurfaceHolder.Callback {
                    override fun surfaceCreated(holder: SurfaceHolder) {
                        onSurfaceAvailable(holder.surface)
                    }

                    override fun surfaceChanged(
                        holder: SurfaceHolder,
                        format: Int,
                        width: Int,
                        height: Int,
                    ) {
                        // Surface size changes are handled by layout letterboxing.
                    }

                    override fun surfaceDestroyed(holder: SurfaceHolder) {
                        val released = mapper.releaseAll(cancel = true)
                        if (released.isNotEmpty()) onTouchMessages(released)
                        onSurfaceDestroyed(holder.surface)
                    }
                })
            }
            container.addView(
                surfaceView,
                FrameLayout.LayoutParams(
                    FrameLayout.LayoutParams.MATCH_PARENT,
                    FrameLayout.LayoutParams.MATCH_PARENT,
                ),
            )
            container
        },
        update = { container ->
            val surfaceView = container.getChildAt(0) as SurfaceView
            val w = size.width
            val h = size.height
            if (w > 0 && h > 0 && videoWidth > 0 && videoHeight > 0) {
                val rect = mapper.computeVideoRect(w.toFloat(), h.toFloat(), videoWidth, videoHeight)
                val lp = surfaceView.layoutParams as FrameLayout.LayoutParams
                val targetW = rect.width.toInt().coerceAtLeast(1)
                val targetH = rect.height.toInt().coerceAtLeast(1)
                val targetLeft = rect.left.toInt().coerceAtLeast(0)
                val targetTop = rect.top.toInt().coerceAtLeast(0)
                if (lp.width != targetW || lp.height != targetH || lp.leftMargin != targetLeft || lp.topMargin != targetTop) {
                    lp.width = targetW
                    lp.height = targetH
                    lp.leftMargin = targetLeft
                    lp.topMargin = targetTop
                    surfaceView.layoutParams = lp
                }
            }

            if (!canTouch) {
                val released = mapper.releaseAll(cancel = true)
                if (released.isNotEmpty()) onTouchMessages(released)
            }

            container.setOnTouchListener { v, event ->
                if (!canTouch) {
                    return@setOnTouchListener true
                }
                val rect = mapper.computeVideoRect(
                    viewWidth = v.width.toFloat(),
                    viewHeight = v.height.toFloat(),
                    videoWidth = videoWidth.coerceAtLeast(1),
                    videoHeight = videoHeight.coerceAtLeast(1),
                )
                val out = mutableListOf<UplinkMessage.Touch>()
                when (event.actionMasked) {
                    MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                        val idx = event.actionIndex
                        val sample = PointerSample(
                            pointerId = event.getPointerId(idx),
                            x = event.getX(idx),
                            y = event.getY(idx),
                            pressure = (event.getPressure(idx).coerceIn(0f, 1f) * 65535f).toInt(),
                        )
                        mapper.onDown(sample, rect)?.let { out.add(it) }
                    }

                    MotionEvent.ACTION_MOVE -> {
                        val samples = (0 until event.pointerCount).map { i ->
                            PointerSample(
                                pointerId = event.getPointerId(i),
                                x = event.getX(i),
                                y = event.getY(i),
                                pressure = (event.getPressure(i).coerceIn(0f, 1f) * 65535f).toInt(),
                            )
                        }
                        out.addAll(mapper.onMove(samples, rect))
                    }

                    MotionEvent.ACTION_POINTER_UP -> {
                        val idx = event.actionIndex
                        val sample = PointerSample(
                            pointerId = event.getPointerId(idx),
                            x = event.getX(idx),
                            y = event.getY(idx),
                            pressure = 0,
                        )
                        mapper.onUp(sample, rect)?.let { out.add(it) }
                    }

                    MotionEvent.ACTION_UP -> {
                        val idx = event.actionIndex
                        val sample = PointerSample(
                            pointerId = event.getPointerId(idx),
                            x = event.getX(idx),
                            y = event.getY(idx),
                            pressure = 0,
                        )
                        mapper.onUp(sample, rect)?.let { out.add(it) }
                        // Guarantee no dangling pointers after gesture completion.
                        out.addAll(mapper.releaseAll(cancel = false))
                    }

                    MotionEvent.ACTION_CANCEL -> {
                        out.addAll(mapper.releaseAll(cancel = true))
                    }
                }
                if (out.isNotEmpty()) {
                    onTouchMessages(out)
                }
                true
            }
        },
    )
}
