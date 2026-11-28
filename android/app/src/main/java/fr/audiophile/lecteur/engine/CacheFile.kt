package fr.audiophile.lecteur.engine

import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.produceState
import fr.audiophile.lecteur.core.QueueItem
import fr.audiophile.lecteur.core.QueueSlice

/**
 * Accès fenêtré à la file de lecture : la file peut compter des milliers de
 * morceaux ; seules les pages réellement affichées (feuille de la file,
 * pochettes du lecteur, fenêtre Media3) sont lues dans Rust, par tranches de
 * [PAGE] éléments, et gardées en cache jusqu'à la prochaine modification.
 */
object CacheFile {
    const val PAGE = 64
    private const val MAX_PAGES = 24

    private val verrou = Any()
    private var version: ULong? = null
    private val pages = object : LinkedHashMap<Int, List<QueueItem>>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Int, List<QueueItem>>?): Boolean =
            size > MAX_PAGES
    }

    /** La file a changé : les pages en cache ne sont plus valables. */
    fun invalider(v: ULong) {
        synchronized(verrou) {
            if (v != version) {
                version = v
                pages.clear()
            }
        }
    }

    fun enMemoire(i: Int): QueueItem? = synchronized(verrou) {
        if (i < 0) null else pages[i / PAGE]?.getOrNull(i % PAGE)
    }

    /** Élément `i` de la file (lu par page si nécessaire). */
    suspend fun element(i: Int): QueueItem? {
        if (i < 0) return null
        enMemoire(i)?.let { return it }
        val page = i / PAGE
        val tranche = Moteur.lire<QueueSlice?>(null) { queueSlice((page * PAGE).toUInt(), PAGE.toUInt()) } ?: return null
        synchronized(verrou) {
            // Une tranche lue pendant une modification de la file n'est pas
            // mise en cache (l'événement de modification va suivre).
            if (version == null || tranche.version == version) {
                version = tranche.version
                pages[page] = tranche.items
            }
        }
        return tranche.items.getOrNull(i % PAGE)
    }

    /** Fenêtre `[debut, debut + n)` en un seul appel (Media3). */
    suspend fun fenetre(debut: Int, n: Int): QueueSlice? =
        Moteur.lire<QueueSlice?>(null) { queueSlice(debut.coerceAtLeast(0).toUInt(), n.coerceAtLeast(0).toUInt()) }
}

/** Élément `index` de la file pour Compose, rechargé quand la file change. */
@Composable
fun elementFile(index: Int, version: ULong?): State<QueueItem?> =
    produceState(CacheFile.enMemoire(index), index, version) {
        value = CacheFile.element(index)
    }
