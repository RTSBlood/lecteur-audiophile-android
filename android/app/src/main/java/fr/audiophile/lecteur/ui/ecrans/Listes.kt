package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.Sort
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.AlbumInfo
import fr.audiophile.lecteur.core.ListContext
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.Badges
import fr.audiophile.lecteur.ui.components.BarreAlphabetique
import fr.audiophile.lecteur.ui.components.BulleLettre
import fr.audiophile.lecteur.ui.components.LARGEUR_ALPHABET
import fr.audiophile.lecteur.ui.components.LigneMorceau
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MargeEcran
import fr.audiophile.lecteur.ui.components.MenuAlbum
import fr.audiophile.lecteur.ui.components.MenuMorceau
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.Routes
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Lecture après un toucher sur un morceau. Dans un album, une playlist, un
 * dossier, un genre ou chez un artiste ([ListContext.COLLECTION]), la liste
 * est lue à partir de ce morceau ; dans les titres, les favoris, la recherche
 * et l'accueil ([ListContext.BIBLIOTHEQUE]), le moteur applique le réglage
 * « En touchant un morceau » (ce morceau seul par défaut).
 */
fun lireDepuis(liste: List<TrackInfo>, index: Int, contexte: ListContext) {
    if (liste.isEmpty() || index !in liste.indices) return
    val ids = liste.map { it.id }
    Moteur.commander { playFromList(ids, index.toUInt(), contexte) }
}

/** Lecture volontaire de toute la liste (boutons « Lecture » et « Aléatoire »). */
fun lireTout(liste: List<TrackInfo>, aleatoire: Boolean = false) {
    if (liste.isEmpty()) return
    val ids = liste.map { it.id }
    val depart = if (aleatoire) ids.indices.random() else 0
    Moteur.commander { playTracks(ids, depart.toUInt(), aleatoire) }
}

/**
 * Boutons « Lecture » et « Aléatoire ». Marges et icônes réduites pour que
 * « Lecture aléatoire » tienne sur une ligne dès 360 dp de large, même à côté
 * de la barre alphabétique ; avec une grande police, le texte passe à la ligne
 * et les deux boutons grandissent ensemble.
 */
@Composable
fun BoutonsLecture(liste: List<TrackInfo>, modifier: Modifier = Modifier) {
    val marges = PaddingValues(horizontal = 6.dp, vertical = 8.dp)
    Row(
        modifier.padding(horizontal = MargeEcran, vertical = 8.dp).height(IntrinsicSize.Min),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val taille = Modifier.weight(1f).fillMaxHeight().heightIn(min = 48.dp)
        Button(onClick = { lireTout(liste) }, enabled = liste.isNotEmpty(), modifier = taille, contentPadding = marges) {
            Icon(Icons.Rounded.PlayArrow, null, Modifier.size(20.dp))
            Spacer(Modifier.width(6.dp))
            Text(tr(R.string.play))
        }
        FilledTonalButton(
            onClick = { lireTout(liste, aleatoire = true) },
            enabled = liste.isNotEmpty(),
            modifier = taille,
            contentPadding = marges,
        ) {
            Icon(Icons.Rounded.Shuffle, null, Modifier.size(20.dp))
            Spacer(Modifier.width(6.dp))
            Text(tr(R.string.shuffle))
        }
    }
}

