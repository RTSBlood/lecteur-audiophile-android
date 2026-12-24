# Compile le cœur Rust pour Android (arm64-v8a, armeabi-v7a) avec cargo-ndk,
# copie les bibliothèques dans jniLibs et génère les liaisons Kotlin (uniffi).
#
#   .\scripts\build-rust.ps1            # version optimisée
#   .\scripts\build-rust.ps1 -Debogage  # version de débogage
param(
    [switch]$Debogage
)
$ErrorActionPreference = "Stop"
$racine = Split-Path $PSScriptRoot -Parent

# --- NDK ---------------------------------------------------------------
if (-not $env:ANDROID_HOME) {
    $sdk = Join-Path $env:LOCALAPPDATA "Android\Sdk"
    if (Test-Path $sdk) { $env:ANDROID_HOME = $sdk }
}
if (-not $env:ANDROID_NDK_HOME) {
    $ndkRacine = Join-Path $env:ANDROID_HOME "ndk"
    if (-not (Test-Path $ndkRacine)) {
        throw "NDK introuvable. Installez-le depuis Android Studio (SDK Manager > SDK Tools > NDK) ou définissez ANDROID_NDK_HOME."
    }
    # Version choisie par le projet, et non la plus récente installée : un NDK
    # plus neuf peut refuser les bibliothèques FFmpeg déjà compilées.
    $gradle = Get-Content (Join-Path $racine "android\app\build.gradle.kts") -Raw
    $version = if ($gradle -match 'ndkVersion\s*=\s*"([^"]+)"') { $Matches[1] } else { "" }
    if ($version -and (Test-Path (Join-Path $ndkRacine $version))) {
        $env:ANDROID_NDK_HOME = Join-Path $ndkRacine $version
    } else {
        $dernier = Get-ChildItem $ndkRacine -Directory | Where-Object { $_.Name -as [version] } |
            Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1
        if (-not $dernier) { throw "Aucun NDK dans $ndkRacine : installez la version $version depuis Android Studio." }
        Write-Warning "NDK $version (version du projet) absent : utilisation de $($dernier.Name)."
        $env:ANDROID_NDK_HOME = $dernier.FullName
    }
}
Write-Host "NDK : $env:ANDROID_NDK_HOME"
# bindgen (liaisons FFmpeg) a besoin de libclang.dll (LLVM ou paquet PyPI
# « libclang ») : définissez LIBCLANG_PATH vers son dossier.
if (-not $env:LIBCLANG_PATH) {
    foreach ($c in @("C:\Program Files\LLVM\bin", (Join-Path $env:ANDROID_NDK_HOME "toolchains\llvm\prebuilt\windows-x86_64\bin"))) {
        if (Test-Path (Join-Path $c "libclang.dll")) { $env:LIBCLANG_PATH = $c; break }
    }
}
if (-not $env:LIBCLANG_PATH) {
    throw "libclang.dll introuvable : installez LLVM ou définissez LIBCLANG_PATH."
}
Write-Host "libclang : $env:LIBCLANG_PATH"

# --- Outils Rust -------------------------------------------------------
rustup target add aarch64-linux-android armv7-linux-androideabi | Out-Null
if (-not (Get-Command cargo-ndk -ErrorAction SilentlyContinue)) {
    cargo install cargo-ndk
}

$jniLibs = Join-Path $racine "android\app\src\main\jniLibs"
$profil = if ($Debogage) { "debug" } else { "release" }

foreach ($abi in @("arm64-v8a", "armeabi-v7a")) {
    $ffmpeg = Join-Path $racine "third_party\ffmpeg\$abi"
    if (-not (Test-Path (Join-Path $ffmpeg "include\libavformat\avformat.h"))) {
        throw "FFmpeg pour $abi absent de $ffmpeg. Lancez d'abord scripts/build-ffmpeg-android.sh (sous WSL)."
    }
    $env:FFMPEG_DIR = $ffmpeg
    Write-Host "=== Cœur Rust pour $abi ($profil) ==="
    $argsCargo = @("ndk", "-t", $abi, "-P", "26", "-o", $jniLibs, "build", "-p", "lecteur_core")
    if (-not $Debogage) { $argsCargo += "--release" }
    Push-Location $racine
    try {
        & cargo @argsCargo
        if ($LASTEXITCODE -ne 0) { throw "Échec de la compilation Rust pour $abi" }
    } finally {
        Pop-Location
    }
    # Bibliothèques FFmpeg à côté du cœur.
    New-Item -ItemType Directory -Force (Join-Path $jniLibs $abi) | Out-Null
    foreach ($lib in @("avformat", "avcodec", "avutil", "swresample")) {
        Copy-Item (Join-Path $ffmpeg "lib\lib$lib.so") (Join-Path $jniLibs $abi) -Force
    }
}

# --- Liaisons Kotlin (uniffi, mode bibliothèque) -----------------------
Remove-Item Env:\FFMPEG_DIR -ErrorAction SilentlyContinue
$so = Join-Path $racine "target\aarch64-linux-android\$profil\liblecteur_core.so"
$sortie = Join-Path $racine "android\app\src\main\java"
Write-Host "=== Génération des liaisons Kotlin ==="
Push-Location $racine
try {
    cargo run -p uniffi-bindgen --release -- generate --library $so --language kotlin --out-dir $sortie --no-format
    if ($LASTEXITCODE -ne 0) { throw "Échec de la génération des liaisons uniffi" }
} finally {
    Pop-Location
}

# --- Réduction des bibliothèques empaquetées ----------------------------
# La table des symboles n'est utile qu'à la génération des liaisons (faite
# ci-dessus à partir de target/) : les copies de jniLibs, embarquées dans
# l'APK, sont réduites (Gradle le fait aussi, ceci le garantit).
$strip = Join-Path $env:ANDROID_NDK_HOME "toolchains\llvm\prebuilt\windows-x86_64\bin\llvm-strip.exe"
if (Test-Path $strip) {
    foreach ($abi in @("arm64-v8a", "armeabi-v7a")) {
        $lib = Join-Path $jniLibs "$abi\liblecteur_core.so"
        $avant = (Get-Item $lib).Length
        & $strip --strip-unneeded $lib
        if ($LASTEXITCODE -ne 0) { throw "Échec de la réduction de $lib" }
        $apres = (Get-Item $lib).Length
        Write-Host ("liblecteur_core.so ({0}) : {1:N1} Mo -> {2:N1} Mo" -f $abi, ($avant / 1MB), ($apres / 1MB))
    }
} else {
    Write-Warning "llvm-strip introuvable : la réduction sera faite par Gradle."
}
Write-Host "Cœur Rust prêt : $jniLibs"
