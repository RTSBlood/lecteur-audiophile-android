# Lance tous les essais du cœur sur l'ordinateur, sans téléphone ni FFmpeg
# (crate `essais`, voir README, « Compilation »).
#
#   .\scripts\essais.ps1           # tous les essais
#   .\scripts\essais.ps1 player    # seulement ceux dont le nom contient « player »
param([string]$Filtre = "")
$ErrorActionPreference = "Stop"
Push-Location (Join-Path (Split-Path $PSScriptRoot -Parent) "essais")
try {
    if ($Filtre) { cargo test --lib $Filtre } else { cargo test --lib }
    if ($LASTEXITCODE -ne 0) { throw "Des essais ont échoué." }
} finally {
    Pop-Location
}