/**
 * Liste de morceaux avec surlignage du morceau en cours et menu contextuel.
 * `contexte` détermine ce que lit un toucher (voir [lireDepuis]).
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ListeMorceaux(
    morceaux: List<TrackInfo>,
    contexte: ListContext,
    modifier: Modifier = Modifier,
    etat: LazyListState = rememberLazyListState(),
    numeros: Boolean = false,
    pochettes: Boolean = true,
    alphabet: Boolean = false,
    entete: LazyListScope.() -> Unit = {},
    menuExtra: (@Composable (TrackInfo, Int, () -> Unit) -> Unit)? = null,
    onLire: (Int) -> Unit = { lireDepuis(morceaux, it, contexte) },
) {
    val nav = LocalNav.current
    val instantane by Moteur.etat.collectAsState()
    // Ne recompose les lignes que lorsque le morceau courant change, pas à
    // chaque instantané du moteur.
    val idCourant by remember { derivedStateOf { instantane?.current?.id } }
    val favoris by Moteur.favoris.collectAsState()
    var menu by remember { mutableStateOf<Pair<TrackInfo, Int>?>(null) }
    var lettre by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()

    LaunchedEffect(lettre) {
        if (lettre != null) {
            delay(700)
            lettre = null
        }
    }

    val lettres = remember(morceaux, alphabet) {
        if (alphabet) morceaux.asSequence().map { it.letter }.filter { it.isNotEmpty() }.distinct().toList() else emptyList()
    }
    // Les playlists peuvent contenir deux fois le même morceau.
    val unique = remember(morceaux) { morceaux.size == morceaux.asSequence().map { it.id }.distinct().count() }
    Box(modifier.fillMaxSize()) {
        // La barre alphabétique ne recouvre ni les menus ni les durées.
        val marge = if (lettres.size > 1) LARGEUR_ALPHABET else 0.dp
        LazyColumn(state = etat, modifier = Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp, end = marge)) {
            entete()
            itemsIndexed(
                morceaux,
                key = { i, t -> if (unique) t.id else "$i-${t.id}" },
                contentType = { _, _ -> "morceau" },
            ) { i, t ->
                LigneMorceau(
                    t = t,
                    enCours = t.id == idCourant,
                    favori = t.id in favoris,
                    onClick = { onLire(i) },
                    onMenu = { menu = t to i },
                    numero = if (numeros) (if (t.trackNo > 0u) t.trackNo.toString() else (i + 1).toString()) else null,
                    afficherPochette = pochettes,
                    modifier = Modifier.animateItem(),
                )
            }
        }
        if (lettres.size > 1) {
            BarreAlphabetique(
                lettres = lettres,
                onLettre = { l ->
                    lettre = l
                    val i = morceaux.indexOfFirst { it.letter == l }
                    if (i >= 0) scope.launch { etat.scrollToItem(i + etat.layoutInfo.totalItemsCount - morceaux.size) }
                },
                modifier = Modifier.align(Alignment.CenterEnd),
            )
            BulleLettre(lettre, Modifier.align(Alignment.Center))
        }
    }
    menu?.let { (t, i) ->
        MenuMorceau(
            t,
            onFermer = { menu = null },
            nav = nav,
            extra = menuExtra?.let { e -> @Composable { fermer: () -> Unit -> e(t, i, fermer) } },
        )
    }
}

/** Sélecteur de tri. */
@Composable
fun <T> MenuTri(options: List<Pair<T, String>>, actuel: T, onChoix: (T) -> Unit) {
    var ouvert by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { ouvert = true }) { Icon(Icons.AutoMirrored.Rounded.Sort, tr(R.string.sort)) }
        DropdownMenu(expanded = ouvert, onDismissRequest = { ouvert = false }) {
            options.forEach { (v, libelle) ->
                DropdownMenuItem(
                    text = {
                        Text(libelle, color = if (v == actuel) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface)
                    },
                    onClick = {
                        ouvert = false
                        onChoix(v)
                    },
                )
            }
        }
    }
}

/** Vignette d'album (grilles et rangées) : toucher pour l'ouvrir, appui long pour son menu. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun CarteAlbum(a: AlbumInfo, modifier: Modifier = Modifier) {
    val nav = LocalNav.current
    val haptique = LocalHapticFeedback.current
    var menu by remember { mutableStateOf(false) }
    Column(
        modifier
            .combinedClickable(
                onClickLabel = tr(R.string.open_album),
                role = Role.Button,
                onLongClickLabel = tr(R.string.more_options),
                onLongClick = appuiLong(haptique) { menu = true },
                onClick = { nav.navigate(Routes.album(a.key)) },
            )
            .padding(6.dp),
    ) {
        Pochette(
            a.artKey,
            Modifier.fillMaxWidth().aspectRatio(1f),
            forme = MaterialTheme.shapes.medium,
            description = tr(R.string.artwork_of, a.title),
        )
        Spacer(Modifier.height(6.dp))
        Text(a.title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
        Text(
            listOf(a.artist, if (a.year > 0u) a.year.toString() else "").filter { it.isNotEmpty() }.joinToString(" · "),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (a.badges.isNotEmpty()) {
            Spacer(Modifier.height(3.dp))
            Badges(a.badges, max = 2)
        }
    }
    if (menu) MenuAlbum(a) { menu = false }
}
