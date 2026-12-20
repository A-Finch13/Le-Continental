<#
.SYNOPSIS
  Compile Le-Continental (Rust) pour Linux, l'envoie sur le serveur et installe / met à jour le service.

.EXAMPLE
  .\deploy.ps1                         # vers finch@192.168.1.75 (ou $env:LC_DEPLOY_TARGET)
  .\deploy.ps1 moi@serveur             # vers un autre serveur
  .\deploy.ps1 -GarderAncienne         # garde l'ancienne version sur le serveur (/opt/le-continental.old)
  .\deploy.ps1 -Reinitialiser          # efface les données du serveur (comptes, prêts) : on repart de zéro
  .\deploy.ps1 -SansDonnees            # n'envoie pas le dossier data/ de ce PC
  .\deploy.ps1 -Port 2222              # port SSH différent

.DESCRIPTION
  1. Compile le programme Linux (cargo zigbuild, cible x86_64-unknown-linux-musl : un seul fichier
     sans dépendance, la page web est dedans), le met dans une archive avec deploy/ et l'envoie (scp).
     Il faut Rust, la cible musl, cargo-zigbuild et le paquet Python ziglang (comme pour Orm-App).
  2. Envoie aussi data/ (comptes, prêts, réglages), sauf avec -SansDonnees : le serveur ne s'en sert
     qu'au premier déploiement, s'il n'a encore aucune donnée ; ensuite ses données ne sont jamais touchées.
  3. Sur le serveur, deploy/upgrade.sh range le dossier dans /opt/le-continental (l'ancien dans
     /opt/le-continental.old), lance install.sh, vérifie que le site répond, sinon remet l'ancienne version.
     Si tout va bien, l'ancienne version et les envois sont supprimés du serveur (sauf -GarderAncienne).
  4. Lance la machine Tailscale « le-continental » (un deuxième tailscaled, à part de celui du serveur) et,
     après confirmation, l'ouvre à Internet avec Funnel : https://le-continental.<tailnet>.ts.net/
  5. Si secrets.env existe à côté de ce script (jamais sur GitHub), ses lignes LC_DISCORD_* et
     LC_RAPPELS_* (webhooks Discord…) sont envoyées dans un dossier privé du serveur et reportées
     dans /etc/le-continental/le-continental.env ; le fichier est ensuite effacé du serveur.
  6. Rapatrie une copie des données du serveur (prises avant la mise à jour) dans sauvegardes-serveur\
     sur ce PC (les 20 dernières sont gardées). Elle contient les comptes (mots de passe hachés,
     clés de double authentification) : ce dossier ne doit jamais être partagé ni versionné.
  Le mot de passe sudo est demandé dans ce terminal. Au premier déploiement : identifiant et mot de passe
  de l'admin s'il n'existe pas, lien de connexion Tailscale à valider, puis confirmation pour Funnel.
  Utilise ssh.exe, scp.exe et tar.exe, fournis avec Windows 10/11.
#>
param(
  [Parameter(Position = 0)] [string] $Target = $(if ($env:LC_DEPLOY_TARGET) { $env:LC_DEPLOY_TARGET } else { 'finch@192.168.1.75' }),
  [int] $Port = 22,
  [switch] $GarderAncienne,
  [switch] $Reinitialiser,
  [switch] $SansDonnees
)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$Cible = 'x86_64-unknown-linux-musl'

function Run([string] $exe, [string[]] $argv) {
  & $exe @argv
  if ($LASTEXITCODE -ne 0) { throw "$exe a échoué (code $LASTEXITCODE)." }
}

foreach ($exe in 'ssh', 'scp', 'tar') {
  if (-not (Get-Command $exe -ErrorAction SilentlyContinue)) {
    throw "$exe introuvable : installer le client OpenSSH (Paramètres > Applications > Fonctionnalités facultatives)."
  }
}

# Les scripts tournent sous Linux : des fins de ligne Windows (CRLF) les casseraient.
foreach ($f in 'deploy\install.sh', 'deploy\upgrade.sh', 'deploy\le-continental.service', 'deploy\le-continental-tailscale.service') {
  $raw = [IO.File]::ReadAllText("$PSScriptRoot\$f")
  if ($raw.Contains("`r")) { [IO.File]::WriteAllText("$PSScriptRoot\$f", $raw.Replace("`r`n", "`n"), (New-Object Text.UTF8Encoding $false)) }
}

# ---------- Compilation pour le serveur ----------
Write-Host "-> Compilation ($Cible)" -ForegroundColor Cyan
$zig = & python -c "import ziglang, os; print(os.path.dirname(ziglang.__file__))"
if ($LASTEXITCODE -ne 0 -or -not $zig) { throw 'Zig introuvable : pip install ziglang (et cargo install cargo-zigbuild).' }
$env:PATH = "$zig;$env:USERPROFILE\.cargo\bin;$env:PATH"
Run 'cargo' @('zigbuild', '--release', '--target', $Cible)
$binaire = "$PSScriptRoot\target\$Cible\release\le-continental"
if (-not (Test-Path $binaire)) { throw "Programme introuvable : $binaire" }

