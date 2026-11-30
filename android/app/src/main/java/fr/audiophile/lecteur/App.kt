package fr.audiophile.lecteur

import android.app.Application
import android.content.Context
import android.content.res.Configuration
import android.content.res.Resources
import android.os.LocaleList
import androidx.annotation.PluralsRes
import androidx.annotation.StringRes
import fr.audiophile.lecteur.core.setCoreLanguage
import fr.audiophile.lecteur.engine.Moteur
import java.util.Locale

/**
 * Langue de l'application, détectée d'après le système (ou la langue choisie
 * pour l'application dans les réglages d'Android 13+). Langues disponibles :
 * anglais, français, espagnol (`res/values`, `res/values-fr`,
 * `res/values-es`) ; toute autre langue bascule sur l'anglais. Le cœur Rust
 * reçoit la même langue (`core/i18n/<code>`).
 */
object Langue {
    val disponibles = listOf("en", "fr", "es")

    @Volatile
    var locale: Locale = Locale.ENGLISH
        private set

    @Volatile
    private var ressources: Resources? = null

    /** Ressources dans la langue retenue (textes hors Compose, notifications…). */
    val res: Resources
        get() = ressources ?: Resources.getSystem()

    private fun choisir(cfg: Configuration): Locale {
        val systeme = cfg.locales.takeIf { !it.isEmpty }?.get(0) ?: Locale.getDefault()
        return if (systeme.language in disponibles) systeme else Locale.ENGLISH
    }

    /** Contexte dont la configuration porte la langue retenue. */
    fun wrap(base: Context): Context {
        val l = choisir(base.resources.configuration)
        locale = l
        Locale.setDefault(l)
        val cfg = Configuration(base.resources.configuration)
        cfg.setLocale(l)
        cfg.setLocales(LocaleList(l))
        val ctx = base.createConfigurationContext(cfg)
        ressources = ctx.resources
        return ctx
    }

    /** Transmet la langue au cœur Rust (messages, inspecteur du signal). */
    fun appliquerAuCoeur() {
        runCatching { setCoreLanguage(locale.toLanguageTag()) }
    }
}

/** Texte traduit (fonctionne aussi hors Compose). */
fun tr(@StringRes id: Int, vararg args: Any?): String =
    if (args.isEmpty()) Langue.res.getString(id) else Langue.res.getString(id, *args)

/** Texte traduit accordé selon `n` (le nombre est le premier argument par défaut). */
fun trn(@PluralsRes id: Int, n: Int, vararg args: Any?): String =
    if (args.isEmpty()) Langue.res.getQuantityString(id, n, n) else Langue.res.getQuantityString(id, n, *args)

class App : Application() {
    override fun attachBaseContext(base: Context) {
        super.attachBaseContext(Langue.wrap(base))
    }

    override fun onCreate() {
        super.onCreate()
        Moteur.init(this)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // Langue du système modifiée pendant que l'application tourne.
        Langue.wrap(createConfigurationContext(newConfig))
        Langue.appliquerAuCoeur()
    }
}
