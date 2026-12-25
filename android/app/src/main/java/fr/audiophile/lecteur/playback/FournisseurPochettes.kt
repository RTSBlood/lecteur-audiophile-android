package fr.audiophile.lecteur.playback

import android.content.ContentProvider
import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.engine.Moteur
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException

/**
 * Pochettes lisibles par Android Auto, qui n'accepte pour ses listes que des
 * adresses `content://`. Lecture seule ; chaque image se demande par sa clé,
 * une empreinte que rien ne permet d'énumérer.
 */
class FournisseurPochettes : ContentProvider() {

    companion object {
        private val CLE = Regex("[a-z0-9-]{1,40}")
        private const val DELAI_MS = 5_000L

        fun uri(ctx: Context, cle: String): Uri? =
            if (CLE.matches(cle)) Uri.parse("content://${ctx.packageName}.pochettes/$cle") else null
    }

    override fun onCreate(): Boolean = true

    override fun getType(uri: Uri): String = "image/jpeg"

    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val cle = uri.lastPathSegment?.takeIf { mode == "r" && CLE.matches(it) } ?: throw FileNotFoundException()
        // Appelé sur un fil réservé aux échanges entre applications.
        val image = try {
            runBlocking(Dispatchers.IO) {
                withTimeoutOrNull(DELAI_MS) { Moteur.attendre().artwork(cle, ArtSize.MINIATURE) }
            }
        } catch (e: Exception) {
            null
        } ?: throw FileNotFoundException()
        return openPipeHelper(uri, "image/jpeg", null, image) { sortie, _, _, _, octets ->
            try {
                FileOutputStream(sortie.fileDescriptor).use { it.write(octets) }
            } catch (_: IOException) {
                // Le demandeur a refermé avant la fin.
            }
        }
    }

    override fun query(uri: Uri, p: Array<String>?, s: String?, a: Array<String>?, o: String?): Cursor? = null

    override fun insert(uri: Uri, values: ContentValues?): Uri? = null

    override fun delete(uri: Uri, s: String?, a: Array<String>?): Int = 0

    override fun update(uri: Uri, values: ContentValues?, s: String?, a: Array<String>?): Int = 0
}
