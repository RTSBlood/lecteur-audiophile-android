package fr.audiophile.lecteur.ui

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ErrorOutline
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import fr.audiophile.lecteur.core.SmartPlaylist
import fr.audiophile.lecteur.engine.EtatAnalyse
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.DialogueConfirmation
import fr.audiophile.lecteur.ui.components.EffetVisible
import fr.audiophile.lecteur.ui.components.EtatVide
import fr.audiophile.lecteur.ui.components.LocalNav
import fr.audiophile.lecteur.ui.components.Routes
import fr.audiophile.lecteur.ui.components.fermer
import fr.audiophile.lecteur.ui.ecrans.EcranAlbum
import fr.audiophile.lecteur.ui.ecrans.EcranArtiste
import fr.audiophile.lecteur.ui.ecrans.EcranBibliotheque
import fr.audiophile.lecteur.ui.ecrans.EcranDossier
import fr.audiophile.lecteur.ui.ecrans.EcranEgaliseur
import fr.audiophile.lecteur.ui.ecrans.EcranGenre
import fr.audiophile.lecteur.ui.ecrans.EcranPlaylist
import fr.audiophile.lecteur.ui.ecrans.EcranPlaylistIntelligente
import fr.audiophile.lecteur.ui.ecrans.EcranRecherche
import fr.audiophile.lecteur.ui.ecrans.EcranReglages
import fr.audiophile.lecteur.ui.lecture.EcranLecture
import fr.audiophile.lecteur.ui.lecture.EcranOled
import fr.audiophile.lecteur.ui.lecture.MiniLecteur
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

fun permissionsAudio(): Array<String> =
    if (Build.VERSION.SDK_INT >= 33) {
        arrayOf(
            Manifest.permission.READ_MEDIA_AUDIO,
            Manifest.permission.READ_MEDIA_IMAGES,
            Manifest.permission.POST_NOTIFICATIONS,
        )
    } else {
        arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
    }

fun permissionMusique(): String =
    if (Build.VERSION.SDK_INT >= 33) Manifest.permission.READ_MEDIA_AUDIO else Manifest.permission.READ_EXTERNAL_STORAGE

fun accesMusiqueAccorde(ctx: Context): Boolean =
    ContextCompat.checkSelfPermission(ctx, permissionMusique()) == PackageManager.PERMISSION_GRANTED

@Composable
fun Racine() {
    // Plein écran (réglage) ou mode OLED : barres système masquées partout.
    PleinEcranFenetre()
    val pret by Moteur.pret.collectAsState()
    val echec by Moteur.echec.collectAsState()
    val ctx = LocalContext.current
    if (!pret) {
        val message = echec
        if (message == null) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        } else {
            // Stockage plein, base abîmée… : dire pourquoi, et permettre de réessayer.
            Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                EtatVide(
                    Icons.Rounded.ErrorOutline,
                    tr(R.string.start_failed_title),
                    message,
                    action = tr(R.string.retry),
                    onAction = { Moteur.init(ctx) },
                )
            }
        }
        return
    }
    var autorise by remember { mutableStateOf(accesMusiqueAccorde(ctx)) }
    val configure by produceState<Boolean?>(null, autorise) {
        value = Moteur.lire(false) { getSetting("bienvenue_terminee") == "1" && libraryFolders().isNotEmpty() }
    }
    var termine by remember { mutableStateOf(false) }
    when {
        configure == null -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
        !autorise || (configure == false && !termine) -> Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Bienvenue(
                autorise = autorise,
                onAutorise = { autorise = accesMusiqueAccorde(ctx) },
                onTermine = { termine = true },
            )
        }
        else -> Principal()
    }
}

/** L'écran d'abord : la vérification de la bibliothèque attend un peu. */
private const val VERIFICATION_APRES_MS = 2_000L

/** Durée minimale d'affichage d'un message avant qu'un autre le remplace. */
private const val MESSAGE_MIN_MS = 1_200L

/**
 * Messages en bas de l'écran. Un nouveau message remplace le précédent, au lieu
 * d'attendre son tour ; le même message répété n'est affiché qu'une fois.
 */
@Composable
private fun MessagesBrefs(snackbar: SnackbarHostState) {
    LaunchedEffect(snackbar) {
        var affichage: Job? = null
        Moteur.erreurs.collect { message ->
            if (snackbar.currentSnackbarData?.visuals?.message == message) return@collect
            affichage?.cancelAndJoin()
            affichage = launch { snackbar.showSnackbar(message) }
            // Pendant ce temps, seul le dernier message arrivé est retenu.
            delay(MESSAGE_MIN_MS)
        }
    }
}

/** Dossier choisi mais écarté par l'analyse : dire pourquoi, et proposer de l'inclure. */
@Composable
private fun DossiersMasques() {
    val dossiers by Moteur.dossiersMasques.collectAsState()
    if (dossiers.isEmpty()) return
    DialogueConfirmation(
        tr(R.string.hidden_folder_title),
        tr(R.string.hidden_folder_text, dossiers.joinToString(", ")),
        tr(R.string.hidden_folder_include),
    ) { oui -> Moteur.repondreDossiersMasques(oui) }
}

