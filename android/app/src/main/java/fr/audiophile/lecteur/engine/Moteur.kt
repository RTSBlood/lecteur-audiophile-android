package fr.audiophile.lecteur.engine

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.trn
import android.content.Context
import android.util.Log
import fr.audiophile.lecteur.Langue
import fr.audiophile.lecteur.core.DisplaySettings
import fr.audiophile.lecteur.core.EngineConfig
import fr.audiophile.lecteur.core.EngineEvent
import fr.audiophile.lecteur.core.EngineException
import fr.audiophile.lecteur.core.EngineListener
import fr.audiophile.lecteur.core.LibraryDomain
import fr.audiophile.lecteur.core.MusicEngine
import fr.audiophile.lecteur.core.PlayerSnapshot
import fr.audiophile.lecteur.core.QueueState
import fr.audiophile.lecteur.core.ScanSummary
import fr.audiophile.lecteur.core.SignalPath
import fr.audiophile.lecteur.ui.components.CachePochettes
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** État de l'analyse de la bibliothèque. */
sealed class EtatAnalyse {
    data object Inactive : EtatAnalyse()
    data class EnCours(val fait: Int, val total: Int, val fichier: String) : EtatAnalyse()
    data class Terminee(val resume: ScanSummary) : EtatAnalyse()
}

/** Message signalant les dossiers que l'analyse n'a pas pu lire, ou `null`. */
fun dossiersIndisponibles(resume: ScanSummary): String? =
    resume.unavailable.takeIf { it.isNotEmpty() }?.let { trn(R.plurals.scan_unavailable, it.size, it.joinToString(", ")) }

/**
 * Versions des parties de la bibliothèque : une liste n'est rechargée que si
 * une partie dont elle dépend a changé (un favori ne recharge pas les
 * 10 000 titres).
 */
data class VersionsBibliotheque(
    val morceaux: Int = 0,
    val favoris: Int = 0,
    val playlists: Int = 0,
    val historique: Int = 0,
) {
    fun de(d: LibraryDomain): Int = when (d) {
        LibraryDomain.MORCEAUX -> morceaux
        LibraryDomain.FAVORIS -> favoris
        LibraryDomain.PLAYLISTS -> playlists
        LibraryDomain.HISTORIQUE -> historique
    }

    fun plus(d: LibraryDomain): VersionsBibliotheque = when (d) {
        LibraryDomain.MORCEAUX -> copy(morceaux = morceaux + 1)
        LibraryDomain.FAVORIS -> copy(favoris = favoris + 1)
        LibraryDomain.PLAYLISTS -> copy(playlists = playlists + 1)
        LibraryDomain.HISTORIQUE -> copy(historique = historique + 1)
    }
}

/**
 * Point d'accès unique au cœur Rust. Les flux exposés sont alimentés par les
 * événements du moteur, qui transportent directement les données (instantané
 * de lecture, état de la file) : aucun aller-retour vers Rust par événement,
 * et la file n'est jamais copiée en entier (voir [CacheFile]).
 */
object Moteur {
    private const val TAG = "Moteur"

    @Volatile
    private var engine: MusicEngine? = null
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val _pret = MutableStateFlow(false)
    val pret: StateFlow<Boolean> = _pret

    private val _etat = MutableStateFlow<PlayerSnapshot?>(null)
    val etat: StateFlow<PlayerSnapshot?> = _etat

    private val _file = MutableStateFlow<QueueState?>(null)
    /** État résumé de la file (longueur, version, index) ; le contenu se lit par tranches. */
    val file: StateFlow<QueueState?> = _file

    private val _signal = MutableStateFlow<SignalPath?>(null)
    val signal: StateFlow<SignalPath?> = _signal

    private val _analyse = MutableStateFlow<EtatAnalyse>(EtatAnalyse.Inactive)
    val analyse: StateFlow<EtatAnalyse> = _analyse

    private val _versions = MutableStateFlow(VersionsBibliotheque())
    val versions: StateFlow<VersionsBibliotheque> = _versions

    private val _favoris = MutableStateFlow<Set<Long>>(emptySet())
    /** Identifiants des favoris : les cœurs s'affichent sans recharger les listes. */
    val favoris: StateFlow<Set<Long>> = _favoris

    private val _affichage = MutableStateFlow<DisplaySettings?>(null)
    /** Réglages d'affichage (plein écran, mode OLED), partagés par tous les écrans. */
    val affichage: StateFlow<DisplaySettings?> = _affichage

    private val _erreurs = MutableSharedFlow<String>(extraBufferCapacity = 16)
    val erreurs: SharedFlow<String> = _erreurs

    /** Le moteur, une fois initialisé. */
    val core: MusicEngine
        get() = engine ?: error("Moteur non initialisé")

    suspend fun attendre(): MusicEngine {
        pret.first { it }
        return core
    }

