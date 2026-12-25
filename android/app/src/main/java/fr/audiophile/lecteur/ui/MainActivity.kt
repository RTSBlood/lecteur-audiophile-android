package fr.audiophile.lecteur.ui

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.os.ParcelFileDescriptor
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import com.google.common.util.concurrent.ListenableFuture
import fr.audiophile.lecteur.Langue
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.playback.PlaybackService
import fr.audiophile.lecteur.ui.theme.LecteurTheme
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

/** Fichier ouvert via « Ouvrir avec » : le descripteur reste ouvert pendant la lecture. */
object FichierExterne {
    var descripteur: ParcelFileDescriptor? = null
}

class MainActivity : ComponentActivity() {
    private var controleur: ListenableFuture<MediaController>? = null

    override fun attachBaseContext(newBase: Context) {
        super.attachBaseContext(Langue.wrap(newBase))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        // Hors du fil d'affichage : le premier appel au cœur charge 11 Mo de
        // bibliothèques natives, ce que le démarrage du moteur fait déjà.
        Moteur.scope.launch { Langue.appliquerAuCoeur() }
        setContent {
            LecteurTheme(sombre = true) {
                Racine()
            }
        }
        // Android recrée l'écran à chaque rotation, avec la même demande : elle
        // n'est traitée qu'à la première création.
        if (savedInstanceState == null) traiterIntent(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        traiterIntent(intent)
    }

    override fun onStart() {
        super.onStart()
        // La connexion d'un contrôleur démarre le service et sa MediaSession.
        val token = SessionToken(this, ComponentName(this, PlaybackService::class.java))
        controleur = MediaController.Builder(this, token).buildAsync()
    }

    override fun onStop() {
        controleur?.let { MediaController.releaseFuture(it) }
        controleur = null
        Moteur.sauverSession()
        super.onStop()
    }

    private fun traiterIntent(intent: Intent?) {
        if (intent?.action != Intent.ACTION_VIEW) return
        // Rouverte depuis les applications récentes : ancienne demande.
        if (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0) return
        val uri = intent.data ?: return
        // Demande traitée : la même ne doit plus jamais relancer le fichier.
        intent.action = Intent.ACTION_MAIN
        when (uri.scheme) {
            "file" -> uri.path?.let { p -> Moteur.commander { playFile(p, null) } }
            // Hors du fil d'affichage : un document en ligne peut tarder.
            "content" -> Moteur.scope.launch(Dispatchers.IO) { ouvrirDocument(uri) }
        }
    }

    private fun ouvrirDocument(uri: Uri) {
        val pfd = try {
            contentResolver.openFileDescriptor(uri, "r")
        } catch (e: Exception) {
            Moteur.signalerErreur(tr(R.string.cannot_open_file, e.message))
            null
        } ?: return
        val nom = nomDuDocument(this, uri)
        Moteur.commander {
            try {
                playFile("/proc/self/fd/${pfd.fd}", nom)
            } catch (e: Exception) {
                pfd.close()
                throw e
            }
            // Le moteur lit par sa propre copie du descripteur ; celui-ci reste
            // ouvert pour rouvrir le morceau (répétition, autre sortie).
            FichierExterne.descripteur?.close()
            FichierExterne.descripteur = pfd
        }
    }
}
