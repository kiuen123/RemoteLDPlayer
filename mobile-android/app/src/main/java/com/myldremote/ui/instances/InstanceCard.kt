package com.myldremote.ui.instances

import android.graphics.Bitmap
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.myldremote.R
import com.myldremote.domain.Instance
import com.myldremote.domain.isRunning
import com.myldremote.domain.isStopped
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrIconButton
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.PanelShape

enum class InstanceAction { VIEW, LAUNCH, REBOOT, QUIT, STOP_MACRO }

@Composable
fun InstanceCard(
    instance: Instance,
    thumbnail: Bitmap?,
    canOperate: Boolean,
    hostOff: Boolean,
    busy: Boolean,
    onAction: (InstanceAction) -> Unit,
) {
    val actions = actionsFor(instance, canOperate)
    // One button fits beside the text. More of them go below it, which keeps the card low.
    val beside = actions.size == 1
    Row(Modifier.fillMaxWidth().clip(PanelShape).background(LdrColors.n1)) {
        Picture(instance, thumbnail, hostOff, onOpen = { onAction(InstanceAction.VIEW) })
        Column(Modifier.weight(1f)) {
            About(instance, Modifier.padding(start = 10.dp, top = 8.dp, end = 6.dp))
            if (!beside) {
                Row(
                    modifier = Modifier.align(Alignment.End).padding(6.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    for (action in actions) ActionButton(action, instance.name, !hostOff && !busy, onAction)
                }
            }
        }
        if (beside) {
            Box(Modifier.padding(6.dp)) { ActionButton(actions.single(), instance.name, !hostOff && !busy, onAction) }
        }
    }
}

@Composable
private fun About(instance: Instance, modifier: Modifier) {
    val playing = instance.macroName != null
    Column(modifier) {
        Text(instance.name, style = LdrType.BodyBold, color = LdrColors.n3, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            text = stringResource(R.string.instance_line, stateText(instance), instance.profile.uppercase(), instance.index),
            style = LdrType.Micro,
            color = LdrColors.n3,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = useText(instance),
            style = if (playing) LdrType.MicroBold else LdrType.Micro,
            color = if (playing) LdrColors.a2 else LdrColors.n3,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun ActionButton(action: InstanceAction, name: String, enabled: Boolean, onAction: (InstanceAction) -> Unit) {
    val (icon, label) = when (action) {
        InstanceAction.VIEW -> R.drawable.ic_eye to R.string.view_instance
        InstanceAction.LAUNCH -> R.drawable.ic_power to R.string.launch_instance
        InstanceAction.REBOOT -> R.drawable.ic_rotate_cw to R.string.reboot_instance
        InstanceAction.QUIT -> R.drawable.ic_power_off to R.string.quit_instance
        InstanceAction.STOP_MACRO -> R.drawable.ic_square to R.string.cancel_macro_on
    }
    LdrIconButton(icon, stringResource(label, name), onClick = { onAction(action) }, enabled = enabled)
}

private fun actionsFor(instance: Instance, canOperate: Boolean): List<InstanceAction> = buildList {
    if (instance.isRunning) add(InstanceAction.VIEW)
    if (!canOperate) return@buildList
    if (instance.isStopped) {
        add(InstanceAction.LAUNCH)
        return@buildList
    }
    if (instance.macroName != null) add(InstanceAction.STOP_MACRO)
    if (instance.isRunning) add(InstanceAction.REBOOT)
    add(InstanceAction.QUIT)
}

@Composable
private fun Picture(instance: Instance, thumbnail: Bitmap?, hostOff: Boolean, onOpen: () -> Unit) {
    val canOpen = instance.isRunning && !hostOff
    val picture = thumbnail.takeIf { canOpen }
    Box(
        modifier = Modifier
            .width(148.dp)
            .aspectRatio(16f / 9f)
            // Without a picture the screen colour would look like a hole in the card.
            .background(if (picture != null) LdrColors.screen else LdrColors.a1)
            .clickable(
                interactionSource = null,
                indication = null,
                enabled = canOpen,
                onClickLabel = stringResource(R.string.view_instance, instance.name),
                role = Role.Button,
                onClick = onOpen,
            ),
        contentAlignment = Alignment.Center,
    ) {
        if (picture != null) {
            Image(picture.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        } else {
            val text = when {
                hostOff -> R.string.picture_host_off
                instance.isRunning -> R.string.picture_none
                else -> R.string.picture_not_running
            }
            Text(stringResource(text), style = LdrType.Micro, color = LdrColors.a3)
        }
        val count = instance.notifications ?: 0
        if (count > 0 && !hostOff) {
            Row(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .background(LdrColors.a1, RoundedCornerShape(bottomStart = 4.dp))
                    .padding(horizontal = 6.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    painter = painterResource(R.drawable.ic_bell),
                    contentDescription = stringResource(R.string.notifications, count),
                    tint = LdrColors.a3,
                    modifier = Modifier.size(16.dp),
                )
                Text(count.toString(), style = LdrType.MicroBold, color = LdrColors.a3)
            }
        }
    }
}

@Composable
private fun stateText(instance: Instance): String = stringResource(
    when (instance.state) {
        "running" -> R.string.state_running
        "starting" -> R.string.state_starting
        "queued" -> R.string.state_queued
        else -> R.string.state_stopped
    },
)

@Composable
private fun useText(instance: Instance): String {
    val macro = instance.macroName
    if (macro != null) {
        val times = instance.macroTimes ?: 1
        if (times == 1) return stringResource(R.string.use_macro, macro)
        val total = if (times == 0) stringResource(R.string.endless) else times.toString()
        return stringResource(R.string.use_macro_lap, instance.macroLap ?: 1, total, macro)
    }
    val people = listOfNotNull(
        instance.leaseUser?.let { stringResource(R.string.use_lease, it) },
        instance.viewers.takeIf { it > 0 }?.let { stringResource(R.string.use_viewers, it) },
    )
    return people.joinToString().ifEmpty { stringResource(R.string.use_none) }
}
