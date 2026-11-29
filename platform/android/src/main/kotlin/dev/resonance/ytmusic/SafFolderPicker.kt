package dev.resonance.ytmusic

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import androidx.annotation.Keep
import java.io.File

/**
 * Android Storage Access Framework (`ACTION_OPEN_DOCUMENT_TREE`) helper (`P4`)
 * that requests read-only persistable URI permissions for user-selected local music folders
 * and translates external-storage tree URIs to readable filesystem paths for Rust scanning.
 */
@Keep
object SafFolderPicker {
    const val REQUEST_CODE_OPEN_MUSIC_TREE = 4401

    @JvmStatic
    fun launchFolderPicker(activity: Activity) {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
            addFlags(
                Intent.FLAG_GRANT_READ_URI_PERMISSION or
                    Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION,
            )
        }
        activity.startActivityForResult(intent, REQUEST_CODE_OPEN_MUSIC_TREE)
    }

    @JvmStatic
    fun resolveTreeUriToFilesystemPath(uri: Uri): String {
        if (uri.scheme == "file") {
            return uri.path ?: uri.toString()
        }
        if (uri.authority == "com.android.externalstorage.documents") {
            val treeId = runCatching { DocumentsContract.getTreeDocumentId(uri) }.getOrNull()
            if (!treeId.isNullOrBlank()) {
                val parts = treeId.split(":", limit = 2)
                val volume = parts[0]
                val rel = parts.getOrNull(1)?.trimStart('/') ?: ""
                val baseDir = if (volume.equals("primary", ignoreCase = true)) {
                    Environment.getExternalStorageDirectory().absolutePath
                } else {
                    "/storage/$volume"
                }
                val candidate = if (rel.isEmpty()) File(baseDir) else File(baseDir, rel)
                if (candidate.exists() && candidate.isDirectory) {
                    return candidate.absolutePath
                }
            }
        }
        return uri.toString()
    }

    @JvmStatic
    fun handleActivityResult(activity: Activity, requestCode: Int, resultCode: Int, data: Intent?): Boolean {
        if (requestCode != REQUEST_CODE_OPEN_MUSIC_TREE) return false
        if (resultCode != Activity.RESULT_OK) return true
        val uri: Uri = data?.data ?: return true
        val takeFlags = Intent.FLAG_GRANT_READ_URI_PERMISSION
        runCatching {
            activity.contentResolver.takePersistableUriPermission(uri, takeFlags)
        }
        val resolved = resolveTreeUriToFilesystemPath(uri)
        ResonanceNativeBridge.nativeOnLocalFolderPicked(resolved)
        return true
    }
}
