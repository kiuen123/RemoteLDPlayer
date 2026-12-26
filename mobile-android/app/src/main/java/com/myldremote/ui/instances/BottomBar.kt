package com.myldremote.ui.instances

import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.myldremote.R
import com.myldremote.domain.Metrics
import com.myldremote.domain.User
import com.myldremote.ui.formatNumber
import com.myldremote.ui.theme.LdrColors
import com.myldremote.ui.theme.LdrIconButton
import com.myldremote.ui.theme.LdrType
import com.myldremote.ui.theme.isWideWindow
import kotlin.math.roundToInt

/** How loaded the host is, who is signed in, and the way out. */
@Composable
fun BottomBar(
    user: User,
    metrics: Metrics?,
    onCheckUpdate: () -> Unit,
    onRefresh: () -> Unit,
    onLogout: () -> Unit,
) {
    val wide = isWideWindow()
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(LdrColors.sideBg)
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal))
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (!wide && metrics != null) Usage(metrics, Modifier.fillMaxWidth())
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(user.username, style = LdrType.BodyBold, color = LdrColors.sideInk, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(
                    text = stringResource(
                        when (user.role) {
                            "admin" -> R.string.role_admin
                            "viewer" -> R.string.role_viewer
                            else -> R.string.role_operator
                        },
                    ),
                    style = LdrType.Micro,
                    color = LdrColors.sideInk,
                )
            }
            if (wide && metrics != null) Usage(metrics, Modifier.weight(3f))
            LdrIconButton(R.drawable.ic_download, stringResource(R.string.update_check), onCheckUpdate)
            LdrIconButton(R.drawable.ic_refresh_cw, stringResource(R.string.action_refresh), onRefresh)
            LdrIconButton(R.drawable.ic_log_out, stringResource(R.string.action_logout), onLogout)
        }
    }
}

@Composable
private fun Usage(metrics: Metrics, modifier: Modifier) {
    Row(modifier, horizontalArrangement = Arrangement.SpaceBetween) {
        Meter(R.string.usage_cpu, stringResource(R.string.usage_percent, metrics.cpuPercent.roundToInt()))
        Meter(R.string.usage_ram, memory(metrics.ramUsedMb, metrics.ramTotalMb))
        Meter(R.string.usage_vram, memory(metrics.vramUsedMb, metrics.vramTotalMb))
    }
}

@Composable
private fun Meter(@StringRes label: Int, value: String) {
    Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(stringResource(label), style = LdrType.Micro, color = LdrColors.sideInk)
        Text(value, style = LdrType.MicroBold, color = LdrColors.sideInk)
    }
}

@Composable
private fun memory(usedMb: Long?, totalMb: Long?): String =
    if (usedMb == null || totalMb == null) {
        stringResource(R.string.usage_unknown)
    } else {
        stringResource(R.string.usage_gb, formatNumber(usedMb / 1024.0), formatNumber(totalMb / 1024.0))
    }
