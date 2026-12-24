package com.kadr.studio

import android.app.Activity
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.util.Log
import io.flutter.plugin.common.MethodChannel
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream

/**
 * Handles persistent app-internal atomic storage (.bak recovery), SAF folder picking
 * and copying, and MediaStore / ACTION_CREATE_DOCUMENT video exports.
 */
class StoragePickerBridge(private val activity: Activity) {
    private val context: Context get() = activity.applicationContext
    private var pendingFolderResult: MethodChannel.Result? = null
    private var pendingExportDocResult: MethodChannel.Result? = null
    private var pendingExportLocalPath: String? = null

    private val projectsRoot: File
        get() = File(context.filesDir, "projects").apply { mkdirs() }

    private fun autosaveTarget(): File = File(projectsRoot, "kadr_autosave.json")
    private fun autosaveBackup(): File = File(projectsRoot, "kadr_autosave.json.bak")
    private fun legacyAutosaveTarget(): File = File(context.filesDir, "kadr_autosave.json")

    fun saveStateAtomic(json: String): Boolean {
        val target = autosaveTarget()
        val backup = autosaveBackup()
        val tmp = File(projectsRoot, "kadr_autosave.json.tmp")
        return try {
            FileOutputStream(tmp).use { fos ->
                fos.write(json.toByteArray(Charsets.UTF_8))
                fos.fd.sync()
            }
            if (target.exists() && target.length() > 0L) {
                runCatching { target.copyTo(backup, overwrite = true) }
                    .onFailure { Log.w(TAG_SAVE, "Failed to update .bak: ${it.message}") }
            }
            if (!tmp.renameTo(target)) {
                FileOutputStream(target).use { fos ->
                    fos.write(json.toByteArray(Charsets.UTF_8))
                    fos.fd.sync()
                }
                if (!tmp.delete()) {
                    Log.w(TAG_SAVE, "Failed to clean up temp file ${tmp.absolutePath}")
                }
            }
            true
        } catch (e: Exception) {
            Log.e(TAG_SAVE, "saveStateAtomic failed: ${e.message}", e)
            runCatching { if (tmp.exists()) tmp.delete() }
            false
        }
    }

    fun loadStateWithBackup(): String? {
        val candidates = listOf(autosaveTarget(), autosaveBackup(), legacyAutosaveTarget())
        for (file in candidates) {
            if (!file.exists() || file.length() <= 0L) continue
            try {
                val text = file.readText(Charsets.UTF_8)
                val trimmed = text.trim()
                if (trimmed.startsWith("{") && trimmed.endsWith("}")) {
                    if (file == autosaveBackup()) {
                        Log.w(TAG_SAVE, "Recovered state from backup ${file.name}")
                    }
                    return text
                }
                Log.w(TAG_SAVE, "Skipping corrupt state file ${file.name}")
            } catch (e: Exception) {
                Log.e(TAG_SAVE, "Failed reading ${file.name}: ${e.message}", e)
            }
        }
        return null
    }

    fun savePreferences(json: String): Boolean {
        val target = File(context.filesDir, "storage_prefs.json")
        val tmp = File(context.filesDir, "storage_prefs.json.tmp")
        return try {
            FileOutputStream(tmp).use { fos ->
                fos.write(json.toByteArray(Charsets.UTF_8))
                fos.fd.sync()
            }
            if (!tmp.renameTo(target)) {
                FileOutputStream(target).use { fos ->
                    fos.write(json.toByteArray(Charsets.UTF_8))
                    fos.fd.sync()
                }
                tmp.delete()
            }
            true
        } catch (e: Exception) {
            Log.e(TAG_SAVE, "savePreferences failed: ${e.message}", e)
            false
        }
    }

    fun loadPreferences(): String? {
        val target = File(context.filesDir, "storage_prefs.json")
        if (!target.exists()) return null
        return runCatching { target.readText(Charsets.UTF_8) }
            .onFailure { Log.w(TAG_SAVE, "loadPreferences failed: ${it.message}") }
            .getOrNull()
    }

