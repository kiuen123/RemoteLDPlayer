package com.myldremote.data

import android.content.Context
import android.content.Intent
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import com.myldremote.domain.ApkIdentity
import com.myldremote.domain.AppRelease
import com.myldremote.domain.UpdateException
import com.myldremote.domain.UpdateProblem
import com.myldremote.domain.canReplace
import com.myldremote.domain.isAllowedDownloadUrl
import com.myldremote.domain.isNewerVersion
import com.myldremote.domain.parseSha256ForAsset
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

const val DEFAULT_RELEASES_LATEST_URL = "https://api.github.com/repos/kiuen123/RemoteLDPlayer/releases/latest"

@Serializable
data class GithubReleaseDto(
    @SerialName("tag_name") val tagName: String,
    val name: String = "",
    val body: String? = null,
    val draft: Boolean = false,
    val prerelease: Boolean = false,
    @SerialName("html_url") val htmlUrl: String = "",
    val assets: List<GithubAssetDto> = emptyList(),
)

@Serializable
data class GithubAssetDto(
    val name: String,
    @SerialName("browser_download_url") val downloadUrl: String,
    val size: Long = 0,
)

/**
 * Checks GitHub Releases for a newer APK, and verifies its SHA-256, package name and signing key
 * before handing it to the Android package installer. Uses a dedicated client so host credentials are never sent.
 */
