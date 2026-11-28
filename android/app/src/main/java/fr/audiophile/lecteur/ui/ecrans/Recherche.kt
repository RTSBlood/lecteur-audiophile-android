package fr.audiophile.lecteur.ui.ecrans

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
import fr.audiophile.lecteur.ui.components.pluriel
import kotlinx.coroutines.delay

/** Recherche instantanée (FTS5) dans les titres, artistes, albums, genres et dossiers. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun EcranRecherche() {
    val nav = LocalNav.current
    var requete by rememberSaveable { mutableStateOf("") }
    var resultats by remember { mutableStateOf<SearchResults?>(null) }
    val focus = remember { FocusRequester() }
    val haptique = LocalHapticFeedback.current
    var menuArtiste by remember { mutableStateOf<ArtistInfo?>(null) }
    var menuGenre by remember { mutableStateOf<GenreInfo?>(null) }
    var menuDossier by remember { mutableStateOf<FolderEntry?>(null) }

    LaunchedEffect(Unit) { focus.requestFocus() }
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
            IconButton(onClick = { nav.popBackStack() }) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, "Retour") }
            TextField(
                value = requete,
                onValueChange = { requete = it },
                placeholder = { Text("Titres, artistes, albums, genres, dossiers…") },
                singleLine = true,
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(focus),
                trailingIcon = {
                    if (requete.isNotEmpty()) {
                        IconButton(onClick = { requete = "" }) { Icon(Icons.Rounded.Close, "Effacer") }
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
                EtatVide(Icons.Rounded.SearchOff, "Aucun résultat", "Essayez avec d'autres mots-clés.")
            else -> ListeMorceaux(r.tracks, ListContext.BIBLIOTHEQUE, entete = {
                if (r.artists.isNotEmpty()) {
                    item { TitreSection("Artistes") }
                    item {
                        LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                            items(r.artists, key = { it.name }) { a ->
                                Column(
                                    Modifier
                                        .width(96.dp)
                                        .combinedClickable(
                                            onClickLabel = "Ouvrir l'artiste",
                                            onLongClickLabel = "Plus d'options",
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
                    item { TitreSection("Albums") }
                    item {
                        LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                            items(r.albums, key = { it.key }) { a -> CarteAlbum(a, Modifier.width(140.dp)) }
                        }
                    }
                }
                if (r.genres.isNotEmpty() || r.folders.isNotEmpty()) {
                    item { TitreSection("Genres et dossiers") }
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
                        TitreSection("Morceaux") {
                            Text(
                                pluriel(r.tracks.size, "résultat"),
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
        val detail = "${pluriel(a.albumCount.toInt(), "album")} · ${pluriel(a.trackCount.toInt(), "morceau", "morceaux")}"
        MenuArtiste(a.name, a.artKey, detail) { menuArtiste = null }
    }
    menuGenre?.let { g -> MenuGenre(g.name, g.artKey, pluriel(g.trackCount.toInt(), "morceau", "morceaux")) { menuGenre = null } }
    menuDossier?.let { f ->
        MenuDossier(f.path, f.name, f.artKey, pluriel(f.trackCount.toInt(), "morceau", "morceaux")) { menuDossier = null }
    }
}
