package fr.audiophile.lecteur.ui.components

import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.animation.Crossfade
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.engine.Moteur
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

/**
 * Cache mémoire (LRU, deuxième niveau après le cache disque de Rust) des
 * pochettes décodées, pour un défilement fluide à 60/120 Hz.
 */
object CachePochettes {
    private val memoire = object : LruCache<String, ImageBitmap>(48 * 1024 * 1024) {
        override fun sizeOf(key: String, value: ImageBitmap): Int = value.width * value.height * 4
    }
    private val absentes = HashSet<String>()
    private val limite = Semaphore(4)

    fun enMemoire(cle: String, taille: ArtSize): ImageBitmap? = memoire.get("$cle/$taille")

    suspend fun charger(cle: String, taille: ArtSize): ImageBitmap? {
        if (cle.isEmpty()) return null
        val k = "$cle/$taille"
        memoire.get(k)?.let { return it }
        synchronized(absentes) { if (k in absentes) return null }
        return withContext(Dispatchers.IO) {
            limite.withPermit {
                memoire.get(k) ?: run {
                    val octets = try {
                        Moteur.attendre().artwork(cle, taille)
                    } catch (e: Exception) {
                        null
                    }
                    val bmp = octets?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }?.asImageBitmap()
                    if (bmp != null) memoire.put(k, bmp) else synchronized(absentes) { absentes += k }
                    bmp
                }
            }
        }
    }

    fun vider() {
        memoire.evictAll()
        synchronized(absentes) { absentes.clear() }
    }
}

@Composable
fun Pochette(
    cle: String?,
    modifier: Modifier = Modifier,
    taille: ArtSize = ArtSize.MINIATURE,
    forme: Shape = MaterialTheme.shapes.small,
    description: String? = null,
) {
    val k = cle.orEmpty()
    // Un état par clé : `produceState` ne réinitialise pas sa valeur quand ses
    // clés changent, si bien qu'au même emplacement (mini-lecteur, ligne
    // réutilisée) l'ancienne pochette restait affichée après un changement
    // de morceau. Ici, une nouvelle clé repart de l'image en mémoire (ou du
    // motif d'attente) et charge la bonne.
    val image = remember(k, taille) { mutableStateOf(CachePochettes.enMemoire(k, taille)) }
    LaunchedEffect(k, taille) {
        if (image.value == null) image.value = CachePochettes.charger(k, taille)
    }
    Box(modifier.clip(forme)) {
        Crossfade(targetState = image.value, label = "pochette") { img ->
            if (img != null) {
                Image(
                    bitmap = img,
                    contentDescription = description,
                    contentScale = ContentScale.Crop,
                    modifier = Modifier.fillMaxSize(),
                )
            } else {
                Box(
                    Modifier
                        .fillMaxSize()
                        .background(
                            Brush.linearGradient(
                                listOf(
                                    MaterialTheme.colorScheme.surfaceContainerHigh,
                                    MaterialTheme.colorScheme.surfaceVariant,
                                )
                            )
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Icons.Rounded.MusicNote,
                        contentDescription = description,
                        tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f),
                        modifier = Modifier.fillMaxWidth(0.4f),
                    )
                }
            }
        }
    }
}

/** Espacement standard utilisé par les écrans. */
val MargeEcran = 16.dp
