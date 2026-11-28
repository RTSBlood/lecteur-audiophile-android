# Construit l'APK installable : cœur Rust + liaisons + application Android.
#
#   .\scripts\build-apk.ps1
#   adb install -r .\LecteurAudiophile.apk
param(
    [switch]$SansRust
)
$ErrorActionPreference = "Stop"
$racine = Split-Path $PSScriptRoot -Parent
$android = Join-Path $racine "android"

if (-not $SansRust) {
    & (Join-Path $PSScriptRoot "build-rust.ps1")
}

# --- JDK compatible avec Gradle 8.11 (JDK 17 à 23) ---------------------
function Get-VersionJava([string]$dossier) {
    $sortie = & (Join-Path $dossier "bin\java.exe") -version 2>&1 | Select-Object -First 1
    if ("$sortie" -match 'version "(\d+)') { return [int]$Matches[1] }
    return 0
}
$candidats = @($env:JAVA_HOME, "C:\Program Files\Android\Android Studio\jbr") | Where-Object { $_ -and (Test-Path (Join-Path $_ "bin\java.exe")) }
$jdk = $candidats | Where-Object { $v = Get-VersionJava $_; $v -ge 17 -and $v -le 23 } | Select-Object -First 1
if (-not $jdk) {
    throw "Aucun JDK 17 à 23 trouvé : définissez JAVA_HOME (par exemple vers un JDK Temurin 21)."
}
$env:JAVA_HOME = $jdk
Write-Host "JDK : $jdk"

# --- SDK ---------------------------------------------------------------
if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = Join-Path $env:LOCALAPPDATA "Android\Sdk" }
$local = Join-Path $android "local.properties"
if (-not (Test-Path $local)) {
    $chemin = $env:ANDROID_HOME -replace '\\', '\\'
    Set-Content -Path $local -Value "sdk.dir=$chemin" -Encoding UTF8
}

# --- Gradle (amorçage du wrapper si nécessaire) ------------------------
Push-Location $android
try {
    if (-not (Test-Path "gradlew.bat")) {
        $version = "8.11.1"
        $dist = Join-Path $android ".gradle-dist"
        $gradle = Join-Path $dist "gradle-$version\bin\gradle.bat"
        if (-not (Test-Path $gradle)) {
            New-Item -ItemType Directory -Force $dist | Out-Null
            $zip = Join-Path $dist "gradle.zip"
            Write-Host "Téléchargement de Gradle $version…"
            Invoke-WebRequest "https://services.gradle.org/distributions/gradle-$version-bin.zip" -OutFile $zip
            Expand-Archive $zip -DestinationPath $dist -Force
            Remove-Item $zip
        }
        & $gradle wrapper --gradle-version $version
        if ($LASTEXITCODE -ne 0) { throw "Échec de la création du wrapper Gradle" }
    }
    & .\gradlew.bat assembleRelease
    if ($LASTEXITCODE -ne 0) { throw "Échec de la compilation Android" }
} finally {
    Pop-Location
}

$apk = Join-Path $android "app\build\outputs\apk\release\app-release.apk"
$cible = Join-Path $racine "LecteurAudiophile.apk"
Copy-Item $apk $cible -Force
Write-Host "APK prêt : $cible"
