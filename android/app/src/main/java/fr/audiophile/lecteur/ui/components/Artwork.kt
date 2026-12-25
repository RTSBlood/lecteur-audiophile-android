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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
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
import kotlinx.coroutines.CancellationException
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

    /** Incrémentée quand le cache est vidé : les pochettes affichées se relisent. */
    var version by mutableIntStateOf(0)
        private set

    fun enMemoire(cle: String, taille: ArtSize): ImageBitmap? = memoire.get("$cle/$taille")

    suspend fun charger(cle: String, taille: ArtSize): ImageBitmap? {
        if (cle.isEmpty()) return null
        val k = "$cle/$taille"
        val v = version
        memoire.get(k)?.let { return it }
        synchronized(absentes) { if (k in absentes) return null }
        return withContext(Dispatchers.IO) {
            limite.withPermit {
                memoire.get(k) ?: run {
                    // Une lecture interrompue (défilement rapide) ou en échec
                    // ne dit rien de la pochette : elle sera redemandée.
                    val octets = try {
                        Moteur.attendre().artwork(cle, taille)
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        return@withPermit null
                    }
                    val bmp = octets?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }?.asImageBitmap()
                    // Cache vidé pendant la lecture : image peut-être périmée.
                    synchronized(absentes) {
                        if (v == version) {
                            if (bmp != null) memoire.put(k, bmp) else absentes += k
                        }
                    }
                    bmp
                }
            }
        }
    }

    /**
     * Rend la mémoire des images sans rien périmer : celles qui sont à l'écran
     * restent affichées, les autres seront relues dans le cache de Rust.
     */
    fun alleger() = memoire.evictAll()

    /** Oublie tout : pochettes changées sur disque, ou cache de Rust vidé. */
    fun vider() {
        synchronized(absentes) {
            version++
            memoire.evictAll()
            absentes.clear()
        }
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
    // Après une analyse, l'image en place reste affichée le temps de relire.
    val version = CachePochettes.version
    val affichee = remember(k, taille) { mutableIntStateOf(version) }
    LaunchedEffect(k, taille, version) {
        if (image.value == null || affichee.intValue != version) image.value = CachePochettes.charger(k, taille)
        affichee.intValue = version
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
