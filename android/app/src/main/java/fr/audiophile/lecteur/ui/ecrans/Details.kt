package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.trn
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.AlbumInfo
import fr.audiophile.lecteur.core.ArtSize
import fr.audiophile.lecteur.core.ArtistDetail
import fr.audiophile.lecteur.core.FolderEntry
import fr.audiophile.lecteur.core.FolderListing
import fr.audiophile.lecteur.core.ListContext
import fr.audiophile.lecteur.core.SmartPlaylist
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.core.TrackSet
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.Badges
import fr.audiophile.lecteur.ui.components.BibliothequeVide
import fr.audiophile.lecteur.ui.components.Chargement
import fr.audiophile.lecteur.ui.components.EtatVide
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MargeEcran
import fr.audiophile.lecteur.ui.components.MenuAlbum
import fr.audiophile.lecteur.ui.components.MenuArtiste
import fr.audiophile.lecteur.ui.components.MenuDossier
import fr.audiophile.lecteur.ui.components.MenuGenre
import fr.audiophile.lecteur.ui.components.MenuIntelligente
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.TitreSection
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.formatDureeLongue
import fr.audiophile.lecteur.ui.components.paysageCompact
import fr.audiophile.lecteur.ui.components.rememberRetour
import fr.audiophile.lecteur.ui.Domaines
import fr.audiophile.lecteur.ui.donnees

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BarreRetour(titre: String, actions: @Composable () -> Unit = {}) {
    val retour = rememberRetour()
    TopAppBar(
        title = { Text(titre, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        navigationIcon = {
            IconButton(onClick = retour) { Icon(Icons.AutoMirrored.Rounded.ArrowBack, tr(R.string.back)) }
        },
        actions = { actions() },
        // Barre plus basse en paysage : la hauteur va au contenu.
        expandedHeight = if (paysageCompact()) 52.dp else TopAppBarDefaults.TopAppBarExpandedHeight,
        // Les marges système sont déjà appliquées par l'échafaudage de Racine.
        windowInsets = WindowInsets(0, 0, 0, 0),
    )
}

/** Bouton « Plus d'options » de la barre de titre, qui ouvre le menu de la collection affichée. */
@Composable
private fun BoutonOptions(onClick: () -> Unit) {
    IconButton(onClick = onClick) { Icon(Icons.Rounded.MoreVert, tr(R.string.more_options)) }
}

// ----------------------------------------------------------------------
// Album
// ----------------------------------------------------------------------

@Composable
fun EcranAlbum(cle: String) {
    val nav = LocalNav.current
    val album = donnees<AlbumInfo?>("album", null, Domaines.MORCEAUX, cle) { album(cle) }
    val charges = donnees("album.titres", emptyList<TrackInfo>(), Domaines.MORCEAUX, cle) { albumTracks(cle) }
    val morceaux = charges.orEmpty()
    val plusieursDisques = remember(morceaux) { morceaux.map { it.discNo }.distinct().size > 1 }
    val compact = paysageCompact()
    var menu by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        BarreRetour(album?.title ?: "") {
            if (album != null) BoutonOptions { menu = true }
        }
        if (charges == null) {
            Chargement()
            return@Column
        }
        val infos: @Composable (Alignment.Horizontal, TextAlign) -> Unit = { alignement, texte ->
            Column(horizontalAlignment = alignement) {
                Text(album?.title ?: "", style = MaterialTheme.typography.headlineSmall, textAlign = texte)
                Text(
                    album?.artist ?: "",
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.primary,
                    modifier = Modifier.clickable(onClickLabel = tr(R.string.go_to_artist)) {
                        album?.artist?.let { nav.navigate(Routes.artiste(it)) }
                    },
                )
                Text(
                    listOfNotNull(
                        album?.genre?.takeIf { it.isNotEmpty() },
                        album?.year?.takeIf { it > 0u }?.toString(),
                        trn(R.plurals.n_tracks, morceaux.size),
                        formatDureeLongue(morceaux.sumOf { it.durationMs }),
                    ).joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    textAlign = texte,
                )
                Spacer(Modifier.height(8.dp))
                album?.let { Badges(it.badges, max = 4) }
            }
        }
        ListeMorceaux(
            morceaux,
            ListContext.COLLECTION,
            numeros = true,
            pochettes = false,
            entete = {
                item {
                    if (compact) {
                        // Paysage : pochette à gauche, informations à droite.
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .padding(horizontal = MargeEcran, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Pochette(
                                album?.artKey,
                                Modifier.size(150.dp),
                                taille = ArtSize.GRANDE,
                                forme = MaterialTheme.shapes.large,
                                description = album?.let { tr(R.string.artwork_of, it.title) },
                            )
                            Spacer(Modifier.width(20.dp))
                            Column(Modifier.weight(1f)) { infos(Alignment.Start, TextAlign.Start) }
                        }
                    } else {
                        Column(
                            Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 40.dp, vertical = 8.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Pochette(
                                album?.artKey,
                                Modifier.size(260.dp),
                                taille = ArtSize.GRANDE,
                                forme = MaterialTheme.shapes.large,
                                description = album?.let { tr(R.string.artwork_of, it.title) },
                            )
                            Spacer(Modifier.height(16.dp))
                            infos(Alignment.CenterHorizontally, TextAlign.Center)
                        }
                    }
                }
                item { BoutonsLecture(morceaux) }
                if (plusieursDisques) {
                    item {
                        Text(
                            tr(R.string.multiple_discs),
                            Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            },
        )
    }
    val a = album
    if (menu && a != null) MenuAlbum(a) { menu = false }
}

// ----------------------------------------------------------------------
// Artiste
// ----------------------------------------------------------------------

@Composable
fun EcranArtiste(nom: String) {
    val detail = donnees<ArtistDetail?>("artiste", null, Domaines.MORCEAUX, nom) { artistDetail(nom) }
    val compact = paysageCompact()
    var menu by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        BarreRetour(nom) {
            if (detail != null) BoutonOptions { menu = true }
        }
        val d = detail ?: return@Column
        val pochette = d.albums.firstOrNull()?.artKey ?: d.tracks.firstOrNull()?.artKey
        val resume = "${trn(R.plurals.n_albums, d.albums.size)} · ${trn(R.plurals.n_tracks, d.tracks.size)} · ${formatDureeLongue(d.totalDurationMs)}"
        ListeMorceaux(d.tracks, ListContext.COLLECTION, entete = {
            item {
                if (compact) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .padding(horizontal = MargeEcran, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Pochette(pochette, Modifier.size(96.dp), forme = CircleShape)
                        Spacer(Modifier.width(20.dp))
                        Column(Modifier.weight(1f)) {
                            Text(d.name, style = MaterialTheme.typography.headlineSmall)
                            Text(resume, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                } else {
                    Column(Modifier.fillMaxWidth().padding(16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                        Pochette(pochette, Modifier.size(160.dp), forme = CircleShape)
                        Spacer(Modifier.height(12.dp))
                        Text(d.name, style = MaterialTheme.typography.headlineSmall, textAlign = TextAlign.Center)
                        Text(resume, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            item { BoutonsLecture(d.tracks) }
            if (d.albums.isNotEmpty()) {
                item { TitreSection(tr(R.string.albums)) }
                item {
                    LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                        items(d.albums, key = { it.key }) { a -> CarteAlbum(a, Modifier.width(150.dp)) }
                    }
                }
            }
            item { TitreSection(tr(R.string.tracks)) }
        })
        if (menu) MenuArtiste(d.name, pochette, resume) { menu = false }
    }
}

// ----------------------------------------------------------------------
// Genre
// ----------------------------------------------------------------------

@Composable
fun EcranGenre(nom: String) {
    val charges = donnees("genre.titres", emptyList<TrackInfo>(), Domaines.MORCEAUX, nom) { genreTracks(nom) }
    val morceaux = charges.orEmpty()
    var menu by remember { mutableStateOf(false) }
    val resume = "${trn(R.plurals.n_tracks, morceaux.size)} · ${formatDureeLongue(morceaux.sumOf { it.durationMs })}"
    Column(Modifier.fillMaxSize()) {
        BarreRetour(nom) {
            if (morceaux.isNotEmpty()) BoutonOptions { menu = true }
        }
        if (charges == null) {
            Chargement()
            return@Column
        }
        ListeMorceaux(morceaux, ListContext.COLLECTION, entete = {
            item {
                Text(
                    resume,
                    Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            item { BoutonsLecture(morceaux) }
        })
    }
    if (menu) MenuGenre(nom, morceaux.firstOrNull()?.artKey, resume) { menu = false }
}

// ----------------------------------------------------------------------
// Dossiers
// ----------------------------------------------------------------------

@Composable
fun EcranDossier(chemin: String?) {
    var menu by remember { mutableStateOf(false) }
    val nom = chemin?.substringAfterLast('/') ?: tr(R.string.tab_folders)
    Column(Modifier.fillMaxSize()) {
        BarreRetour(nom) {
            if (chemin != null) BoutonOptions { menu = true }
        }
        ContenuDossier(chemin)
    }
    if (menu && chemin != null) MenuDossier(chemin, nom, null, chemin) { menu = false }
}

/** Navigateur hiérarchique des dossiers (racines puis sous-dossiers). */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ContenuDossier(chemin: String?) {
    val nav = LocalNav.current
    val haptique = LocalHapticFeedback.current
    var menu by remember { mutableStateOf<FolderEntry?>(null) }
    val liste = donnees<FolderListing?>("dossier", null, Domaines.MORCEAUX, chemin) { folder(chemin) }
    val l = liste ?: return Chargement()
    if (l.folders.isEmpty() && l.tracks.isEmpty()) {
        BibliothequeVide(Icons.Rounded.FolderOpen, tr(R.string.empty_folder), tr(R.string.empty_folder_text))
        return
    }
    ListeMorceaux(l.tracks, ListContext.COLLECTION, numeros = false, entete = {
        if (chemin != null) {
            item {
                Row(
                    Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        l.path,
                        Modifier.weight(1f),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    IconButton(onClick = {
                        Moteur.commander { playCollection(TrackSet.Dossier(chemin), false) }
                    }) { Icon(Icons.Rounded.PlayArrow, tr(R.string.play_whole_folder)) }
                }
            }
        }
        items(l.folders, key = { it.path }) { f ->
            Row(
                Modifier
                    .fillMaxWidth()
                    .combinedClickable(
                        onClickLabel = tr(R.string.open_folder),
                        onLongClickLabel = tr(R.string.more_options),
                        onLongClick = appuiLong(haptique) { menu = f },
                        onClick = { nav.navigate(Routes.dossier(f.path)) },
                    )
                    .padding(horizontal = MargeEcran, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.Folder, null, Modifier.size(40.dp), tint = MaterialTheme.colorScheme.secondary)
                Spacer(Modifier.width(14.dp))
                Column(Modifier.weight(1f)) {
                    Text(f.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(
                        trn(R.plurals.n_tracks, f.trackCount.toInt()),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Pochette(f.artKey, Modifier.size(40.dp))
            }
        }
    })
    menu?.let { f ->
        MenuDossier(f.path, f.name, f.artKey, trn(R.plurals.n_tracks, f.trackCount.toInt())) { menu = null }
    }
}

// ----------------------------------------------------------------------
// Playlist intelligente
// ----------------------------------------------------------------------

@Composable
fun EcranPlaylistIntelligente(type: SmartPlaylist) {
    val domaines = when (type) {
        SmartPlaylist.PLUS_ECOUTES, SmartPlaylist.JAMAIS_ECOUTES, SmartPlaylist.A_REDECOUVRIR -> Domaines.HISTORIQUE
        else -> Domaines.MORCEAUX
    }
    val charges = donnees("intelligente", emptyList<TrackInfo>(), domaines, type) { smartPlaylist(type) }
    val morceaux = charges.orEmpty()
    val titre = TITRES_INTELLIGENTS[type] ?: ""
    var menu by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        BarreRetour(titre) {
            if (morceaux.isNotEmpty()) BoutonOptions { menu = true }
        }
        if (charges == null) {
            Chargement()
            return@Column
        }
        if (morceaux.isEmpty()) {
            EtatVide(Icons.Rounded.FolderOpen, tr(R.string.empty_list), tr(R.string.empty_list_text))
            return@Column
        }
        ListeMorceaux(morceaux, ListContext.COLLECTION, entete = {
            item {
                Text(
                    "${trn(R.plurals.n_tracks, morceaux.size)} · ${formatDureeLongue(morceaux.sumOf { it.durationMs })}",
                    Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            item { BoutonsLecture(morceaux) }
        })
    }
    if (menu) MenuIntelligente(type, titre) { menu = false }
}

@Composable
internal fun rememberBool(initial: Boolean = false) = remember { mutableStateOf(initial) }