$stamp = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
$name = "le-continental-$stamp"
$archive = Join-Path $env:TEMP "$name.tgz"
$archiveData = Join-Path $env:TEMP "$name-data.tgz"
$avecDonnees = (-not $SansDonnees) -and (Test-Path "$PSScriptRoot\data")

Write-Host '-> Archive de Le-Continental' -ForegroundColor Cyan
# Seulement ce qui sert sur le serveur : le programme, les scripts d'installation, README et licence.
$envoi = Join-Path $env:TEMP $name
New-Item -ItemType Directory -Force $envoi | Out-Null
Copy-Item $binaire "$envoi\le-continental"
Copy-Item "$PSScriptRoot\deploy" "$envoi\deploy" -Recurse
Copy-Item "$PSScriptRoot\README.md", "$PSScriptRoot\LICENSE" $envoi
try { Run 'tar' @('-czf', $archive, '-C', $envoi, '.') } finally { Remove-Item $envoi -Recurse -Force -ErrorAction SilentlyContinue }
if ($avecDonnees) {
  # Données du PC (sans les sauvegardes ni la clé de session, propres à chaque machine).
  Run 'tar' @('-czf', $archiveData, '--exclude', './sauvegardes', '--exclude', './session.key', '-C', "$PSScriptRoot\data", '.')
}

try {
  Write-Host "-> Envoi vers ${Target}" -ForegroundColor Cyan
  $fichiers = @($archive) + $(if ($avecDonnees) { @($archiveData) } else { @() })
  & scp -q -P "$Port" @fichiers "${Target}:/tmp/"
  if ($LASTEXITCODE -ne 0) {
    # Depuis OpenSSH 9, scp passe par SFTP ; s'il échoue côté serveur, l'ancien protocole marche.
    Write-Host '   Nouvel essai avec le protocole scp classique (-O)...' -ForegroundColor Yellow
    Run 'scp' (@('-O', '-q', '-P', "$Port") + $fichiers + @("${Target}:/tmp/"))
  }
} finally {
  Remove-Item $archive, $archiveData -ErrorAction SilentlyContinue
}

# Installation (-t : un terminal pour taper le mot de passe sudo et, la première fois, celui de l'admin)
Write-Host '-> Installation (mot de passe sudo demandé)' -ForegroundColor Cyan
$sauvegardeServeur = "/tmp/lc-sauvegarde-$stamp.tgz"
$remote = "mkdir -p /tmp/$name && tar -xzf /tmp/$name.tgz -C /tmp/$name && rm -f /tmp/$name.tgz && sh /tmp/$name/deploy/upgrade.sh --sauvegarde $sauvegardeServeur"
if ($avecDonnees) { $remote += " --donnees /tmp/$name-data.tgz" }

# Réglages secrets (webhooks Discord) : dans un dossier du serveur lisible par toi seul.
$secrets = Join-Path $PSScriptRoot 'secrets.env'
if (Test-Path $secrets) {
  Write-Host '-> Envoi des réglages Discord (secrets.env)' -ForegroundColor Cyan
  Run 'ssh' @('-p', "$Port", $Target, 'umask 077; mkdir -p ~/.le-continental-secrets; chmod 700 ~/.le-continental-secrets')
  & scp -q -P "$Port" $secrets "${Target}:.le-continental-secrets/secrets.env"
  if ($LASTEXITCODE -ne 0) { Run 'scp' @('-O', '-q', '-P', "$Port", $secrets, "${Target}:.le-continental-secrets/secrets.env") }
  $remote += ' --secrets ~/.le-continental-secrets/secrets.env'
}
if ($GarderAncienne) { $remote += ' --garder' }
if ($Reinitialiser) { $remote += ' --reinitialiser' }
& ssh -t -p "$Port" $Target $remote
$codeInstallation = $LASTEXITCODE

# Copie des données du serveur, même si l'installation a échoué.
$dossierSauvegardes = Join-Path $PSScriptRoot 'sauvegardes-serveur'
New-Item -ItemType Directory -Force $dossierSauvegardes | Out-Null
$copieLocale = Join-Path $dossierSauvegardes ("le-continental-" + (Get-Date -Format 'yyyy-MM-dd_HH-mm-ss') + '.tgz')
& scp -q -P "$Port" "${Target}:$sauvegardeServeur" $copieLocale 2>$null
if ($LASTEXITCODE -ne 0) { & scp -O -q -P "$Port" "${Target}:$sauvegardeServeur" $copieLocale 2>$null }
if (Test-Path $copieLocale) {
  & ssh -p "$Port" $Target "rm -f $sauvegardeServeur"
  Write-Host "-> Copie des données du serveur : $copieLocale" -ForegroundColor Cyan
  Get-ChildItem $dossierSauvegardes -Filter 'le-continental-*.tgz' | Sort-Object Name -Descending | Select-Object -Skip 20 | Remove-Item -Force
} else {
  Write-Host '   Pas de copie des données (premier déploiement, ou serveur sans données).' -ForegroundColor Yellow
}

if ($codeInstallation -ne 0) { Write-Host 'Échec du déploiement (voir ci-dessus).' -ForegroundColor Red; exit $codeInstallation }
Write-Host 'Déploiement terminé.' -ForegroundColor Green
