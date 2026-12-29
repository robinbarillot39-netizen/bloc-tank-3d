# Surveillance et push automatique vers GitHub sur Windows (PowerShell)
# Utilisation : .\scripts\auto-push.ps1
$RepoDir = Split-Path -Parent $PSScriptRoot
Set-Location $RepoDir

Write-Host "Surveillance active sur $RepoDir (Ctrl+C pour arrêter)..." -ForegroundColor Cyan

while ($true) {
    $status = git status --porcelain
    if ($status) {
        $msg = "Mise à jour automatique ($(Get-Date -Format 'yyyy-MM-dd HH:mm:ss'))"
        git add -A
        git commit -m $msg | Out-Null
        git push origin main
        Write-Host "[OK] Publié sur GitHub : $msg" -ForegroundColor Green
    }
    Start-Sleep -Seconds 5
}
