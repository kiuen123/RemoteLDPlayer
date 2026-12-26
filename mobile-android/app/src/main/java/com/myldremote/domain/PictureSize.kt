package com.myldremote.domain

/** Size of the picture. Config is exact; the size in ServerHello only counts until the first Config. */
data class PictureSize(
    val width: Int,
    val height: Int,
    private val configured: Boolean = false,
) {
    fun onConnected(): PictureSize = copy(configured = false)

    fun onHello(width: Int, height: Int): PictureSize =
        if (configured || width <= 0 || height <= 0) this else PictureSize(width, height)

    fun onConfig(width: Int, height: Int): PictureSize =
        if (width <= 0 || height <= 0) this else PictureSize(width, height, configured = true)
}
