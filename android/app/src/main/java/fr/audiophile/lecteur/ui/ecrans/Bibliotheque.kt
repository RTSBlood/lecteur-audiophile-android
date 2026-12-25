package fr.audiophile.lecteur.ui.ecrans

import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.trn
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.LibraryMusic
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ScrollableTabRow
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.core.AlbumInfo
import fr.audiophile.lecteur.core.AlbumSort
import fr.audiophile.lecteur.core.ArtistInfo
import fr.audiophile.lecteur.core.GenreInfo
import fr.audiophile.lecteur.core.LibraryStats
import fr.audiophile.lecteur.core.ListContext
import fr.audiophile.lecteur.core.PlaybackStatus
import fr.audiophile.lecteur.core.SmartPlaylist
import fr.audiophile.lecteur.core.TrackInfo
import fr.audiophile.lecteur.core.TrackSort
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.BarreAlphabetique
import fr.audiophile.lecteur.ui.components.BibliothequeVide
import fr.audiophile.lecteur.ui.components.BulleLettre
import fr.audiophile.lecteur.ui.components.Chargement
import fr.audiophile.lecteur.ui.components.EtatVide
import fr.audiophile.lecteur.ui.components.LARGEUR_ALPHABET
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.MargeEcran
import fr.audiophile.lecteur.ui.components.MenuArtiste
import fr.audiophile.lecteur.ui.components.MenuGenre
import fr.audiophile.lecteur.ui.components.MenuIntelligente
import fr.audiophile.lecteur.ui.components.MenuMorceau
import fr.audiophile.lecteur.ui.components.PuceAppuiLong
import fr.audiophile.lecteur.ui.components.Pochette
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.TitreSection
import fr.audiophile.lecteur.ui.components.appuiLong
import fr.audiophile.lecteur.ui.components.formatDureeLongue
import fr.audiophile.lecteur.ui.components.paysageCompact
import fr.audiophile.lecteur.ui.CarteArrierePlan
import fr.audiophile.lecteur.ui.Domaines
import fr.audiophile.lecteur.ui.donnees
import kotlinx.coroutines.launch

private val ONGLETS get() = listOf(
    tr(R.string.tab_home), tr(R.string.tab_tracks), tr(R.string.artists), tr(R.string.albums),
    tr(R.string.tab_genres), tr(R.string.tab_folders), tr(R.string.tab_playlists), tr(R.string.tab_favorites),
)

