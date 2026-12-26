package com.myldremote.ui.theme

import androidx.activity.compose.LocalActivity
import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.autofill.ContentType
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.contentType
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat

val PanelShape = RoundedCornerShape(6.dp)
val ControlShape = RoundedCornerShape(4.dp)
val ControlSize = 48.dp

enum class ButtonLook {
    NORMAL,
    PRIMARY,

    /** On a page background instead of on a panel. */
    KEY,
}

@Composable
private fun ButtonBox(
    onClick: () -> Unit,
    look: ButtonLook,
    enabled: Boolean,
    modifier: Modifier,
    content: @Composable BoxScope.(ink: Color) -> Unit,
) {
    val colors = LdrColors
    val interaction = remember { MutableInteractionSource() }
    val pressed by interaction.collectIsPressedAsState()
    val (background, ink) = when {
        !enabled -> colors.n2 to colors.n3
        pressed -> colors.a3 to colors.n1
        look == ButtonLook.PRIMARY -> colors.a2 to colors.n1
        look == ButtonLook.KEY -> colors.n1 to colors.a3
        else -> colors.a1 to colors.a3
    }
    Box(
        modifier = modifier
            .alpha(if (enabled) 1f else 0.5f)
            .clip(ControlShape)
            .background(background)
            .clickable(interaction, indication = null, enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
        content = { content(ink) },
    )
}

@Composable
fun LdrButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    look: ButtonLook = ButtonLook.NORMAL,
    enabled: Boolean = true,
) = ButtonBox(onClick, look, enabled, modifier.heightIn(min = ControlSize)) { ink ->
    Text(text, Modifier.padding(horizontal = 14.dp, vertical = 4.dp), color = ink, style = LdrType.BodyBold)
}

/** [label] says what the button does, for people who do not see the icon. */
@Composable
fun LdrIconButton(
    @DrawableRes icon: Int,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    look: ButtonLook = ButtonLook.NORMAL,
    enabled: Boolean = true,
) = ButtonBox(onClick, look, enabled, modifier.size(ControlSize)) { ink ->
    Icon(painterResource(icon), contentDescription = label, tint = ink)
}

@Composable
fun LdrField(
    label: String,
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    hint: String? = null,
    secret: Boolean = false,
    autofill: ContentType? = null,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    fieldModifier: Modifier = Modifier,
) {
    val colors = LdrColors
    val interaction = remember { MutableInteractionSource() }
    val focused by interaction.collectIsFocusedAsState()
    Column(modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, style = LdrType.MicroBold, color = colors.n3)
        BasicTextField(
            value = value,
            onValueChange = onValueChange,
            enabled = enabled,
            singleLine = true,
            textStyle = LdrType.Body.copy(color = colors.n3),
            cursorBrush = SolidColor(colors.a2),
            keyboardOptions = keyboardOptions,
            keyboardActions = keyboardActions,
            visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
            interactionSource = interaction,
            modifier = fieldModifier
                .fillMaxWidth()
                .semantics {
                    contentDescription = label
                    if (autofill != null) contentType = autofill
                },
            decorationBox = { text ->
                Box(
                    modifier = Modifier
                        .alpha(if (enabled) 1f else 0.7f)
                        .heightIn(min = ControlSize)
                        .background(if (enabled) colors.n1 else colors.n2, ControlShape)
                        .border(if (focused) 2.dp else 1.dp, if (focused) colors.a2 else colors.n3, ControlShape)
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                    contentAlignment = Alignment.CenterStart,
                ) { text() }
            },
        )
        if (hint != null) Text(hint, style = LdrType.Micro, color = colors.n3)
    }
}

/** Something the user should notice. Screen readers say it when it appears. */
@Composable
fun LdrMessage(text: String, modifier: Modifier = Modifier) = Text(
    text = text,
    style = LdrType.BodyBold,
    color = LdrColors.a3,
    modifier = modifier.semantics { liveRegion = LiveRegionMode.Polite },
)

/**
 * Room for things side by side. Asks for the window, not the phone, because split screen makes it small,
 * and not for the space above the keyboard, which would change the layout while typing.
 */
@Composable
fun isWideWindow(): Boolean {
    val window = LocalWindowInfo.current.containerSize
    return window.width > window.height && with(LocalDensity.current) { window.width.toDp() } >= 600.dp
}

/** Keeps the icons of the system bars readable on what the current screen draws below them. */
@Composable
fun SystemBarIcons(bottomIsDark: Boolean = false) {
    val view = LocalView.current
    val window = LocalActivity.current?.window ?: return
    val light = !isSystemInDarkTheme()
    // In landscape three buttons stand at the side, where the page is.
    val barAtBottom = WindowInsets.navigationBars.getBottom(LocalDensity.current) > 0
    SideEffect {
        WindowCompat.getInsetsController(window, view).apply {
            isAppearanceLightStatusBars = light
            isAppearanceLightNavigationBars = light && !(bottomIsDark && barAtBottom)
        }
    }
}
