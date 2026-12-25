package fr.audiophile.lecteur.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import fr.audiophile.lecteur.core.LibraryDomain
import fr.audiophile.lecteur.core.MusicEngine
import fr.audiophile.lecteur.engine.Moteur

/** Parties de la bibliothèque dont dépendent les écrans. */
object Domaines {
    val MORCEAUX = setOf(LibraryDomain.MORCEAUX)
    val FAVORIS = setOf(LibraryDomain.FAVORIS, LibraryDomain.MORCEAUX)
    val PLAYLISTS = setOf(LibraryDomain.PLAYLISTS, LibraryDomain.MORCEAUX)
    val HISTORIQUE = setOf(LibraryDomain.HISTORIQUE, LibraryDomain.MORCEAUX)
}

/**
 * Dernières listes lues, pour qu'un retour depuis le lecteur ou un sous-écran
 * soit immédiat : relire et recopier 10 000 titres depuis Rust prend plusieurs
 * dixièmes de seconde sur un téléphone. Une liste périmée s'affiche aussi, le
 * temps de lire la nouvelle. Vidé quand Android réclame de la mémoire.
 */
object CacheDonnees {
    private const val MAX = 12

    class Entree(val versions: List<Int>, val valeur: Any?)

    private val entrees = object : LinkedHashMap<List<Any?>, Entree>(16, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<List<Any?>, Entree>?): Boolean = size > MAX
    }

    @Synchronized
    fun lire(cle: List<Any?>): Entree? = entrees[cle]

    @Synchronized
    fun garder(cle: List<Any?>, versions: List<Int>, valeur: Any?) {
        entrees[cle] = Entree(versions, valeur)
    }

    @Synchronized
    fun vider() = entrees.clear()
}

/**
 * Charge des données du moteur. Elles ne sont rechargées que si une partie
 * de la bibliothèque dont elles dépendent (`domaines`) a changé : ajouter un
 * favori ne recharge pas la liste de tous les titres. L'ancienne valeur reste
 * affichée pendant le rechargement (pas de clignotement).
 *
 * `nom` identifie la requête et `cles` ses paramètres : ensemble, ils désignent
 * la valeur gardée dans [CacheDonnees].
 *
 * `null` tant que rien n'est encore chargé : l'écran montre `Chargement` et non
 * « Aucun morceau », et une liste dessinée seulement une fois remplie retrouve
 * sa position au retour. `defaut` : valeur en cas d'erreur.
 */
@Composable
fun <T> donnees(
    nom: String,
    defaut: T,
    domaines: Set<LibraryDomain>,
    vararg cles: Any?,
    bloc: MusicEngine.() -> T,
): T? {
    val toutes by Moteur.versions.collectAsState()
    val versions = domaines.map { toutes.de(it) }
    val cle = listOf(nom, *cles)
    @Suppress("UNCHECKED_CAST")
    fun gardee() = CacheDonnees.lire(cle)?.let { it.versions to it.valeur as T }
    val v by produceState<T?>(gardee()?.second, versions, *cles) {
        gardee()?.let { (lues, valeur) ->
            value = valeur
            if (lues == versions) return@produceState
        }
        // `null` : la lecture a échoué, il n'y a rien à garder.
        val lue = Moteur.lire<CacheDonnees.Entree?>(null) { CacheDonnees.Entree(versions, bloc()) }
        if (lue != null) CacheDonnees.garder(cle, versions, lue.valeur)
        @Suppress("UNCHECKED_CAST")
        value = if (lue != null) lue.valeur as T else value ?: defaut
    }
    return v
}
