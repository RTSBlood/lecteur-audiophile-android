package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.trn
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.SearchOff
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.ArtistInfo
import fr.audiophile.lecteur.core.FolderEntry
import fr.audiophile.lecteur.core.GenreInfo
import fr.audiophile.lecteur.core.ListContext
import fr.audiophile.lecteur.core.SearchResults
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.EtatVide
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MargeEcran
import fr.audiophile.lecteur.ui.components.MenuArtiste
import fr.audiophile.lecteur.ui.components.MenuDossier
import fr.audiophile.lecteur.ui.components.MenuGenre
import fr.audiophile.lecteur.ui.components.PuceAppuiLong
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.TitreSection
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.rememberRetour
import kotlinx.coroutines.delay

/** Recherche instantanée (FTS5) dans les titres, artistes, albums, genres et dossiers. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun EcranRecherche() {
    val nav = LocalNav.current
    val retour = rememberRetour()
    var requete by rememberSaveable { mutableStateOf("") }
    var resultats by remember { mutableStateOf<SearchResults?>(null) }
    val focus = remember { FocusRequester() }
    val haptique = LocalHapticFeedback.current
    var menuArtiste by remember { mutableStateOf<ArtistInfo?>(null) }
    var menuGenre by remember { mutableStateOf<GenreInfo?>(null) }
    var menuDossier by remember { mutableStateOf<FolderEntry?>(null) }

    // À l'ouverture seulement : au retour d'un album, le clavier masquerait les résultats.
    var clavierOuvert by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (!clavierOuvert) {
            clavierOuvert = true
            focus.requestFocus()
        }
    }
    LaunchedEffect(requete) {
        if (requete.isBlank()) {
            resultats = null
            return@LaunchedEffect
        }
        delay(180)
        resultats = Moteur.lire<SearchResults?>(null) { search(requete, 50u) }
    }

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.padding(8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton(onClick = retour) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, tr(R.string.back)) }
            TextField(
                value = requete,
                onValueChange = { requete = it },
                placeholder = { Text(tr(R.string.search_hint)) },
                singleLine = true,
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(focus),
                trailingIcon = {
                    if (requete.isNotEmpty()) {
                        IconButton(onClick = { requete = "" }) { Icon(Icons.Rounded.Close, tr(R.string.clear)) }
                    }
                },
                colors = TextFieldDefaults.colors(
                    focusedIndicatorColor = Color.Transparent,
                    unfocusedIndicatorColor = Color.Transparent,
                ),
                shape = MaterialTheme.shapes.extraLarge,
            )
        }
        val r = resultats
        when {
            r == null -> Unit
            r.tracks.isEmpty() && r.albums.isEmpty() && r.artists.isEmpty() && r.genres.isEmpty() && r.folders.isEmpty() ->
                EtatVide(Icons.Rounded.SearchOff, tr(R.string.no_results), tr(R.string.no_results_text))
            else -> ListeMorceaux(r.tracks, ListContext.BIBLIOTHEQUE, entete = {
                if (r.artists.isNotEmpty()) {
                    item { TitreSection(tr(R.string.artists)) }
                    item {
                        LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                            items(r.artists, key = { it.name }) { a ->
                                Column(
                                    Modifier
                                        .width(96.dp)
                                        .combinedClickable(
                                            onClickLabel = tr(R.string.open_artist),
                                            onLongClickLabel = tr(R.string.more_options),
                                            onLongClick = appuiLong(haptique) { menuArtiste = a },
                                            onClick = { nav.navigate(Routes.artiste(a.name)) },
                                        )
                                        .padding(6.dp),
                                    horizontalAlignment = Alignment.CenterHorizontally,
                                ) {
                                    Pochette(a.artKey, Modifier.size(80.dp), forme = CircleShape)
                                    Text(a.name, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall)
                                }
                            }
                        }
                    }
                }
                if (r.albums.isNotEmpty()) {
                    item { TitreSection(tr(R.string.albums)) }
                    item {
                        LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                            items(r.albums, key = { it.key }) { a -> CarteAlbum(a, Modifier.width(140.dp)) }
                        }
                    }
                }
                if (r.genres.isNotEmpty() || r.folders.isNotEmpty()) {
                    item { TitreSection(tr(R.string.genres_and_folders)) }
                    item {
                        LazyRow(contentPadding = PaddingValues(horizontal = MargeEcran)) {
                            items(r.genres, key = { "g" + it.name }) { g ->
                                PuceAppuiLong(
                                    g.name,
                                    onToucher = { nav.navigate(Routes.genre(g.name)) },
                                    onAppuiLong = { menuGenre = g },
                                    modifier = Modifier.padding(end = 8.dp),
                                )
                            }
                            items(r.folders, key = { "d" + it.path }) { f ->
                                PuceAppuiLong(
                                    f.name,
                                    onToucher = { nav.navigate(Routes.dossier(f.path)) },
                                    onAppuiLong = { menuDossier = f },
                                    modifier = Modifier.padding(end = 8.dp),
                                    icone = Icons.Rounded.Folder,
                                )
                            }
                        }
                    }
                }
                if (r.tracks.isNotEmpty()) {
                    item {
                        TitreSection(tr(R.string.tracks)) {
                            Text(
                                trn(R.plurals.n_results, r.tracks.size),
                                Modifier.padding(end = 8.dp),
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            })
        }
        Spacer(Modifier.fillMaxWidth())
    }
    menuArtiste?.let { a ->
        val detail = "${trn(R.plurals.n_albums, a.albumCount.toInt())} · ${trn(R.plurals.n_tracks, a.trackCount.toInt())}"
        MenuArtiste(a.name, a.artKey, detail) { menuArtiste = null }
    }
    menuGenre?.let { g -> MenuGenre(g.name, g.artKey, trn(R.plurals.n_tracks, g.trackCount.toInt())) { menuGenre = null } }
    menuDossier?.let { f ->
        MenuDossier(f.path, f.name, f.artKey, trn(R.plurals.n_tracks, f.trackCount.toInt())) { menuDossier = null }
    }
}