val TITRES_INTELLIGENTS get() = mapOf(
    SmartPlaylist.PLUS_ECOUTES to tr(R.string.smart_most_played),
    SmartPlaylist.AJOUTS_RECENTS to tr(R.string.smart_recently_added),
    SmartPlaylist.JAMAIS_ECOUTES to tr(R.string.smart_never_played),
    SmartPlaylist.HAUTE_RESOLUTION to tr(R.string.smart_high_res),
    SmartPlaylist.SON_IMMERSIF to tr(R.string.smart_immersive),
    SmartPlaylist.SANS_PERTE to tr(R.string.smart_lossless),
    SmartPlaylist.A_REDECOUVRIR to tr(R.string.smart_rediscover),
)

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun EcranBibliotheque() {
    val nav = LocalNav.current
    // L'état du pager est sauvegardé : retour sur le même onglet après navigation.
    val pager = rememberPagerState { ONGLETS.size }
    val scope = rememberCoroutineScope()

    val onglets: @Composable (Modifier, Dp, Boolean) -> Unit = { m, marge, separateur ->
        ScrollableTabRow(
            selectedTabIndex = pager.currentPage,
            modifier = m,
            edgePadding = marge,
            divider = { if (separateur) HorizontalDivider() },
        ) {
            ONGLETS.forEachIndexed { i, titre ->
                Tab(
                    selected = pager.currentPage == i,
                    onClick = { scope.launch { pager.animateScrollToPage(i) } },
                    text = { Text(titre) },
                )
            }
        }
    }
    val actions: @Composable () -> Unit = {
        IconButton(onClick = { nav.navigate(Routes.RECHERCHE) }) { Icon(Icons.Rounded.Search, tr(R.string.search)) }
        IconButton(onClick = { nav.navigate(Routes.REGLAGES) }) { Icon(Icons.Rounded.Settings, tr(R.string.settings)) }
    }

    Column(Modifier.fillMaxSize()) {
        if (paysageCompact()) {
            // Paysage : titre, onglets et actions sur une seule ligne, pour
            // laisser la hauteur de l'écran au contenu.
            Row(
                Modifier
                    .fillMaxWidth()
                    .height(52.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    tr(R.string.library),
                    style = MaterialTheme.typography.titleLarge,
                    maxLines = 1,
                    modifier = Modifier.padding(start = MargeEcran, end = 8.dp),
                )
                onglets(Modifier.weight(1f), 0.dp, false)
                actions()
            }
            HorizontalDivider()
        } else {
            TopAppBar(
                title = { Text(tr(R.string.library), style = MaterialTheme.typography.headlineSmall) },
                actions = { actions() },
                // Les marges système sont déjà appliquées par l'échafaudage de Racine.
                windowInsets = WindowInsets(0, 0, 0, 0),
            )
            onglets(Modifier.fillMaxWidth(), MargeEcran, true)
        }
        HorizontalPager(state = pager, modifier = Modifier.fillMaxSize(), beyondViewportPageCount = 1) { p ->
            when (p) {
                0 -> OngletAccueil { pager.requestScrollToPage(it) }
                1 -> OngletTitres()
                2 -> OngletArtistes()
                3 -> OngletAlbums()
                4 -> OngletGenres()
                5 -> ContenuDossier(null)
                6 -> OngletPlaylists()
                7 -> OngletFavoris()
            }
        }
    }
}

