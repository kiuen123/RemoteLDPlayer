package com.myldremote.domain

import java.net.URI

data class AppRelease(
    val version: String,
    val tag: String,
    val notes: String,
    val apkName: String,
    val apkUrl: String,
    val sha256Url: String?,
    val pageUrl: String,
)

/** Why an update could not go on. The UI turns it into words. */
enum class UpdateProblem { BAD_ADDRESS, BUSY, GITHUB_ERROR, NO_CHECKSUM, WRONG_CHECKSUM, NOT_OURS }

class UpdateException(val problem: UpdateProblem, detail: String = "") : Exception("$problem $detail".trim())

/** What Android compares when one APK replaces another. */
data class ApkIdentity(val packageName: String, val versionCode: Long, val signers: Set<String>)

/** True when this APK is a newer build of the [installed] app, signed with the same key. */
fun ApkIdentity.canReplace(installed: ApkIdentity): Boolean =
    packageName == installed.packageName &&
        versionCode > installed.versionCode &&
        installed.signers.isNotEmpty() &&
        signers.containsAll(installed.signers)

/** Release notes without the Markdown marks, which the dialog does not draw. */
fun plainNotes(markdown: String): String = markdown.lineSequence()
    .map { line ->
        line.replace(HEADING, "")
            .replace(BULLET, "$1• ")
            .replace(LINK, "$1")
            .replace("**", "")
            .replace("`", "")
            .trimEnd()
    }
    .joinToString("\n")
    .trim()

/** Strips a leading "v" and compares numeric dot-separated segments. */
fun compareVersions(a: String, b: String): Int {
    val pa = versionParts(a)
    val pb = versionParts(b)
    val count = maxOf(pa.size, pb.size)
    for (i in 0 until count) {
        val diff = pa.getOrElse(i) { 0 }.compareTo(pb.getOrElse(i) { 0 })
        if (diff != 0) return diff
    }
    return 0
}

fun isNewerVersion(latest: String, current: String): Boolean = compareVersions(latest, current) > 0

private fun versionParts(raw: String): List<Int> {
    val core = raw.trim().removePrefix("v").removePrefix("V").substringBefore('-').substringBefore('+')
    if (core.isEmpty()) return listOf(0)
    return core.split('.').map { it.toIntOrNull() ?: 0 }
}

/** Finds the 64-character SHA-256 hex digest matching [fileName] in a SHA256SUMS.txt file. */
fun parseSha256ForAsset(sumsText: String, fileName: String): String? {
    for (rawLine in sumsText.lineSequence()) {
        val line = rawLine.trim()
        if (line.isEmpty()) continue
        val match = SHA256_LINE.matchEntire(line) ?: continue
        if (match.groupValues[2] == fileName) {
            return match.groupValues[1].lowercase()
        }
    }
    return null
}

/** Allows HTTPS URLs on GitHub and its release-asset CDN hosts only. */
fun isAllowedDownloadUrl(url: String): Boolean {
    val uri = runCatching { URI(url) }.getOrNull() ?: return false
    if (!uri.scheme.equals("https", ignoreCase = true)) return false
    val host = uri.host?.lowercase() ?: return false
    return host == "github.com" ||
        host == "api.github.com" ||
        host.endsWith(".githubusercontent.com")
}

private val SHA256_LINE = Regex("""^([0-9a-fA-F]{64})\s+\*?(.+)$""")
private val HEADING = Regex("""^#{1,6}\s+""")
private val BULLET = Regex("""^(\s*)[-*]\s+""")
private val LINK = Regex("""\[([^\]]+)]\([^)]+\)""")
