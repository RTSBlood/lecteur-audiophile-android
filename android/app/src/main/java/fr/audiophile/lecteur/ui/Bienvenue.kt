package fr.audiophile.lecteur.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import fr.audiophile.lecteur.engine.Moteur
import java.io.File

/** Convertit un dossier choisi via le sélecteur système en chemin de fichiers. */
fun cheminDepuisArbre(uri: Uri): String? {
    val id = try {
        DocumentsContract.getTreeDocumentId(uri)
    } catch (e: Exception) {
        return null
    }
    val parts = id.split(":", limit = 2)
    val volume = parts.getOrNull(0) ?: return null
    val relatif = parts.getOrNull(1).orEmpty()
    val base = if (volume.equals("primary", ignoreCase = true)) {
        Environment.getExternalStorageDirectory().absolutePath
    } else {
        "/storage/$volume"
    }
    return if (relatif.isEmpty()) base else "$base/$relatif"
}

fun dossierMusiqueParDefaut(): String =
    Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC).absolutePath

/** Accès complet (pour lire les .lrc et .cue sur Android 11+). */
fun accesCompletAccorde(): Boolean =
    Build.VERSION.SDK_INT < 30 || Environment.isExternalStorageManager()

fun intentionAccesComplet(ctx: Context): Intent =
    Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:${ctx.packageName}"))

@Composable
fun Bienvenue(autorise: Boolean, onAutorise: () -> Unit, onTermine: () -> Unit) {
    val ctx = LocalContext.current
    val dossiers = remember { mutableStateListOf<String>() }
    var initialise by remember { mutableStateOf(false) }
    if (!initialise) {
        initialise = true
        val defaut = dossierMusiqueParDefaut()
        if (File(defaut).isDirectory) dossiers += defaut
    }
    val demande = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        onAutorise()
    }
    val choixDossier = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let { cheminDepuisArbre(it) }?.let { if (it !in dossiers) dossiers += it }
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
        Text("Bienvenue", style = MaterialTheme.typography.headlineLarge)
        Spacer(Modifier.height(8.dp))
        Text(
            "Un lecteur audiophile pour toute votre musique : FLAC, ALAC et DSD haute résolution, " +
                "Dolby Atmos, DTS, paroles synchronisées et lecture sans blanc.",
            textAlign = TextAlign.Center,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Spacer(Modifier.height(32.dp))

        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(20.dp)) {
                Text("1. Accès à la musique", style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(6.dp))
                Text(
                    "L'application doit pouvoir lire vos fichiers audio et les pochettes de vos dossiers.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(12.dp))
                if (autorise) {
                    Text("✓ Accès accordé", color = MaterialTheme.colorScheme.primary)
                } else {
                    Button(onClick = { demande.launch(permissionsAudio()) }) { Text("Autoriser l'accès") }
                }
            }
        }
        Spacer(Modifier.height(16.dp))

        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(20.dp)) {
                Text("2. Dossiers de musique", style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(6.dp))
                Text(
                    "Choisissez les dossiers à analyser. Vous pourrez les modifier dans les réglages.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Spacer(Modifier.height(8.dp))
                dossiers.forEach { d ->
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Rounded.Folder, null, tint = MaterialTheme.colorScheme.secondary)
                        Spacer(Modifier.width(8.dp))
                        Text(d, Modifier.weight(1f), style = MaterialTheme.typography.bodySmall)
                        IconButton(onClick = { dossiers.remove(d) }) { Icon(Icons.Rounded.Close, "Retirer") }
                    }
                }
                OutlinedButton(onClick = { choixDossier.launch(null) }) {
                    Icon(Icons.Rounded.CreateNewFolder, null)
                    Spacer(Modifier.width(8.dp))
                    Text("Ajouter un dossier…")
                }
            }
        }
        Spacer(Modifier.height(16.dp))

        if (!accesCompletAccorde()) {
            Card(Modifier.fillMaxWidth()) {
                Column(Modifier.padding(20.dp)) {
                    Text("3. Paroles et feuilles CUE (facultatif)", style = MaterialTheme.typography.titleMedium)
                    Spacer(Modifier.height(6.dp))
                    Text(
                        "Depuis Android 11, les fichiers .lrc et .cue ne sont visibles qu'avec l'accès à tous les fichiers.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(8.dp))
                    OutlinedButton(onClick = { ctx.startActivity(intentionAccesComplet(ctx)) }) {
                        Text("Autoriser l'accès à tous les fichiers")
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
                    Moteur.lancer {
                        setLibraryFolders(liste)
                        putSetting("bienvenue_terminee", "1")
                        startScan(false)
                    }
                    onTermine()
                },
            ) {
                Icon(Icons.Rounded.LibraryMusic, null)
                Spacer(Modifier.width(8.dp))
                Text("Analyser ma musique")
            }
        }
        Spacer(Modifier.height(48.dp))
    }
}
