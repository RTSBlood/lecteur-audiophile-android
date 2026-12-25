package fr.audiophile.lecteur.ui

import fr.audiophile.lecteur.R
import fr.audiophile.lecteur.tr
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.CreateNewFolder
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.LibraryMusic
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshots.SnapshotStateList
import androidx.compose.runtime.toMutableStateList
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.core.app.ActivityCompat
import androidx.lifecycle.compose.LifecycleResumeEffect
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.activite
import java.io.File

fun dossierMusiqueParDefaut(): String =
    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC).absolutePath

/** Accès complet (pour lire les .lrc et .cue sur Android 11+). */
fun accesCompletAccorde(): Boolean =
    Build.VERSION.SDK_INT < 30 || Environment.isExternalStorageManager()

fun intentionAccesComplet(ctx: Context): Intent =
    Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}"))

private fun intentionReglagesApplication(ctx: Context): Intent =
    Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${ctx.packageName}"))

/** Android affichera-t-il encore la demande d'accès à la musique ? */
private fun peutRedemander(ctx: Context): Boolean {
    val activite = ctx.activite() ?: return true
    return ActivityCompat.shouldShowRequestPermissionRationale(activite, permissionMusique())
}

private val SAUVEGARDE_DOSSIERS =
    listSaver<SnapshotStateList<String>, String>(save = { it.toList() }, restore = { it.toMutableStateList() })

@Composable
fun Bienvenue(autorise: Boolean, onAutorise: () -> Unit, onTermine: () -> Unit) {
    val ctx = LocalContext.current
    // Gardés quand l'écran tourne, comme le reste de cette page.
    val dossiers = rememberSaveable(saver = SAUVEGARDE_DOSSIERS) {
        mutableStateListOf<String>().apply {
            val defaut = dossierMusiqueParDefaut()
            if (File(defaut).isDirectory) add(defaut)
        }
    }
    // Après deux refus, Android n'affiche plus la demande : seuls les réglages
    // de l'application permettent encore d'accorder l'accès.
    var refusDefinitif by rememberSaveable { mutableStateOf(false) }
    var dossierRefuse by rememberSaveable { mutableStateOf(false) }
    val demande = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        onAutorise()
        refusDefinitif = !accesMusiqueAccorde(ctx) && !peutRedemander(ctx)
    }
    // L'accès a pu être accordé dans les réglages.
    LifecycleResumeEffect(Unit) {
        onAutorise()
        onPauseOrDispose { }
    }
    val choixDossier = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        val chemin = cheminDepuisArbre(uri)
        dossierRefuse = chemin == null
        if (chemin != null && chemin !in dossiers) dossiers += chemin
    }

    Column(
        Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(48.dp))
        Icon(Icons.Rounded.GraphicEq, null, Modifier.size(72.dp), tint = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.height(16.dp))
        Text(tr(R.string.welcome), style = MaterialTheme.typography.headlineLarge)
        Spacer(Modifier.height(8.dp))
        Text(
            tr(R.string.welcome_text),
            textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(32.dp))

        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(20.dp)) {
                Text(tr(R.string.welcome_step1), style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(6.dp))
                Text(
                    tr(R.string.welcome_step1_text),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(12.dp))
                if (autorise) {
                    Text(tr(R.string.access_granted), color = MaterialTheme.colorScheme.primary)
                } else if (refusDefinitif) {
                    Text(tr(R.string.access_denied_text), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.error)
                    Spacer(Modifier.height(8.dp))
                    Button(onClick = { ctx.startActivity(intentionReglagesApplication(ctx)) }) { Text(tr(R.string.open_app_settings)) }
                    // Demande seulement fermée, sans réponse : elle peut encore s'afficher.
                    TextButton(onClick = { demande.launch(permissionsAudio()) }) { Text(tr(R.string.allow_access)) }
                } else {
                    Button(onClick = { demande.launch(permissionsAudio()) }) { Text(tr(R.string.allow_access)) }
                }
            }
        }
        Spacer(Modifier.height(16.dp))

        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(20.dp)) {
                Text(tr(R.string.welcome_step2), style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(6.dp))
                Text(
                    tr(R.string.welcome_step2_text),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(8.dp))
                dossiers.forEach { d ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Rounded.Folder, null, tint = MaterialTheme.colorScheme.secondary)
                        Spacer(Modifier.width(8.dp))
                        Text(d, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                        IconButton(onClick = { dossiers.remove(d) }) { Icon(Icons.Rounded.Close, tr(R.string.remove)) }
                    }
                }
                if (dossierRefuse) {
                    Text(tr(R.string.folder_unusable), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
                    Spacer(Modifier.height(4.dp))
                }
                OutlinedButton(onClick = { choixDossier.launch(null) }) {
                    Icon(Icons.Rounded.CreateNewFolder, null)
                    Spacer(Modifier.width(8.dp))
                    Text(tr(R.string.add_folder_ellipsis))
                }
            }
        }
        Spacer(Modifier.height(16.dp))

        if (!accesCompletAccorde()) {
            Card(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(20.dp)) {
                    Text(tr(R.string.welcome_step3), style = MaterialTheme.typography.titleMedium)
                    Spacer(Modifier.height(6.dp))
                    Text(
                        tr(R.string.welcome_step3_text),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(8.dp))
                    OutlinedButton(onClick = { ctx.startActivity(intentionAccesComplet(ctx)) }) {
                        Text(tr(R.string.allow_all_files))
                    }
                }
            }
            Spacer(Modifier.height(16.dp))
        }

        Spacer(Modifier.height(16.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            Button(
                enabled = autorise && dossiers.isNotEmpty(),
                onClick = {
                    val liste = dossiers.toList()
                    Moteur.modifier {
                        setLibraryFolders(liste)
                        putSetting("bienvenue_terminee", "1")
                        startScan(false)
                    }
                    onTermine()
                },
            ) {
                Icon(Icons.Rounded.LibraryMusic, null)
                Spacer(Modifier.width(8.dp))
                Text(tr(R.string.scan_my_music))
            }
        }
        Spacer(Modifier.height(48.dp))
    }
}
