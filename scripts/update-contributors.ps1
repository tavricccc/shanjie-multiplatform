#Requires -Version 7
<#
Release builds call this to compute the About page contributor row from GitHub at build time.
It writes contributors.json and every portrait to -OutDir (ignored build output) and never edits
the tracked snapshot in ui/Assets, so a release still builds from a clean worktree. Any network or
data error fails the build instead of quietly shipping the old snapshot.
#>
param(
    [string]$OutDir,
    [string]$Repository = '1418506561'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (!$OutDir) { $OutDir = Join-Path $root 'build/generated/contributors' }
$snapshotPath = Join-Path $root 'ui/Assets/contributors.json'
$snapshot = Get-Content -LiteralPath $snapshotPath -Raw | ConvertFrom-Json
$known = @{}; foreach ($person in $snapshot.contributors) { $known[$person.login.ToLowerInvariant()] = $person }
# Same exclusions as Contributors.Parse in the settings app.
$automation = @('github','github-actions','claude','claude-ai','claude-code','codex')

$headers = @{ 'User-Agent' = 'Featherkey-build'; 'Accept' = 'application/vnd.github+json' }
if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
function Get-GitHub([string]$Uri) { Invoke-RestMethod -Uri $Uri -Headers $headers -TimeoutSec 30 -MaximumRetryCount 2 -RetryIntervalSec 3 }

$accounts = [Collections.Generic.List[object]]::new()
for ($page = 1; ; $page++) {
    $batch = @((Get-GitHub "https://api.github.com/repositories/$Repository/contributors?per_page=100&page=$page") | ForEach-Object { $_ })
    $accounts.AddRange($batch)
    if ($batch.Count -lt 100) { break }
}
$people = @($accounts | Where-Object { $_.type -eq 'User' -and !$_.login.EndsWith('[bot]', [StringComparison]::OrdinalIgnoreCase) -and $automation -notcontains $_.login.ToLowerInvariant() })
if (!$people.Count) { throw 'GitHub returned no contributors.' }

$portraits = Join-Path $OutDir 'Contributors'
if (Test-Path -LiteralPath $OutDir) { Remove-Item -LiteralPath $OutDir -Recurse -Force }
New-Item -ItemType Directory $portraits -Force | Out-Null
$rows = foreach ($account in $people) {
    $previous = $known[$account.login.ToLowerInvariant()]
    if ($previous) {
        $avatar = $previous.avatar
        Copy-Item -LiteralPath (Join-Path $root "ui/Assets/Contributors/$avatar") -Destination $portraits
        $name = $previous.name
    } else {
        $avatar = "$($account.login).png"
        $source = "$($account.avatar_url)$(if ($account.avatar_url.Contains('?')) {'&'} else {'?'})s=128"
        Invoke-WebRequest -Uri $source -Headers @{ 'User-Agent' = 'Featherkey-build' } -OutFile (Join-Path $portraits $avatar) -TimeoutSec 30 -MaximumRetryCount 2 | Out-Null
        $user = Get-GitHub "https://api.github.com/users/$($account.login)"
        $name = if ($user.name) { $user.name } else { $account.login }
    }
    $row = [ordered]@{ login = $account.login; name = $name; contributions = [int]$account.contributions; type = 'User'; avatar = $avatar
        avatarSource = if ($previous) { $previous.avatarSource } else { "$($account.avatar_url)" } }
    if ($previous -and $previous.summary) { $row.summary = $previous.summary }
    if ($previous -and $previous.role) { $row.role = $previous.role }
    if ($previous -and $previous.maintainer) { $row.maintainer = $true }
    $row
}
$revision = (& git -C $root rev-parse HEAD).Trim()
if ($LASTEXITCODE) { throw 'git rev-parse failed.' }
$catalog = [ordered]@{ updatedAt = [DateTime]::UtcNow.ToString('yyyy-MM-dd'); repository = $snapshot.repository; revision = $revision; contributors = @($rows) }
[IO.File]::WriteAllText((Join-Path $OutDir 'contributors.json'), ($catalog | ConvertTo-Json -Depth 4) + "`n", [Text.UTF8Encoding]::new($false))
Write-Host "Contributors computed from GitHub: $($rows.Count) people at $revision."