    fun pickProjectFolder(result: MethodChannel.Result) {
        if (pendingFolderResult != null) {
            result.success(mapOf("status" to "cancelled"))
            return
        }
        pendingFolderResult = result
        try {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
                addFlags(
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or
                        Intent.FLAG_GRANT_WRITE_URI_PERMISSION or
                        Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
                )
            }
            @Suppress("DEPRECATION")
            activity.startActivityForResult(intent, REQ_PICK_FOLDER)
        } catch (e: Exception) {
            pendingFolderResult = null
            Log.e(TAG_PICKER, "pickProjectFolder unavailable: ${e.message}", e)
            result.success(mapOf("status" to "unavailable", "message" to (e.message ?: "Picker unavailable")))
        }
    }

    fun exportProjectToTree(
        treeUriString: String,
        projectName: String,
        manifestJson: String,
        mediaPaths: List<String>,
    ): Map<String, Any> {
        return try {
            val treeUri = Uri.parse(treeUriString)
            val hasPerm = context.contentResolver.persistedUriPermissions.any {
                it.uri == treeUri && it.isWritePermission
            }
            if (!hasPerm) {
                Log.w(TAG_PICKER, "Write permission revoked for $treeUriString")
                return mapOf("status" to "unavailable", "message" to "Folder permission revoked")
            }

            val rootDocId = DocumentsContract.getTreeDocumentId(treeUri)
            val rootDocUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, rootDocId)
            val safeName = projectName.replace(Regex("[^a-zA-Z0-9._-]"), "_").ifBlank { "kadr_project" }

            val manifestUri = DocumentsContract.createDocument(
                context.contentResolver,
                rootDocUri,
                "application/json",
                "${safeName}_project.json",
            ) ?: return mapOf("status" to "unavailable", "message" to "Unable to create project file")

            context.contentResolver.openOutputStream(manifestUri, "wt")?.use { os ->
                os.write(manifestJson.toByteArray(Charsets.UTF_8))
                os.flush()
            } ?: return mapOf("status" to "unavailable", "message" to "OutputStream returned null")

            var copiedCount = 0
            for (rawPath in mediaPaths) {
                val src = File(rawPath.removePrefix("file://"))
                if (!src.exists() || !src.isFile) continue
                val docUri = DocumentsContract.createDocument(
                    context.contentResolver,
                    rootDocUri,
                    guessMime(src.name),
                    src.name,
                ) ?: continue
                context.contentResolver.openOutputStream(docUri, "w")?.use { os ->
                    FileInputStream(src).use { it.copyTo(os) }
                    copiedCount++
                }
            }
            mapOf("status" to "ok", "copied_media" to copiedCount)
        } catch (e: Exception) {
            Log.e(TAG_PICKER, "exportProjectToTree failed: ${e.message}", e)
            mapOf("status" to "unavailable", "message" to (e.message ?: "Export failed"))
        }
    }

    fun saveExportToGallery(localVideoPath: String, displayName: String): Map<String, Any> {
        val src = File(localVideoPath.removePrefix("file://"))
        if (!src.exists() || src.length() <= 0L) {
            return mapOf("status" to "unavailable", "message" to "Rendered video file not found")
        }
        val safeName = displayName.ifBlank { "kadr_${System.currentTimeMillis()}.mp4" }
        var pendingItemUri: Uri? = null
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val values = ContentValues().apply {
                    put(MediaStore.Video.Media.DISPLAY_NAME, safeName)
                    put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
                    put(MediaStore.Video.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MOVIES}/KadrStudio")
                    put(MediaStore.Video.Media.IS_PENDING, 1)
                }
                val resolver = context.contentResolver
                val itemUri = resolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values)
                    ?: return mapOf("status" to "unavailable", "message" to "MediaStore insert failed")
                pendingItemUri = itemUri
                resolver.openOutputStream(itemUri, "w")?.use { os ->
                    FileInputStream(src).use { it.copyTo(os) }
                } ?: run {
                    resolver.delete(itemUri, null, null)
                    pendingItemUri = null
                    return mapOf("status" to "unavailable", "message" to "MediaStore stream unavailable")
                }
                values.clear()
                values.put(MediaStore.Video.Media.IS_PENDING, 0)
                resolver.update(itemUri, values, null, null)
                pendingItemUri = null
                mapOf("status" to "saved", "uri" to itemUri.toString())
            } else {
                @Suppress("DEPRECATION")
                val moviesDir = File(
                    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES),
                    "KadrStudio"
                ).apply { mkdirs() }
                val dst = File(moviesDir, safeName)
                FileInputStream(src).use { input ->
                    FileOutputStream(dst).use { output -> input.copyTo(output) }
                }
                MediaScannerConnection.scanFile(context, arrayOf(dst.absolutePath), arrayOf("video/mp4"), null)
                mapOf("status" to "saved", "uri" to dst.absolutePath)
            }
        } catch (e: Exception) {
            pendingItemUri?.let { uri ->
                runCatching { context.contentResolver.delete(uri, null, null) }
            }
            Log.e(TAG_PICKER, "saveExportToGallery failed: ${e.message}", e)
            mapOf("status" to "unavailable", "message" to (e.message ?: "Gallery save failed"))
        }
    }

    fun saveExportToFiles(
        localPath: String,
        suggestedName: String,
        mimeType: String,
        result: MethodChannel.Result,
    ) {
        if (pendingExportDocResult != null) {
            result.success(mapOf("status" to "cancelled"))
            return
        }
        pendingExportDocResult = result
        pendingExportLocalPath = localPath.removePrefix("file://")
        try {
            val intent = Intent(Intent.ACTION_CREATE_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = mimeType.ifBlank { "video/mp4" }
                putExtra(Intent.EXTRA_TITLE, suggestedName.ifBlank { "kadr_export.mp4" })
            }
            @Suppress("DEPRECATION")
            activity.startActivityForResult(intent, REQ_CREATE_EXPORT_DOC)
        } catch (e: Exception) {
            pendingExportDocResult = null
            pendingExportLocalPath = null
            Log.e(TAG_PICKER, "saveExportToFiles unavailable: ${e.message}", e)
            result.success(mapOf("status" to "unavailable", "message" to (e.message ?: "Document picker unavailable")))
        }
    }

    fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?): Boolean {
        when (requestCode) {
            REQ_PICK_FOLDER -> {
                val cb = pendingFolderResult ?: return false
                pendingFolderResult = null
                val uri = data?.data
                if (resultCode != Activity.RESULT_OK || uri == null) {
                    cb.success(mapOf("status" to "cancelled"))
                    return true
                }
                val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                runCatching {
                    context.contentResolver.takePersistableUriPermission(uri, flags)
                }.onFailure {
                    Log.w(TAG_PICKER, "takePersistableUriPermission warning: ${it.message}")
                }
                val displayName = uri.lastPathSegment?.substringAfterLast(':')?.substringAfterLast('/')
                    ?: "Selected folder"
                cb.success(
                    mapOf(
                        "status" to "selected",
                        "uri" to uri.toString(),
                        "display_name" to displayName,
                    )
                )
                return true
            }
            REQ_CREATE_EXPORT_DOC -> {
                val cb = pendingExportDocResult ?: return false
                val localPath = pendingExportLocalPath
                pendingExportDocResult = null
                pendingExportLocalPath = null
                val uri = data?.data
                if (resultCode != Activity.RESULT_OK || uri == null || localPath.isNullOrBlank()) {
                    cb.success(mapOf("status" to "cancelled"))
                    return true
                }
                Thread {
                    val outcome = try {
                        val src = File(localPath)
                        if (!src.exists()) {
                            mapOf("status" to "unavailable", "message" to "Source export file missing")
                        } else {
                            context.contentResolver.openOutputStream(uri, "w")?.use { os ->
                                FileInputStream(src).use { it.copyTo(os) }
                            } ?: return@Thread activity.runOnUiThread {
                                cb.success(mapOf("status" to "unavailable", "message" to "OutputStream returned null"))
                            }
                            mapOf("status" to "saved", "uri" to uri.toString())
                        }
                    } catch (e: Exception) {
                        Log.e(TAG_PICKER, "Failed copying export to SAF URI: ${e.message}", e)
                        mapOf("status" to "unavailable", "message" to (e.message ?: "Write failed"))
                    }
                    activity.runOnUiThread { cb.success(outcome) }
                }.start()
                return true
            }
            else -> return false
        }
    }

    private fun guessMime(name: String): String {
        val lower = name.lowercase()
        return when {
            lower.endsWith(".mp4") -> "video/mp4"
            lower.endsWith(".mov") -> "video/quicktime"
            lower.endsWith(".mp3") -> "audio/mpeg"
            lower.endsWith(".wav") -> "audio/wav"
            lower.endsWith(".m4a") -> "audio/mp4"
            lower.endsWith(".png") -> "image/png"
            lower.endsWith(".jpg") || lower.endsWith(".jpeg") -> "image/jpeg"
            lower.endsWith(".zip") -> "application/zip"
            else -> "application/octet-stream"
        }
    }

    companion object {
        private const val TAG_SAVE = "[SAVE]"
        private const val TAG_PICKER = "[PICKER]"
        private const val REQ_PICK_FOLDER = 9101
        private const val REQ_CREATE_EXPORT_DOC = 9102
    }
}
