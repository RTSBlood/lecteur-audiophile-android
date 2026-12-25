package fr.audiophile.lecteur.engine

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import fr.audiophile.lecteur.trn
import android.content.Context
import android.content.SharedPreferences
import android.os.SystemClock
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
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.atomic.AtomicBoolean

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

    /** Réglage « Chercher les nouveautés au lancement » : « 0 » s'il est désactivé. */
    const val REGLAGE_VERIFIER = "analyse_au_lancement"

    @Volatile
    private var engine: MusicEngine? = null
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val _pret = MutableStateFlow(false)
    val pret: StateFlow<Boolean> = _pret

    private val _echec = MutableStateFlow<String?>(null)
    /** Pourquoi le moteur n'a pas démarré (stockage plein, base abîmée…), sinon `null`. */
    val echec: StateFlow<String?> = _echec
    private val demarrage = AtomicBoolean(false)

    /** Commandes de lecture, exécutées une par une, dans l'ordre des gestes. */
    private val commandes = Channel<suspend MusicEngine.() -> Unit>(Channel.UNLIMITED)

    /**
     * Modifications enregistrées dans la bibliothèque, dans l'ordre elles aussi.
     * À part : l'écriture peut attendre la fin d'une étape de l'analyse, et la
     * pause ne doit pas attendre avec elle.
     */
    private val modifications = Channel<suspend MusicEngine.() -> Unit>(Channel.UNLIMITED)
    private val sessionPrete = MutableStateFlow(false)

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

    /** Seul le dernier message en attente compte : ils se remplacent au lieu de s'empiler. */
    private val _erreurs = MutableSharedFlow<String>(extraBufferCapacity = 1, onBufferOverflow = BufferOverflow.DROP_OLDEST)
    val erreurs: SharedFlow<String> = _erreurs

    private val _dossiersMasques = MutableStateFlow<List<String>>(emptyList())
    /** Dossiers choisis que l'analyse a écartés à cause d'un fichier `.nomedia` : à confirmer. */
    val dossiersMasques: StateFlow<List<String>> = _dossiersMasques

    /** Lisible sans attendre le moteur (bouton du casque, application fermée). */
    @Volatile
    private var memo: SharedPreferences? = null
    private const val MEMO_REPRISE = "reprise"
    private const val VERIFICATION_MIN_MS = 30 * 60_000L

    @Volatile
    private var derniereVerification: Long? = null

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
                    val resume = event.summary
                    _analyse.value = EtatAnalyse.Terminee(resume)
                    // La vérification au lancement n'a été demandée par personne :
                    // une carte SD absente n'est pas à signaler à chaque fois.
                    if (!resume.quiet) {
                        dossiersIndisponibles(resume)?.let { _erreurs.tryEmit(it) }
                        _dossiersMasques.value = resume.hidden
                    }
                }
                is EngineEvent.AnalyseEchouee -> {
                    _analyse.value = EtatAnalyse.Inactive
                    if (event.message.isNotEmpty()) _erreurs.tryEmit(event.message)
                }
                is EngineEvent.BibliothequeModifiee -> {
                    // Pendant une analyse, des morceaux s'ajoutent (`growing`) ; après,
                    // des pochettes ont pu être ajoutées ou changées.
                    if (LibraryDomain.MORCEAUX in event.domains && !event.growing) CachePochettes.vider()
                    _versions.update { v -> event.domains.fold(v) { acc, d -> acc.plus(d) } }
                    if (!event.growing && (LibraryDomain.FAVORIS in event.domains || LibraryDomain.MORCEAUX in event.domains)) {
                        rechargerFavoris()
                    }
                }
                is EngineEvent.Erreur -> _erreurs.tryEmit(event.message)
            }
        }
    }

    init {
        scope.launch(Dispatchers.IO) {
            // La file précédente est d'abord restaurée : un fichier demandé au
            // lancement (« Ouvrir avec ») passe après elle, donc la remplace.
            sessionPrete.first { it }
            for (commande in commandes) executer(commande)
        }
        scope.launch(Dispatchers.IO) {
            for (modification in modifications) executer(modification)
        }
    }

    /** Démarre le moteur ; peut être rappelée après un échec ([echec]). */
    fun init(context: Context) {
        if (engine != null || !demarrage.compareAndSet(false, true)) return
        _echec.value = null
        val app = context.applicationContext
        memo = app.getSharedPreferences("lecteur", Context.MODE_PRIVATE)
        scope.launch(Dispatchers.IO) {
            var nouveau: MusicEngine? = null
            try {
                val caps = Capacites.interroger(app)
                Langue.appliquerAuCoeur()
                val config = EngineConfig(
                    dataDir = app.filesDir.absolutePath,
                    cacheDir = app.cacheDir.absolutePath,
                    caps = caps,
                )
                val e = MusicEngine(config, PontPlateforme(app), ecouteur)
                nouveau = e
                _affichage.value = e.displaySettings()
                engine = e
                _pret.value = true
                Capacites.surveiller(app) { nouvelles ->
                    commander { updateDeviceCaps(nouvelles) }
                }
                try {
                    e.restoreSession(false)
                } catch (ex: EngineException) {
                    _erreurs.tryEmit(messageDe(ex))
                }
                // Sans session à restaurer, aucun événement n'arrive. S'il en est
                // déjà arrivé un, il est plus récent : il n'est pas écrasé.
                _file.compareAndSet(null, e.queueState())
                _etat.compareAndSet(null, e.snapshot())
                rechargerFavoris()
            } catch (e: Throwable) {
                Log.e(TAG, "Initialisation impossible", e)
                val message = tr(R.string.engine_start_failed, (e as? EngineException)?.let { messageDe(it) } ?: e.message)
                if (engine == null) {
                    nouveau?.close()
                    _echec.value = message
                } else {
                    _erreurs.tryEmit(message)
                }
            } finally {
                // Moteur démarré, même incomplètement : les commandes passent.
                if (engine != null) sessionPrete.value = true
                demarrage.set(false)
            }
        }
    }

    /** Après les modifications en attente : une relecture ne défait pas un geste. */
    private fun rechargerFavoris() = modifier {
        try {
            _favoris.value = favoriteIds().toHashSet()
        } catch (e: EngineException) {
            Log.w(TAG, "favoris", e)
        }
    }

    /** Bascule immédiate de l'affichage d'un favori, confirmée par le moteur. */
    fun basculerFavori(id: Long, favori: Boolean) {
        _favoris.update { if (favori) it + id else it - id }
        modifier { setFavorite(id, favori) }
    }

    /** Position audible (horloge unique de Rust), 0 si le moteur n'est pas prêt. */
    fun positionMs(): Long = try {
        engine?.positionMs() ?: 0L
    } catch (e: Exception) {
        0L
    }

    /**
     * Envoie une commande de lecture. Elles sont exécutées dans l'ordre des
     * appels : la dernière demandée est toujours celle qui l'emporte.
     */
    fun commander(bloc: suspend MusicEngine.() -> Unit) {
        commandes.trySend(bloc)
    }

    /**
     * Enregistre un changement (favori, playlist, réglage, dossiers), dans
     * l'ordre des appels et sans retarder les commandes de lecture.
     */
    fun modifier(bloc: suspend MusicEngine.() -> Unit) {
        modifications.trySend(bloc)
    }

    /**
     * Enregistre la file et la position. Jamais avant la restauration de la
     * session précédente, qu'un enregistrement prématuré remettrait au début.
     */
    fun sauverSession() {
        scope.launch(Dispatchers.IO) {
            sessionPrete.first { it }
            executer {
                saveSession()
                // Un fichier ouvert hors bibliothèque n'est pas enregistré.
                val reprise = (_etat.value?.current?.id ?: -1L) >= 0
                memo?.edit()?.putBoolean(MEMO_REPRISE, reprise)?.apply()
            }
        }
    }

    /** Une file est-elle à reprendre ? Répond même avant le démarrage du moteur. */
    fun repriseEnregistree(): Boolean = memo?.getBoolean(MEMO_REPRISE, false) == true

    /** Attend que la file de la session précédente soit restaurée. */
    suspend fun attendreSession() {
        sessionPrete.first { it }
    }

    /**
     * Cherche discrètement les nouveaux morceaux, au plus toutes les demi-heures.
     * À appeler quand l'écran s'affiche, si l'accès à la musique est accordé.
     */
    fun verifierNouveautes() {
        val maintenant = SystemClock.elapsedRealtime()
        if (derniereVerification?.let { maintenant - it < VERIFICATION_MIN_MS } == true) return
        derniereVerification = maintenant
        lancer { if (getSetting(REGLAGE_VERIFIER) != "0") scanQuietly() }
    }

    /** Réponse à la question posée pour [dossiersMasques]. */
    fun repondreDossiersMasques(inclure: Boolean) {
        val dossiers = _dossiersMasques.value
        _dossiersMasques.value = emptyList()
        if (inclure) modifier { dossiers.forEach { includeHiddenFolder(it) } }
    }

    /**
     * Exécute une tâche du moteur hors du thread principal, indépendamment des
     * autres (analyse, export, pochettes…).
     */
    fun lancer(bloc: suspend MusicEngine.() -> Unit): Job = scope.launch(Dispatchers.IO) { executer(bloc) }

    private suspend fun executer(bloc: suspend MusicEngine.() -> Unit) {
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
        modifier { setDisplaySettings(n) }
    }

    /** Confirmation brève (« sera lu ensuite »…), dans la même barre que les erreurs. */
    fun informer(message: String) {
        _erreurs.tryEmit(message)
    }
}