    private val ecouteur = object : EngineListener {
        override fun onEvent(event: EngineEvent) {
            when (event) {
                is EngineEvent.EtatLecture -> {
                    _etat.value = event.snapshot
                    event.snapshot.signal?.let { _signal.value = it }
                }
                is EngineEvent.FileModifiee -> {
                    CacheFile.invalider(event.state.version)
                    _file.value = event.state
                }
                is EngineEvent.TrajetSignal -> _signal.value = event.path
                is EngineEvent.AnalyseProgression -> _analyse.value =
                    EtatAnalyse.EnCours(event.done.toInt(), event.total.toInt(), event.current)
                is EngineEvent.AnalyseTerminee -> {
                    _analyse.value = EtatAnalyse.Terminee(event.summary)
                    dossiersIndisponibles(event.summary)?.let { _erreurs.tryEmit(it) }
                }
                is EngineEvent.AnalyseEchouee -> {
                    _analyse.value = EtatAnalyse.Inactive
                    _erreurs.tryEmit(event.message)
                }
                is EngineEvent.BibliothequeModifiee -> {
                    // Après une analyse, des pochettes ont pu être ajoutées ou changées.
                    if (LibraryDomain.MORCEAUX in event.domains) CachePochettes.vider()
                    _versions.update { v -> event.domains.fold(v) { acc, d -> acc.plus(d) } }
                    if (LibraryDomain.FAVORIS in event.domains || LibraryDomain.MORCEAUX in event.domains) {
                        rechargerFavoris()
                    }
                }
                is EngineEvent.Erreur -> _erreurs.tryEmit(event.message)
            }
        }
    }

    fun init(context: Context) {
        if (engine != null) return
        val app = context.applicationContext
        scope.launch(Dispatchers.IO) {
            try {
                val caps = Capacites.interroger(app)
                Langue.appliquerAuCoeur()
                val config = EngineConfig(
                    dataDir = app.filesDir.absolutePath,
                    cacheDir = app.cacheDir.absolutePath,
                    caps = caps,
                )
                engine = MusicEngine(config, PontPlateforme(app), ecouteur)
                _affichage.value = core.displaySettings()
                Capacites.surveiller(app) { nouvelles ->
                    lancer { updateDeviceCaps(nouvelles) }
                }
                _pret.value = true
                core.restoreSession(false)
                _file.value = core.queueState()
                rafraichirEtat()
                rechargerFavoris()
            } catch (e: Throwable) {
                Log.e(TAG, "Initialisation impossible", e)
                _erreurs.tryEmit(tr(R.string.engine_start_failed, e.message))
            }
        }
    }

    /** Relit l'instantané complet (au démarrage ou après une action locale). */
    fun rafraichirEtat() {
        val e = engine ?: return
        val s = e.snapshot()
        _etat.value = s
        s.signal?.let { _signal.value = it }
    }

    private fun rechargerFavoris() {
        scope.launch(Dispatchers.IO) {
            val e = engine ?: return@launch
            try {
                _favoris.value = e.favoriteIds().toHashSet()
            } catch (ex: Exception) {
                Log.w(TAG, "favoris", ex)
            }
        }
    }

    /** Bascule immédiate de l'affichage d'un favori, confirmée par le moteur. */
    fun basculerFavori(id: Long, favori: Boolean) {
        _favoris.update { if (favori) it + id else it - id }
        lancer { setFavorite(id, favori) }
    }

    /** Position audible (horloge unique de Rust), 0 si le moteur n'est pas prêt. */
    fun positionMs(): Long = try {
        engine?.positionMs() ?: 0L
    } catch (e: Exception) {
        0L
    }

    /** Exécute une commande du moteur hors du thread principal. */
    fun lancer(bloc: suspend MusicEngine.() -> Unit): Job = scope.launch(Dispatchers.IO) {
        try {
            attendre().bloc()
        } catch (e: EngineException) {
            _erreurs.tryEmit(messageDe(e))
        } catch (e: Exception) {
            Log.e(TAG, "commande", e)
            _erreurs.tryEmit(e.message ?: tr(R.string.unknown_error))
        }
    }

    /** Lecture de données depuis une coroutine (sur Dispatchers.IO). */
    suspend fun <T> lire(defaut: T, bloc: MusicEngine.() -> T): T = withContext(Dispatchers.IO) {
        try {
            attendre().bloc()
        } catch (e: EngineException) {
            _erreurs.tryEmit(messageDe(e))
            defaut
        } catch (e: Exception) {
            Log.e(TAG, "lecture", e)
            defaut
        }
    }

    fun messageDe(e: EngineException): String = when (e) {
        is EngineException.Failure -> e.details
    }

    fun signalerErreur(message: String) {
        _erreurs.tryEmit(message)
    }

    /** Modifie les réglages d'affichage : effet immédiat à l'écran, enregistrement par Rust. */
    fun majAffichage(f: (DisplaySettings) -> DisplaySettings) {
        val actuel = _affichage.value ?: return
        val n = f(actuel)
        _affichage.value = n
        lancer { setDisplaySettings(n) }
    }

    /** Confirmation brève (« sera lu ensuite »…), dans la même barre que les erreurs. */
    fun informer(message: String) {
        _erreurs.tryEmit(message)
    }
}
