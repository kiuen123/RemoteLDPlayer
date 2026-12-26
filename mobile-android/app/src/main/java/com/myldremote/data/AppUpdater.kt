package com.myldremote.data

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.core.content.FileProvider
import com.myldremote.domain.AppRelease
import com.myldremote.domain.isAllowedDownloadUrl
import com.myldremote.domain.isNewerVersion
import com.myldremote.domain.parseSha256ForAsset
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.IOException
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
 * Checks GitHub Releases for a newer signed APK and verifies its SHA-256 before handing it
 * to the Android package installer. Uses a dedicated client so host credentials are never sent.
 */
class AppUpdater(
    private val releasesUrl: String = DEFAULT_RELEASES_LATEST_URL,
    private val userAgent: String = "MyLDRemote-Android",
    private val client: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .followRedirects(true)
        .followSslRedirects(true)
        .build(),
) {
    private val json = Json { ignoreUnknownKeys = true }

    /** Returns the latest release when newer than [currentVersion], or null when up to date. */
    suspend fun checkForUpdate(currentVersion: String): AppRelease? = withContext(Dispatchers.IO) {
        if (!isAllowedDownloadUrl(releasesUrl)) {
            throw IOException("Địa chỉ cập nhật không hợp lệ.")
        }
        val request = Request.Builder()
            .url(releasesUrl)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", userAgent)
            .build()
        val body = client.newCall(request).execute().use { response ->
            if (!response.isSuccessful) {
                throw IOException("GitHub trả mã ${response.code}.")
            }
            response.body?.string() ?: throw IOException("Không đọc được phản hồi từ GitHub.")
        }
        parseReleaseForUpdate(body, currentVersion)
    }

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

    /** Downloads [release] into [targetDir], checks its SHA-256 against SHA256SUMS.txt, and returns the APK file. */
    suspend fun downloadAndVerify(
        release: AppRelease,
        targetDir: File,
        onProgress: (Int) -> Unit = {},
    ): File = withContext(Dispatchers.IO) {
        val shaUrl = release.sha256Url ?: throw IOException("Bản phát hành thiếu SHA256SUMS.txt.")
        if (!isAllowedDownloadUrl(shaUrl) || !isAllowedDownloadUrl(release.apkUrl)) {
            throw IOException("Địa chỉ tải bản cập nhật không hợp lệ.")
        }
        val expectedHash = fetchText(shaUrl).let { parseSha256ForAsset(it, release.apkName) }
            ?: throw IOException("Không tìm thấy mã SHA-256 của ${release.apkName}.")

        if (!targetDir.exists() && !targetDir.mkdirs()) {
            throw IOException("Không tạo được thư mục lưu bản cập nhật.")
        }
        targetDir.listFiles()?.forEach { old ->
            if (old.isFile) old.delete()
        }

        val safeName = release.apkName.replace(Regex("""[^A-Za-z0-9._-]"""), "_")
        val tempFile = File(targetDir, "$safeName.tmp")
        val targetFile = File(targetDir, safeName)
        try {
            val request = Request.Builder()
                .url(release.apkUrl)
                .header("User-Agent", userAgent)
                .build()
            val actualHash = client.newCall(request).execute().use { response ->
                if (!response.isSuccessful) {
                    throw IOException("Tải bản cập nhật lỗi (HTTP ${response.code}).")
                }
                val finalUrl = response.request.url.toString()
                if (!isAllowedDownloadUrl(finalUrl)) {
                    throw IOException("Địa chỉ chuyển hướng không hợp lệ.")
                }
                val body = response.body ?: throw IOException("File cập nhật rỗng.")
                val total = body.contentLength()
                val digest = MessageDigest.getInstance("SHA-256")
                var readTotal = 0L
                var lastPercent = -1
                val buffer = ByteArray(16 * 1024)
                body.byteStream().use { input ->
                    tempFile.outputStream().use { output ->
                        while (true) {
                            val count = input.read(buffer)
                            if (count <= 0) break
                            output.write(buffer, 0, count)
                            digest.update(buffer, 0, count)
                            readTotal += count
                            if (total > 0L) {
                                val percent = ((readTotal * 100L) / total).toInt().coerceIn(0, 100)
                                if (percent != lastPercent) {
                                    lastPercent = percent
                                    onProgress(percent)
                                }
                            }
                        }
                    }
                }
                digest.digest().joinToString("") { "%02x".format(it) }
            }
            if (!MessageDigest.isEqual(actualHash.toByteArray(), expectedHash.toByteArray())) {
                throw IOException("Mã SHA-256 không khớp. Đã hủy bản tải về.")
            }
            if (targetFile.exists()) targetFile.delete()
            if (!tempFile.renameTo(targetFile)) {
                tempFile.copyTo(targetFile, overwrite = true)
                tempFile.delete()
            }
            targetFile
        } catch (e: Exception) {
            tempFile.delete()
            throw e
        }
    }

    private fun fetchText(url: String): String {
        val request = Request.Builder()
            .url(url)
            .header("User-Agent", userAgent)
            .build()
        return client.newCall(request).execute().use { response ->
            if (!response.isSuccessful) {
                throw IOException("Không tải được SHA256SUMS.txt (HTTP ${response.code}).")
            }
            if (!isAllowedDownloadUrl(response.request.url.toString())) {
                throw IOException("Địa chỉ chuyển hướng không hợp lệ.")
            }
            response.body?.string() ?: throw IOException("SHA256SUMS.txt rỗng.")
        }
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
}
