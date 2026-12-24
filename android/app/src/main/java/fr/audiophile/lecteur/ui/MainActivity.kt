package fr.audiophile.lecteur.ui

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.content.ComponentName
import android.content.Context
import android.content.Intent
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
        Langue.appliquerAuCoeur()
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
        Moteur.lancer { saveSession() }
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
            "file" -> uri.path?.let { p -> Moteur.lancer { playFile(p) } }
            "content" -> {
                val pfd = try {
                    contentResolver.openFileDescriptor(uri, "r")
                } catch (e: Exception) {
                    Moteur.signalerErreur(tr(R.string.cannot_open_file, e.message))
                    null
                } ?: return
                FichierExterne.descripteur?.close()
                FichierExterne.descripteur = pfd
                Moteur.lancer { playFile("/proc/self/fd/${pfd.fd}") }
            }
        }
    }
}