// ----------------------------------------------------------------------
// Accueil
// ----------------------------------------------------------------------

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun OngletAccueil(allerA: (Int) -> Unit) {
    val nav = LocalNav.current
    val haptique = LocalHapticFeedback.current
    var menuMorceau by remember { mutableStateOf<TrackInfo?>(null) }
    var menuIntelligente by remember { mutableStateOf<SmartPlaylist?>(null) }
    val etat by Moteur.etat.collectAsState()
    val recentsLus = donnees("recents", emptyList<TrackInfo>(), Domaines.HISTORIQUE) { recentlyPlayed(20u) }
    val ajoutsLus = donnees("ajouts", emptyList<AlbumInfo>(), Domaines.MORCEAUX) { recentAlbums(20u) }
    val stats = donnees<LibraryStats?>("bilan", null, Domaines.MORCEAUX) { stats() }

    // Tout d'un coup : l'accueil retrouve sa position au retour.
    if (recentsLus == null || ajoutsLus == null) {
        Chargement()
        return
    }
    val recents: List<TrackInfo> = recentsLus
    val ajouts: List<AlbumInfo> = ajoutsLus

    if (stats != null && stats.tracks == 0u) {
        BibliothequeVide(
            Icons.Rounded.LibraryMusic,
            tr(R.string.library_empty),
            tr(R.string.library_empty_text),
            action = tr(R.string.open_settings),
            onAction = { nav.navigate(Routes.REGLAGES) },
        )
        return
    }

    LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
        item { CarteArrierePlan() }
        etat?.current?.let { t ->
            item {
                Card(
                    Modifier
                        .fillMaxWidth()
                        .padding(MargeEcran)
                        .clickable { nav.navigate(Routes.LECTURE) },
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerHigh),
                ) {
                    Row(Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Pochette(t.artKey, Modifier.size(72.dp), forme = MaterialTheme.shapes.medium)
                        Spacer(Modifier.width(14.dp))
                        Column(Modifier.weight(1f)) {
                            Text(tr(R.string.resume_playback), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
                            Text(t.title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(t.artist, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                        val joue = etat?.status == PlaybackStatus.LECTURE
                        FilledIconButton(onClick = { Moteur.commander { toggle() } }) {
                            Icon(if (joue) Icons.Rounded.Pause else Icons.Rounded.PlayArrow, if (joue) tr(R.string.pause) else tr(R.string.play))
                        }
                    }
                }
            }
        }
        if (recents.isNotEmpty()) {
            item { TitreSection(tr(R.string.recently_played)) }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                    itemsIndexed(recents, key = { i, t -> "${t.id}-$i" }) { i, t ->
                        Column(
                            Modifier
                                .width(140.dp)
                                .combinedClickable(
                                    onClickLabel = tr(R.string.play),
                                    onLongClickLabel = tr(R.string.track_options),
                                    onLongClick = appuiLong(haptique) { menuMorceau = t },
                                    onClick = { lireDepuis(recents, i, ListContext.BIBLIOTHEQUE) },
                                )
                                .padding(6.dp),
                        ) {
                            Pochette(
                                t.artKey,
                                Modifier.fillMaxWidth().aspectRatio(1f),
                                forme = MaterialTheme.shapes.medium,
                                description = tr(R.string.artwork_of, t.title),
                            )
                            Spacer(Modifier.height(6.dp))
                            Text(t.title, style = MaterialTheme.typography.titleSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(t.artist, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
        if (ajouts.isNotEmpty()) {
            item {
                TitreSection(tr(R.string.smart_recently_added)) {
                    TextButton(onClick = { allerA(3) }) { Text(tr(R.string.see_all)) }
                }
            }
            item {
                LazyRow(contentPadding = PaddingValues(horizontal = 10.dp)) {
                    items(ajouts, key = { it.key }) { a -> CarteAlbum(a, Modifier.width(150.dp)) }
                }
            }
        }
        item { TitreSection(tr(R.string.smart_playlists)) }
        item {
            LazyRow(contentPadding = PaddingValues(horizontal = MargeEcran), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(TITRES_INTELLIGENTS.entries.toList()) { (type, titre) ->
                    PuceAppuiLong(
                        titre,
                        onToucher = { nav.navigate(Routes.intelligente(type.name)) },
                        onAppuiLong = { menuIntelligente = type },
                    )
                }
            }
        }
        stats?.let { s ->
            item {
                TitreSection(tr(R.string.your_collection))
                Text(
                    listOf(
                        trn(R.plurals.n_tracks, s.tracks.toInt()),
                        trn(R.plurals.n_albums, s.albums.toInt()),
                        trn(R.plurals.n_artists, s.artists.toInt()),
                        formatDureeLongue(s.totalDurationMs),
                    ).joinToString(" · "),
                    Modifier.padding(horizontal = MargeEcran),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    tr(R.string.collection_stats, s.hiresTracks, s.losslessTracks, s.immersiveTracks),
                    Modifier.padding(horizontal = MargeEcran, vertical = 4.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
    menuMorceau?.let { t -> MenuMorceau(t, onFermer = { menuMorceau = null }, nav = nav) }
    menuIntelligente?.let { type -> MenuIntelligente(type, TITRES_INTELLIGENTS[type] ?: "") { menuIntelligente = null } }
}

// ----------------------------------------------------------------------
// Titres
// ----------------------------------------------------------------------

private val TRIS_TITRES get() = listOf(
    TrackSort.TITRE to tr(R.string.sort_title),
    TrackSort.ARTISTE to tr(R.string.sort_artist),
    TrackSort.ALBUM to tr(R.string.sort_album),
    TrackSort.DATE_AJOUT to tr(R.string.sort_date_added),
    TrackSort.DUREE to tr(R.string.sort_duration),
    TrackSort.ANNEE to tr(R.string.sort_year),
    TrackSort.ECOUTES to tr(R.string.sort_plays),
)

@Composable
private fun OngletTitres() {
    var tri by rememberSaveable { mutableStateOf(TrackSort.TITRE) }
    // Le tri par écoutes dépend aussi de l'historique.
    val domaines = if (tri == TrackSort.ECOUTES) Domaines.HISTORIQUE else Domaines.MORCEAUX
    val morceaux = donnees("titres", emptyList<TrackInfo>(), domaines, tri) { tracks(tri) } ?: return Chargement()
    if (morceaux.isEmpty()) {
        BibliothequeVide(Icons.Rounded.LibraryMusic, tr(R.string.no_tracks), tr(R.string.no_tracks_text))
        return
    }
    ListeMorceaux(
        morceaux,
        ListContext.BIBLIOTHEQUE,
        alphabet = tri in listOf(TrackSort.TITRE, TrackSort.ARTISTE, TrackSort.ALBUM, TrackSort.ANNEE),
        entete = {
            item {
                Row(Modifier.fillMaxWidth().padding(start = MargeEcran), verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        trn(R.plurals.n_tracks, morceaux.size),
                        Modifier.weight(1f),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    MenuTri(TRIS_TITRES, tri) { tri = it }
                }
            }
            item { BoutonsLecture(morceaux) }
        },
    )
}

// ----------------------------------------------------------------------
// Artistes
// ----------------------------------------------------------------------

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun OngletArtistes() {
    val nav = LocalNav.current
    val artistes = donnees("artistes", emptyList<ArtistInfo>(), Domaines.MORCEAUX) { artists() } ?: return Chargement()
    val etat = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val haptique = LocalHapticFeedback.current
    var lettre by remember { mutableStateOf<String?>(null) }
    var menu by remember { mutableStateOf<ArtistInfo?>(null) }
    if (artistes.isEmpty()) {
        BibliothequeVide(Icons.Rounded.Person, tr(R.string.no_artists), tr(R.string.no_artists_text))
        return
    }
    Box(Modifier.fillMaxSize()) {
        LazyColumn(state = etat, modifier = Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp, end = LARGEUR_ALPHABET)) {
            items(artistes, key = { it.name }) { a ->
                Row(
                    Modifier
                        .fillMaxWidth()
                        .combinedClickable(
                            onClickLabel = tr(R.string.open_artist),
                            onLongClickLabel = tr(R.string.more_options),
                            onLongClick = appuiLong(haptique) { menu = a },
                            onClick = { nav.navigate(Routes.artiste(a.name)) },
                        )
                        .padding(horizontal = MargeEcran, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Pochette(a.artKey, Modifier.size(52.dp), forme = CircleShape)
                    Spacer(Modifier.width(14.dp))
                    Column(Modifier.weight(1f)) {
                        Text(a.name, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            "${trn(R.plurals.n_albums, a.albumCount.toInt())} · ${trn(R.plurals.n_tracks, a.trackCount.toInt())}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }
        val lettres = remember(artistes) { artistes.map { it.letter }.distinct() }
        BarreAlphabetique(lettres, onLettre = { l ->
            lettre = l
            val i = artistes.indexOfFirst { it.letter == l }
            if (i >= 0) scope.launch { etat.scrollToItem(i) }
        }, modifier = Modifier.align(Alignment.CenterEnd))
        BulleLettre(lettre, Modifier.align(Alignment.Center))
        androidx.compose.runtime.LaunchedEffect(lettre) {
            if (lettre != null) {
                kotlinx.coroutines.delay(700)
                lettre = null
            }
        }
    }
    menu?.let { a ->
        val detail = "${trn(R.plurals.n_albums, a.albumCount.toInt())} · ${trn(R.plurals.n_tracks, a.trackCount.toInt())}"
        MenuArtiste(a.name, a.artKey, detail) { menu = null }
    }
}

// ----------------------------------------------------------------------
// Albums
// ----------------------------------------------------------------------

private val TRIS_ALBUMS get() = listOf(
    AlbumSort.TITRE to tr(R.string.sort_title),
    AlbumSort.ARTISTE to tr(R.string.sort_artist),
    AlbumSort.ANNEE to tr(R.string.sort_year),
    AlbumSort.DATE_AJOUT to tr(R.string.sort_date_added),
)

@Composable
private fun OngletAlbums() {
    var tri by rememberSaveable { mutableStateOf(AlbumSort.ARTISTE) }
    val albums = donnees("albums", emptyList<AlbumInfo>(), Domaines.MORCEAUX, tri) { albums(tri) } ?: return Chargement()
    if (albums.isEmpty()) {
        BibliothequeVide(Icons.Rounded.Album, tr(R.string.no_albums), tr(R.string.no_albums_text))
        return
    }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(156.dp),
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(start = 10.dp, end = 10.dp, bottom = 24.dp),
    ) {
        item(span = { androidx.compose.foundation.lazy.grid.GridItemSpan(maxLineSpan) }) {
            Row(Modifier.fillMaxWidth().padding(start = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(trn(R.plurals.n_albums, albums.size), Modifier.weight(1f), color = MaterialTheme.colorScheme.onSurfaceVariant)
                MenuTri(TRIS_ALBUMS, tri) { tri = it }
            }
        }
        items(albums, key = { it.key }) { a -> CarteAlbum(a) }
    }
}

// ----------------------------------------------------------------------
// Genres
// ----------------------------------------------------------------------

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun OngletGenres() {
    val nav = LocalNav.current
    val genres = donnees("genres", emptyList<GenreInfo>(), Domaines.MORCEAUX) { genres() } ?: return Chargement()
    val haptique = LocalHapticFeedback.current
    var menu by remember { mutableStateOf<GenreInfo?>(null) }
    if (genres.isEmpty()) {
        BibliothequeVide(Icons.Rounded.LibraryMusic, tr(R.string.no_genres), tr(R.string.no_genres_text))
        return
    }
    LazyVerticalGrid(
        columns = GridCells.Adaptive(160.dp),
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(10.dp),
    ) {
        items(genres, key = { it.name }) { g ->
            Card(
                Modifier
                    .padding(6.dp)
                    .clip(MaterialTheme.shapes.medium)
                    .combinedClickable(
                        onClickLabel = tr(R.string.open_genre),
                        onLongClickLabel = tr(R.string.more_options),
                        onLongClick = appuiLong(haptique) { menu = g },
                        onClick = { nav.navigate(Routes.genre(g.name)) },
                    ),
            ) {
                Box {
                    Pochette(g.artKey, Modifier.fillMaxWidth().aspectRatio(1.6f))
                    Column(
                        Modifier
                            .align(Alignment.BottomStart)
                            .fillMaxWidth()
                            // Voile sombre : le texte reste lisible sur une pochette claire.
                            .background(
                                Brush.verticalGradient(
                                    0f to Color.Transparent,
                                    0.4f to Color.Black.copy(alpha = 0.6f),
                                    1f to Color.Black.copy(alpha = 0.85f),
                                ),
                            )
                            .padding(start = 10.dp, end = 10.dp, top = 28.dp, bottom = 10.dp),
                    ) {
                        Text(g.name, style = MaterialTheme.typography.titleMedium, color = Color.White, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(
                            trn(R.plurals.n_tracks, g.trackCount.toInt()),
                            style = MaterialTheme.typography.bodySmall,
                            color = Color.White,
                        )
                    }
                }
            }
        }
    }
    menu?.let { g -> MenuGenre(g.name, g.artKey, trn(R.plurals.n_tracks, g.trackCount.toInt())) { menu = null } }
}

// ----------------------------------------------------------------------
// Favoris
// ----------------------------------------------------------------------

@Composable
private fun OngletFavoris() {
    val favoris = donnees("favoris", emptyList<TrackInfo>(), Domaines.FAVORIS) { favorites() } ?: return Chargement()
    if (favoris.isEmpty()) {
        EtatVide(
            Icons.Rounded.Favorite,
            tr(R.string.no_favorites),
            tr(R.string.no_favorites_text),
        )
        return
    }
    ListeMorceaux(favoris, ListContext.BIBLIOTHEQUE, entete = {
        item {
            Text(
                trn(R.plurals.n_favorites, favoris.size),
                Modifier.padding(horizontal = MargeEcran, vertical = 8.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        item { BoutonsLecture(favoris) }
    })
}
