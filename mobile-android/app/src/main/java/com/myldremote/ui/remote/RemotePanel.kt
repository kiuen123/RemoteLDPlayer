package com.myldremote.ui.remote

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringArrayResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.myldremote.R
import com.myldremote.domain.Instance
import com.myldremote.domain.Macro
import com.myldremote.domain.StreamPreset
import com.myldremote.domain.parseTimes
import com.myldremote.ui.formatNumber
import com.myldremote.ui.theme.ButtonLook
import com.myldremote.ui.theme.ControlShape
import com.myldremote.ui.theme.ControlSize
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrField
import com.myldremote.ui.theme.LdrIconButton
import com.myldremote.ui.theme.LdrMessage
import com.myldremote.ui.theme.LdrType

private const val FULL_HD_WIDTH = 1920

/** Everything about the machine except its picture and keys. */
@Composable
fun RemotePanel(
    session: RemoteSession,
    instance: Instance,
    canOperate: Boolean,
    connected: Boolean,
    onBack: () -> Unit,
    modifier: Modifier,
) {
    Column(
        modifier = modifier
            .background(LdrColors.n1)
            // Outside the scrolling, so that nothing passes below the buttons of the system.
            .windowInsetsPadding(WindowInsets.navigationBars.only(WindowInsetsSides.Bottom))
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(20.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            LdrIconButton(R.drawable.ic_arrow_left, stringResource(R.string.back_to_list), onBack)
            Column {
                Text(
                    text = instance.name,
                    style = LdrType.Title,
                    color = LdrColors.n3,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
                val control = when {
                    !canOperate -> R.string.view_only
                    session.lease.canControl -> R.string.control_mine
                    else -> R.string.control_none
                }
                Text(stringResource(control), style = LdrType.Micro, color = LdrColors.n3)
            }
        }
        session.message?.let { LdrMessage(it) }
        Numbers(session, connected)
        if (canOperate) {
            MacroSection(session, connected)
            TextSection(session, connected)
        }
        QualitySection(session, instance, canOperate, connected)
    }
}

@Composable
private fun Numbers(session: RemoteSession, connected: Boolean) {
    val rtt by session.client.rttMs.collectAsState()
    val none = stringResource(R.string.number_none)
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        val numbers = listOf(
            Triple(2f, R.string.number_fps, if (connected && session.hasPicture) session.fps.toString() else none),
            Triple(3f, R.string.number_rtt, rtt?.takeIf { connected }?.let { stringResource(R.string.value_ms, it) } ?: none),
            Triple(
                4f,
                R.string.number_bitrate,
                session.bitrateKbps?.let { stringResource(R.string.value_kbps, formatNumber(it.toDouble())) } ?: none,
            ),
        )
        for ((share, label, value) in numbers) {
            Column(Modifier.weight(share)) {
                Text(stringResource(label), style = LdrType.Micro, color = LdrColors.n3)
                Text(value, style = LdrType.BodyBold, color = LdrColors.n3)
            }
        }
    }
}

@Composable
private fun SectionTitle(text: String, modifier: Modifier = Modifier) =
    Text(text, modifier.semantics { heading() }, style = LdrType.BodyBold, color = LdrColors.n3)

@Composable
private fun MacroSection(session: RemoteSession, connected: Boolean) {
    val macros = session.macros
    val times = parseTimes(macros.timesInput)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            SectionTitle(stringResource(R.string.macro_title), Modifier.weight(1f))
            LdrIconButton(R.drawable.ic_refresh_cw, stringResource(R.string.macro_reload), macros::load)
        }
        macros.error?.let { LdrMessage(it) }
        val list = macros.list
        if (list.isNullOrEmpty()) {
            if (list != null || macros.error == null) {
                Text(
                    text = stringResource(if (list == null) R.string.macro_loading else R.string.macro_empty),
                    style = LdrType.Body,
                    color = LdrColors.n3,
                )
            }
            return@Column
        }
        LdrField(
            label = stringResource(R.string.macro_times),
            value = macros.timesInput,
            onValueChange = { text -> macros.timesInput = text.filter { it in '0'..'9' }.take(4) },
            enabled = !session.macroRunning,
            hint = if (times == null) stringResource(R.string.macro_times_invalid) else null,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Done),
        )
        for (macro in list) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
                LdrIconButton(
                    icon = R.drawable.ic_play,
                    label = stringResource(R.string.macro_run, macro.name),
                    onClick = { if (times != null) macros.run(macro.name, times) },
                    look = ButtonLook.PRIMARY,
                    enabled = connected && !session.macroRunning && times != null,
                )
                Column {
                    Text(macro.name, style = LdrType.Body, color = LdrColors.n3)
                    Text(duration(macro), style = LdrType.Micro, color = LdrColors.n3)
                }
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp), verticalAlignment = Alignment.CenterVertically) {
            LdrIconButton(
                icon = R.drawable.ic_square,
                label = stringResource(R.string.macro_stop),
                onClick = session::stopMacro,
                enabled = connected && session.macroRunning,
            )
            Text(
                text = if (session.macroRunning) macroProgress(macros) else stringResource(R.string.macro_goes_on),
                style = LdrType.Micro,
                color = LdrColors.n3,
            )
        }
    }
}

