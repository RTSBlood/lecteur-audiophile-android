package fr.audiophile.lecteur.ui

import android.content.Context
import android.net.Uri
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import java.io.File

/** Nom affiché d'un document (« 01 - Intro.flac »), dont l'adresse ne dit rien. */
fun nomDuDocument(ctx: Context, uri: Uri): String? = try {
    ctx.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
        if (c.moveToFirst()) c.getString(0)?.takeIf { it.isNotBlank() } else null
    }
} catch (e: Exception) {
    null
}

/**
 * Convertit un dossier choisi par le sélecteur d'Android en chemin de
 * fichiers. `null` s'il ne correspond à aucun dossier lisible du stockage
 * (dossier en ligne, raccourci sans équivalent).
 */
fun cheminDepuisArbre(uri: Uri): String? {
    val id = try {
        DocumentsContract.getTreeDocumentId(uri)
    } catch (e: Exception) {
        return null
    }
    val chemin = when (uri.authority) {
        // Raccourci « Téléchargements » : le dossier entier, ou un sous-dossier
        // désigné par son chemin (« raw:/storage/… »).
        "com.android.providers.downloads.documents" -> when {
            id.startsWith("raw:") -> id.removePrefix("raw:")
            id == "downloads" -> dossierPublic(Environment.DIRECTORY_DOWNLOADS)
            else -> null
        }
        "com.android.externalstorage.documents" -> cheminDuVolume(id)
        else -> null
    }
    return chemin?.trimEnd('/')?.takeIf { File(it).isDirectory }
}

private fun dossierPublic(type: String): String = Environment.getExternalStoragePublicDirectory(type).absolutePath

/** « primary:Music », « 1A2B-3C4D:Albums », « home: » (dossier Documents). */
private fun cheminDuVolume(id: String): String {
    val volume = id.substringBefore(':')
    val relatif = id.substringAfter(':', "")
    val base = when {
        volume.equals("primary", ignoreCase = true) -> Environment.getExternalStorageDirectory().absolutePath
        volume.equals("home", ignoreCase = true) -> dossierPublic(Environment.DIRECTORY_DOCUMENTS)
        else -> "/storage/$volume"
    }
    return if (relatif.isEmpty()) base else "$base/$relatif"
}
