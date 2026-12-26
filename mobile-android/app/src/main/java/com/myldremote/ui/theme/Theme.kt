package com.myldremote.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.sp

/** Two colours, three shades each, plus role tokens. Same names and values as web-client/src/styles.css. */
@Immutable
data class LdrPalette(
    val n1: Color,
    val n2: Color,
    val n3: Color,
    val a1: Color,
    val a2: Color,
    val a3: Color,
    val sideBg: Color,
    val sideInk: Color,
    val screen: Color,
    val screenInk: Color,
)

private val Light = LdrPalette(
    n1 = Color(0xFFF7F8FA),
    n2 = Color(0xFFE8EDF2),
    n3 = Color(0xFF18222F),
    a1 = Color(0xFFE8F0FE),
    a2 = Color(0xFF1D4ED8),
    a3 = Color(0xFF102A71),
    sideBg = Color(0xFF102A71),
    sideInk = Color(0xFFF7F8FA),
    screen = Color(0xFF18222F),
    screenInk = Color(0xFFF7F8FA),
)

private val Dark = LdrPalette(
    n1 = Color(0xFF1A2532),
    n2 = Color(0xFF101822),
    n3 = Color(0xFFE8EDF2),
    a1 = Color(0xFF22345A),
    a2 = Color(0xFF7DA6FF),
    a3 = Color(0xFFC9DAFF),
    sideBg = Color(0xFF1A2532),
    sideInk = Color(0xFFE8EDF2),
    screen = Color(0xFF101822),
    screenInk = Color(0xFFE8EDF2),
)

private val LocalPalette = staticCompositionLocalOf { Light }

val LdrColors: LdrPalette
    @Composable @ReadOnlyComposable
    get() = LocalPalette.current

/** Four text sizes, two weights. */
object LdrType {
    val Micro = style(12, 17, FontWeight.Normal)
    val MicroBold = style(12, 17, FontWeight.Bold)
    val Body = style(15, 22, FontWeight.Normal)
    val BodyBold = style(15, 22, FontWeight.Bold)
    val Title = style(20, 26, FontWeight.Bold)
    val Hero = style(32, 40, FontWeight.Bold)

    private fun style(size: Int, line: Int, weight: FontWeight) = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = weight,
        fontSize = size.sp,
        lineHeight = line.sp,
    )
}

@Composable
fun MyLDRemoteTheme(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val palette = if (dark) Dark else Light
    // Material only draws the text selection; everything else takes the palette.
    val scheme = if (dark) darkColorScheme(primary = palette.a2) else lightColorScheme(primary = palette.a2)
    CompositionLocalProvider(LocalPalette provides palette) {
        MaterialTheme(colorScheme = scheme, content = content)
    }
}