@Composable
private fun Principal() {
    val nav = rememberNavController()
    val snackbar = remember { SnackbarHostState() }
    val pile by nav.currentBackStackEntryAsState()
    val route = pile?.destination?.route
    val analyse by Moteur.analyse.collectAsState()
    val etat by Moteur.etat.collectAsState()

    MessagesBrefs(snackbar)
    val ctx = LocalContext.current
    // Musique ajoutée depuis la dernière fois, une fois l'écran affiché.
    EffetVisible {
        delay(VERIFICATION_APRES_MS)
        if (accesMusiqueAccorde(ctx)) Moteur.verifierNouveautes()
    }
    DossiersMasques()

    // Mode OLED : fond noir pur jusque sous les barres système (masquées).
    val oled = route == Routes.OLED
    CompositionLocalProvider(LocalNav provides nav) {
        Scaffold(
            snackbarHost = { SnackbarHost(snackbar) },
            bottomBar = {
                AnimatedVisibility(
                    visible = route != Routes.LECTURE && !oled && etat?.current != null,
                    enter = slideInVertically { it } + fadeIn(),
                    exit = slideOutVertically { it } + fadeOut(),
                ) {
                    Surface(tonalElevation = 3.dp, color = MaterialTheme.colorScheme.surfaceContainer) {
                        Box(
                            Modifier
                                .navigationBarsPadding()
                                .windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal)),
                        ) {
                            MiniLecteur(onOuvrir = { nav.navigate(Routes.LECTURE) { launchSingleTop = true } })
                        }
                    }
                }
            },
            // Barres système et, en paysage, encoche de la caméra : le contenu
            // ne passe jamais dessous. Le mode OLED occupe tout l'écran et
            // gère l'encoche lui-même, symétriquement, pour rester centré.
            contentWindowInsets = if (oled) WindowInsets(0, 0, 0, 0) else WindowInsets.systemBars.union(WindowInsets.displayCutout),
            containerColor = if (oled) Color.Black else MaterialTheme.colorScheme.background,
        ) { marges ->
            Column(Modifier.fillMaxSize().padding(marges)) {
                val a = analyse
                if (a is EtatAnalyse.EnCours && a.total > 0 && !oled) {
                    LinearProgressIndicator(
                        progress = { a.fait.toFloat() / a.total },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                NavHost(
                    navController = nav,
                    startDestination = Routes.BIBLIOTHEQUE,
                    modifier = Modifier.fillMaxSize(),
                    enterTransition = { fadeIn(tween(180)) },
                    exitTransition = { fadeOut(tween(120)) },
                ) {
                    composable(Routes.BIBLIOTHEQUE) { EcranBibliotheque() }
                    composable(Routes.RECHERCHE) { EcranRecherche() }
                    composable(Routes.REGLAGES) { EcranReglages() }
                    composable(Routes.EGALISEUR) { EcranEgaliseur() }
                    composable(
                        Routes.LECTURE,
                        enterTransition = { slideInVertically(tween(280)) { it } },
                        exitTransition = { slideOutVertically(tween(240)) { it } },
                        popExitTransition = { slideOutVertically(tween(240)) { it } },
                    ) { ecran -> EcranLecture(onFermer = { nav.fermer(ecran) }) }
                    composable(
                        Routes.OLED,
                        enterTransition = { fadeIn(tween(300)) },
                        exitTransition = { fadeOut(tween(200)) },
                    ) { ecran -> EcranOled(onFermer = { nav.fermer(ecran) }) }
                    composable(Routes.ALBUM, arguments = listOf(navArgument("cle") { type = NavType.StringType })) {
                        EcranAlbum(it.arguments?.getString("cle").orEmpty())
                    }
                    composable(Routes.ARTISTE, arguments = listOf(navArgument("nom") { type = NavType.StringType })) {
                        EcranArtiste(it.arguments?.getString("nom").orEmpty())
                    }
                    composable(Routes.GENRE, arguments = listOf(navArgument("nom") { type = NavType.StringType })) {
                        EcranGenre(it.arguments?.getString("nom").orEmpty())
                    }
                    composable(
                        Routes.DOSSIER,
                        arguments = listOf(navArgument("chemin") {
                            type = NavType.StringType
                            nullable = true
                            defaultValue = null
                        }),
                    ) { EcranDossier(it.arguments?.getString("chemin")) }
                    composable(Routes.PLAYLIST, arguments = listOf(navArgument("id") { type = NavType.LongType })) {
                        EcranPlaylist(it.arguments?.getLong("id") ?: 0L)
                    }
                    composable(Routes.INTELLIGENTE, arguments = listOf(navArgument("type") { type = NavType.StringType })) {
                        val type = it.arguments?.getString("type") ?: SmartPlaylist.PLUS_ECOUTES.name
                        EcranPlaylistIntelligente(SmartPlaylist.valueOf(type))
                    }
                }
            }
        }
    }
}