@Composable
private fun macroProgress(macros: MacroState): String {
    val note = stringResource(R.string.macro_touch_note)
    val lap = macros.playing?.macroLap ?: 1
    return when (val times = macros.playing?.macroTimes ?: 1) {
        0 -> stringResource(R.string.macro_running_endless, lap, note)
        1 -> stringResource(R.string.macro_running, note)
        else -> stringResource(R.string.macro_running_lap, lap, times, note)
    }
}

@Composable
private fun duration(macro: Macro): String {
    val seconds = (macro.durationMs + 500) / 1000
    return if (seconds < 60) {
        stringResource(R.string.macro_seconds, seconds)
    } else {
        stringResource(R.string.macro_minutes, seconds / 60, seconds % 60)
    }
}

@Composable
private fun TextSection(session: RemoteSession, connected: Boolean) {
    val send = { if (session.draft.isNotEmpty() && session.sendText(session.draft)) session.draft = "" }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionTitle(stringResource(R.string.text_title))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Bottom) {
            LdrField(
                label = stringResource(R.string.text_label),
                value = session.draft,
                onValueChange = { session.draft = it },
                enabled = connected,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { send() }),
                modifier = Modifier.weight(1f),
            )
            LdrIconButton(R.drawable.ic_send, stringResource(R.string.text_send), send, enabled = connected)
        }
        Text(stringResource(R.string.text_hint), style = LdrType.Micro, color = LdrColors.n3)
    }
}

@Composable
private fun QualitySection(session: RemoteSession, instance: Instance, canOperate: Boolean, connected: Boolean) {
    val presets = stringArrayResource(R.array.presets)
    val chosen = session.quality.shown
    var open by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        SectionTitle(stringResource(R.string.quality_title))
        if (!canOperate) {
            Text(presets[chosen], style = LdrType.Body, color = LdrColors.n3)
            return@Column
        }
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(stringResource(R.string.quality_label), style = LdrType.MicroBold, color = LdrColors.n3)
            Column(Modifier.clip(ControlShape).border(1.dp, LdrColors.n3, ControlShape)) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = ControlSize)
                        .clickable(
                            interactionSource = null,
                            indication = null,
                            enabled = connected,
                            role = Role.DropdownList,
                            onClick = { open = !open },
                        )
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(presets[chosen], Modifier.weight(1f), style = LdrType.Body, color = LdrColors.n3)
                    Icon(painterResource(R.drawable.ic_chevron_down), contentDescription = null, tint = LdrColors.n3)
                }
                if (open && connected) {
                    presets.forEachIndexed { preset, name ->
                        val on = preset == chosen
                        Text(
                            text = name,
                            style = LdrType.Body,
                            color = if (on) LdrColors.n1 else LdrColors.n3,
                            modifier = Modifier
                                .fillMaxWidth()
                                .background(if (on) LdrColors.a3 else LdrColors.n2)
                                .selectable(selected = on, interactionSource = null, indication = null, role = Role.RadioButton) {
                                    open = false
                                    if (!on) session.chooseQuality(preset)
                                }
                                .padding(horizontal = 12.dp, vertical = 13.dp),
                        )
                    }
                }
            }
        }
        if (chosen >= StreamPreset.FULL_HD && maxOf(instance.width, instance.height) < FULL_HD_WIDTH) {
            Text(
                text = stringResource(R.string.quality_upscale, instance.width, instance.height),
                style = LdrType.Micro,
                color = LdrColors.n3,
            )
        }
        Text(stringResource(R.string.quality_note), style = LdrType.Micro, color = LdrColors.n3)
    }
}