class AppUpdater(
    private val releasesUrl: String = DEFAULT_RELEASES_LATEST_URL,
    private val userAgent: String = "MyLDRemote-Android",
    private val client: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .followRedirects(true)
        .followSslRedirects(true)
        .build(),
) {
    private val json = Json { ignoreUnknownKeys = true }

    /** Returns the latest release when newer than [currentVersion], or null when up to date. */
    suspend fun checkForUpdate(currentVersion: String): AppRelease? =
        parseReleaseForUpdate(fetchText(releasesUrl), currentVersion)

    internal fun parseReleaseForUpdate(jsonBody: String, currentVersion: String): AppRelease? {
        val dto = json.decodeFromString<GithubReleaseDto>(jsonBody)
        if (dto.draft || dto.prerelease) return null
        val version = dto.tagName.trim().removePrefix("v").removePrefix("V")
        if (version.isEmpty() || !isNewerVersion(version, currentVersion)) return null
        val apk = dto.assets.firstOrNull {
            it.name.endsWith(".apk", ignoreCase = true) && it.name.startsWith("MyLDRemote", ignoreCase = true)
        } ?: dto.assets.firstOrNull { it.name.endsWith(".apk", ignoreCase = true) }
            ?: return null
        if (!isAllowedDownloadUrl(apk.downloadUrl)) return null
        val sums = dto.assets.firstOrNull { it.name.equals("SHA256SUMS.txt", ignoreCase = true) }
            ?.takeIf { isAllowedDownloadUrl(it.downloadUrl) }
        return AppRelease(
            version = version,
            tag = dto.tagName,
            notes = dto.body?.trim().orEmpty(),
            apkName = apk.name,
            apkUrl = apk.downloadUrl,
            sha256Url = sums?.downloadUrl,
            pageUrl = dto.htmlUrl,
        )
    }

    /**
     * Downloads [release] into [targetDir], checks its SHA-256 against SHA256SUMS.txt, and returns the APK file.
     * An APK that an earlier run already downloaded is used again, because Android may stop the app when the
     * user lets it install packages. Cancelling the coroutine cuts the connection at once.
     */
    suspend fun downloadAndVerify(
        release: AppRelease,
        targetDir: File,
        onProgress: (Int) -> Unit = {},
    ): File {
        val shaUrl = release.sha256Url ?: throw UpdateException(UpdateProblem.NO_CHECKSUM)
        val expectedHash = parseSha256ForAsset(fetchText(shaUrl), release.apkName)
            ?: throw UpdateException(UpdateProblem.NO_CHECKSUM, release.apkName)

        val targetFile = File(targetDir, release.apkName.replace(Regex("""[^A-Za-z0-9._-]"""), "_"))
        val ready = withContext(Dispatchers.IO) {
            targetDir.mkdirs()
            targetDir.listFiles()?.forEach { if (it != targetFile) it.delete() }
            targetFile.isFile && targetFile.inputStream().use { copyAndHash(it) } == expectedHash
        }
        if (ready) return targetFile

        val tempFile = File(targetDir, "${targetFile.name}.tmp")
        try {
            val actualHash = get(release.apkUrl) { response ->
                val body = response.body ?: throw IOException("Empty download")
                val total = body.contentLength()
                var lastPercent = -1
                tempFile.outputStream().use { output ->
                    copyAndHash(body.byteStream(), output) { done ->
                        val percent = if (total > 0) (done * 100 / total).toInt().coerceIn(0, 100) else -1
                        if (percent != lastPercent) {
                            lastPercent = percent
                            onProgress(percent)
                        }
                    }
                }
            }
            if (actualHash != expectedHash) throw UpdateException(UpdateProblem.WRONG_CHECKSUM)
            Files.move(tempFile.toPath(), targetFile.toPath(), StandardCopyOption.REPLACE_EXISTING)
            return targetFile
        } finally {
            tempFile.delete()
        }
    }

    private fun copyAndHash(input: InputStream, output: OutputStream? = null, onCopied: (Long) -> Unit = {}): String {
        val digest = MessageDigest.getInstance("SHA-256")
        val buffer = ByteArray(16 * 1024)
        var done = 0L
        while (true) {
            val count = input.read(buffer)
            if (count < 0) break
            output?.write(buffer, 0, count)
            digest.update(buffer, 0, count)
            done += count
            onCopied(done)
        }
        return digest.digest().joinToString("") { "%02x".format(it) }
    }

    private suspend fun fetchText(url: String): String =
        get(url, timeoutSeconds = 30) { it.body?.string() ?: throw IOException("Empty answer") }

    /** One GET on GitHub. Cancelling the coroutine ends a read that hangs. */
    private suspend fun <T> get(url: String, timeoutSeconds: Long = 0, read: (Response) -> T): T = coroutineScope {
        requireGitHub(url)
        val call = client.newCall(
            Request.Builder().url(url).header("User-Agent", userAgent).header("Accept", "*/*").build(),
        )
        call.timeout().timeout(timeoutSeconds, TimeUnit.SECONDS)
        val stopper = launch(Dispatchers.IO, CoroutineStart.UNDISPATCHED) {
            try {
                awaitCancellation()
            } finally {
                call.cancel()
            }
        }
        try {
            withContext(Dispatchers.IO) {
                call.execute().use { response ->
                    requireGitHub(response.request.url.toString())
                    when {
                        response.code == 403 || response.code == 429 -> throw UpdateException(UpdateProblem.BUSY)
                        !response.isSuccessful ->
                            throw UpdateException(UpdateProblem.GITHUB_ERROR, "HTTP ${response.code}")
                    }
                    read(response)
                }
            }
        } catch (e: IOException) {
            // A stopped call fails with an IOException; the caller asked for the stop, so it is no error.
            ensureActive()
            throw e
        } finally {
            stopper.cancel()
        }
    }

    private fun requireGitHub(url: String) {
        if (!isAllowedDownloadUrl(url)) throw UpdateException(UpdateProblem.BAD_ADDRESS)
    }

    /** Throws, and deletes [apk], unless it is a newer build of this app signed with the same key. */
    suspend fun requireOwnUpdate(context: Context, apk: File) = withContext(Dispatchers.IO) {
        val packages = context.packageManager
        val installed = packages.getPackageInfo(context.packageName, SIGNING_FLAGS).identity()
        val update = packages.getPackageArchiveInfo(apk.path, SIGNING_FLAGS)?.identity()
        if (update == null || installed == null || !update.canReplace(installed)) {
            apk.delete()
            throw UpdateException(UpdateProblem.NOT_OURS, "$update")
        }
    }

    private fun PackageInfo.identity(): ApkIdentity? {
        val signing = signingInfo ?: return null
        val signers = signing.apkContentsSigners.orEmpty().toList() +
            if (signing.hasMultipleSigners()) emptyList() else signing.signingCertificateHistory.orEmpty().toList()
        return ApkIdentity(packageName, longVersionCode, signers.mapTo(mutableSetOf()) { it.toCharsString() })
    }

    fun canRequestInstall(context: Context): Boolean = context.packageManager.canRequestPackageInstalls()

    fun createUnknownSourcesIntent(context: Context): Intent =
        Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)

    fun createInstallIntent(context: Context, apkFile: File): Intent {
        val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", apkFile)
        return Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
    }

    private companion object {
        // Android 9 reads the certificates of an APK file only when the old flag is there too.
        @Suppress("DEPRECATION")
        const val SIGNING_FLAGS = PackageManager.GET_SIGNING_CERTIFICATES or PackageManager.GET_SIGNATURES
    }
}
