package fr.audiophile.lecteur.ui

import android.annotation.SuppressLint
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.BatteryAlert
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.LifecycleResumeEffect
import fr.audiophile.lecteur.engine.Moteur
import fr.audiophile.lecteur.ui.components.MargeEcran
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * Lecture en arrière-plan : HyperOS (Xiaomi) et d'autres surcouches arrêtent
 * les applications en arrière-plan malgré le service de lecture. On guide
 * l'utilisateur vers les réglages qui l'en empêchent.
 */
object ArrierePlan {
    private const val CLE_MASQUEE = "astuce_batterie_masquee"

    fun estXiaomi(): Boolean = Build.MANUFACTURER.lowercase() in setOf("xiaomi", "redmi", "poco")

    fun optimisationIgnoree(ctx: Context): Boolean {
        val pm = ctx.getSystemService(PowerManager::class.java) ?: return true
        return pm.isIgnoringBatteryOptimizations(ctx.packageName)
    }

    private fun lancer(ctx: Context, vararg intentions: Intent): Boolean {
        for (i in intentions) {
            try {
                ctx.startActivity(i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                return true
            } catch (e: Exception) {
                // Réglage absent sur cet appareil : on essaie le suivant.
            }
        }
        return false
    }

    private fun detailsApplication(ctx: Context) =
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${ctx.packageName}"))

    /** Demande d'exemption de l'optimisation de la batterie (Android). */
    @SuppressLint("BatteryLife")
    fun demanderExemption(ctx: Context) {
        lancer(
            ctx,
            Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${ctx.packageName}")),
            Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
            detailsApplication(ctx),
        )
    }

    /** Économiseur de batterie de l'application (HyperOS) : « Aucune restriction ». */
    fun ouvrirEconomiseurXiaomi(ctx: Context) {
        val label = ctx.applicationInfo.loadLabel(ctx.packageManager).toString()
        lancer(
            ctx,
            Intent().setComponent(
                ComponentName("com.miui.powerkeeper", "com.miui.powerkeeper.ui.HiddenAppsConfigActivity")
            ).putExtra("package_name", ctx.packageName).putExtra("package_label", label),
            detailsApplication(ctx),
        )
    }

    /** Démarrage automatique (application Sécurité de HyperOS). */
    fun ouvrirDemarrageAuto(ctx: Context) {
        lancer(
            ctx,
            Intent().setComponent(
                ComponentName("com.miui.securitycenter", "com.miui.permcenter.autostart.AutoStartManagementActivity")
            ),
            detailsApplication(ctx),
        )
    }

    suspend fun astuceMasquee(): Boolean = Moteur.lire(false) { getSetting(CLE_MASQUEE) == "1" }

    fun masquerAstuce() {
        Moteur.lancer { putSetting(CLE_MASQUEE, "1") }
    }
}

/**
 * État de l'exemption, relu à chaque retour dans l'application. HyperOS
 * n'enregistre le choix « Aucune restriction » qu'un instant après la
 * fermeture de ses réglages : une seule lecture au retour voyait encore
 * l'ancien état et la carte restait affichée. L'état est donc relu plusieurs
 * fois pendant une dizaine de secondes, jusqu'à ce que l'exemption apparaisse.
 */
@Composable
private fun exemptionAccordee(): Boolean {
    val ctx = LocalContext.current
    var ok by remember { mutableStateOf(ArrierePlan.optimisationIgnoree(ctx)) }
    val scope = rememberCoroutineScope()
    LifecycleResumeEffect(Unit) {
        val verification = scope.launch {
            for (attente in longArrayOf(0L, 300L, 700L, 1_500L, 2_500L, 5_000L)) {
                delay(attente)
                ok = ArrierePlan.optimisationIgnoree(ctx)
                if (ok) break
            }
        }
        onPauseOrDispose { verification.cancel() }
    }
    return ok
}

/** Carte d'accueil, affichée tant que la lecture risque d'être interrompue. */
@Composable
fun CarteArrierePlan() {
    val ctx = LocalContext.current
    val ok = exemptionAccordee()
    var masquee by remember { mutableStateOf(false) }
    val dejaMasquee by produceState(true) { value = ArrierePlan.astuceMasquee() }
    if (ok || masquee || dejaMasquee) return
    Card(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = MargeEcran, vertical = 8.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
    ) {
        Column(Modifier.padding(16.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.BatteryAlert, null, tint = MaterialTheme.colorScheme.onSecondaryContainer)
                Spacer(Modifier.width(10.dp))
                Text(
                    "Éviter les coupures en arrière-plan",
                    style = MaterialTheme.typography.titleMedium,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
            Spacer(Modifier.height(6.dp))
            Text(
                if (ArrierePlan.estXiaomi()) {
                    "HyperOS peut arrêter la musique écran éteint. Autorisez l'application à fonctionner sans restriction de batterie."
                } else {
                    "Le système peut arrêter la musique écran éteint. Autorisez l'application à ignorer l'optimisation de la batterie."
                },
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSecondaryContainer,
            )
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilledTonalButton(onClick = { ArrierePlan.demanderExemption(ctx) }) { Text("Autoriser") }
                TextButton(onClick = {
                    masquee = true
                    ArrierePlan.masquerAstuce()
                }) { Text("Plus tard") }
            }
        }
    }
}

/** Section des réglages « Lecture en arrière-plan ». */
@Composable
fun SectionArrierePlan() {
    val ctx = LocalContext.current
    val ok = exemptionAccordee()
    Column(Modifier.padding(horizontal = MargeEcran, vertical = 6.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(
                if (ok) Icons.Rounded.CheckCircle else Icons.Rounded.BatteryAlert,
                null,
                tint = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.secondary,
            )
            Spacer(Modifier.width(10.dp))
            Text(
                if (ok) "Optimisation de la batterie désactivée pour l'application"
                else "Optimisation de la batterie active : la lecture peut être interrompue",
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        Spacer(Modifier.height(8.dp))
        if (!ok) {
            FilledTonalButton(onClick = { ArrierePlan.demanderExemption(ctx) }) { Text("Ignorer l'optimisation de la batterie") }
        }
        if (ArrierePlan.estXiaomi()) {
            Spacer(Modifier.height(10.dp))
            Text(
                "Sur HyperOS, réglez aussi « Économiseur de batterie » sur « Aucune restriction », activez le démarrage " +
                    "automatique, puis verrouillez l'application dans les applications récentes (appui long sur sa vignette).",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Spacer(Modifier.height(8.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { ArrierePlan.ouvrirEconomiseurXiaomi(ctx) }) { Text("Économiseur de batterie") }
                OutlinedButton(onClick = { ArrierePlan.ouvrirDemarrageAuto(ctx) }) { Text("Démarrage auto") }
            }
        }
    }
}
