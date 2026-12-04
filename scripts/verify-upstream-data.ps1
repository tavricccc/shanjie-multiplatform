#Requires -Version 7
# Everything the pinned upstream ships (lexicon files, word packs, models) must ship here and be on by upstream's default.
# A new or changed upstream item fails this check until it is wired in; nothing is silently left out or switched off.
# Static checks always run; -Dist also compares the built dist/data and dist model folder with upstream (run after a build).
param([switch]$Dist,[string]$RuntimeRoot)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if(!$RuntimeRoot){$RuntimeRoot=Join-Path $root 'dist'}
$upstream = Join-Path $root 'upstream/shanjie/data'
$failures = [Collections.Generic.List[string]]::new()
function Fail([string]$message) { $failures.Add($message) }

# --- Models: keep every pinned model; separately updated releases record their pinned checksum. ---
$sources = Get-Content (Join-Path $root 'MODEL-SOURCES.json') -Raw | ConvertFrom-Json
$assets = @{}
foreach ($asset in $sources.builtin.assets) { $assets[$asset.filename] = ($asset.pinned_sha256 ?? $asset.sha256).ToLowerInvariant() }
$expected = @{}
foreach ($row in Get-Content (Join-Path $upstream 'models.tsv') | Where-Object { $_.Trim() }) {
    $columns = $row -split "`t"
    $expected[$columns[0]] = $columns[1].ToLowerInvariant()
}
foreach ($file in Get-ChildItem $upstream -Filter '*.sha256' -File) {
    $name = $file.Name -replace '\.sha256$', ''
    $expected[$name] = ((Get-Content $file.FullName -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
}
foreach ($name in $expected.Keys | Sort-Object) {
    if (!$assets.ContainsKey($name)) { Fail "Upstream model $name is missing from MODEL-SOURCES.json (builtin)."; continue }
    if ($assets[$name] -ne $expected[$name]) { Fail "Model $name differs from upstream: MODEL-SOURCES.json $($assets[$name]), upstream $($expected[$name])." }
}

# --- Word packs: every upstream pack is shipped by prepare-data.ps1, has a profile switch, and keeps upstream's default. ---
# Upstream defaults: ACG, IT, meme and beauty are on; quotes is off (ShanjieKit/Shell.swift).
$packs = @{ acg = @('acg_pack', '1'); it = @('it_pack', '1'); quotes = @('quote_pack', '0'); meme = @('meme_pack', '1'); beauty = @('beauty_pack', '1') }
$upstreamPacks = Get-ChildItem (Join-Path $upstream 'packs') -Filter '*.json' -File | ForEach-Object { $_.BaseName }
foreach ($id in $upstreamPacks) { if (!$packs.ContainsKey($id)) { Fail "Upstream pack '$id' is new: ship it in prepare-data.ps1, add its switch to the profiles and shared/src/profile.rs, and list it here with upstream's default." } }
foreach ($id in $packs.Keys) { if ($id -notin $upstreamPacks) { Fail "Pack '$id' is no longer in upstream; remove it here, in the profiles and in prepare-data.ps1." } }
$prepareData = Get-Content (Join-Path $root 'scripts/prepare-data.ps1') -Raw
$profileRust = Get-Content (Join-Path $root 'shared/src/profile.rs') -Raw
foreach ($id in $upstreamPacks | Where-Object { $packs.ContainsKey($_) }) {
    $key, $default = $packs[$id]
    # The id as a quoted list item or a pack file name, so the same word in a comment does not count.
    if ($prepareData -notmatch "'$id'|/$id-add\.tsv") { Fail "prepare-data.ps1 does not ship the '$id' pack." }
    if ($profileRust -notmatch "`"$key`"") { Fail "shared/src/profile.rs has no '$key'." }
    foreach ($profile in 'windows', 'upstream') {
        $line = Get-Content (Join-Path $root "profiles/$profile.ini") | Where-Object { $_ -match "^$key=" }
        if (!$line) { Fail "profiles/$profile.ini has no $key." }
        elseif ($line -ne "$key=$default") { Fail "profiles/$profile.ini sets $line; upstream's default is $key=$default." }
    }
}

# --- Lexicon: prepare-data.ps1 copies the whole upstream lexicon folder, not a picked list. ---
if ($prepareData -notmatch 'Get-ChildItem -LiteralPath "\$exportRoot/data/lexicon" -File') {
    Fail 'prepare-data.ps1 must enumerate every file of upstream data/lexicon.'
}

function Test-CompiledLexicon([string]$Data) {
    # SJLX0001 has a fixed 544-byte header. The producer and the Windows
    # loader also validate section layout and lexicon invariants in Core.
    $imagePath = Join-Path $Data 'lexicon-core.sjlx'
    if (!(Test-Path -LiteralPath $imagePath -PathType Leaf)) {
        Fail 'dist/data is missing lexicon-core.sjlx.'
        return
    }
    $file = Get-Item -LiteralPath $imagePath -Force
    if (($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $file.Length -lt 544 -or $file.Length -gt 64MB) {
        Fail 'dist/data/lexicon-core.sjlx is linked or has an invalid size.'
        return
    }
    $image = [IO.File]::ReadAllBytes($imagePath)
    if ([Text.Encoding]::ASCII.GetString($image, 0, 8) -cne 'SJLX0001' -or
        [BitConverter]::ToUInt32($image, 8) -ne 1) {
        Fail 'dist/data/lexicon-core.sjlx has an invalid format or version.'
        return
    }
    $recordedHash = [Convert]::ToHexString($image, 512, 32)
    [Array]::Clear($image, 512, 32)
    if ([Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($image)) -cne $recordedHash) {
        Fail 'dist/data/lexicon-core.sjlx has an invalid content SHA-256.'
    }
    $sourceAt = 80
    foreach ($name in 'mcbpmf-data.txt','overlay-add.tsv','sandhi-add.tsv','names-add.tsv','variant-order.tsv') {
        $source = Join-Path $Data $name
        if (!(Test-Path -LiteralPath $source -PathType Leaf) -or
            (Get-Item -LiteralPath $source).Length -ne [BitConverter]::ToUInt64($image, $sourceAt) -or
            (Get-FileHash -LiteralPath $source).Hash -cne [Convert]::ToHexString($image, $sourceAt + 8, 32)) {
            Fail "dist/data/lexicon-core.sjlx does not match $name."
        }
        $sourceAt += 40
    }
}

# --- Built output (after a build): compare every upstream file with its source. ---
if ($Dist) {
    # Compare with the pinned Git blobs: the shipped data comes from them, and the checkout may have other line endings.
    function Same-AsUpstream([string]$built, [string]$path) { (git -C (Join-Path $root 'upstream/shanjie') rev-parse "HEAD:data/$path") -eq (git hash-object --no-filters $built) }
    # Selected lexicon updates match their recorded BopoMola blobs. The drop
    # list composes the pinned metadata with the five submitted reading fixes.
    $backportedLexicon = @{
        'overlay-add.tsv' = '210ac8a1c6caafd146877f330ccf10a91ec4fe60'
        'overlay-drop.tsv' = '035eccd2ab9302ec07445664ff743e4bfa2c99ed'
        'overlay-manual.tsv' = '19e5111bece59a9ce4f9c417822d9eddb7dbb5f5'
        'slang-add.tsv' = '4c1822690dcf38810e58a40165df049e176ffb48'
        'names-add.tsv' = '8035f157b2de9512314586899764c3d31f470182'
        'names-sources.tsv' = '0e595b01596d6fe9c2efa23dfe3ab24a945a4a85'
        'names.json' = 'd2e7deaa4a41e6a53ac1065cdfc50287361f47e0'
        'names-schools.tsv' = 'd8635caac61ac7177f82500d925b22adcf48f82d'
        'word-boost.tsv' = '6c06587d6f323d434a7c13e2aaeac4371cd5c301'
        'rerank-protect.tsv' = 'f366c9b62594c32603ddaa430f1234de6017b462'
        'names-collisions.tsv' = '5d0e86440d89fefe9e7cee318251a2c1081e5c50'
        'names-manual.tsv' = '74ea91dc31af29555dcfda0a66390c35af40f3ac'
        'names-readings.tsv' = '3908d3782355975c4849fb315ca8959a98d0fa30'
        'names-stores.tsv' = 'ff9efb325fa66fa2432c75f1cf99acac5822e60f'
        'names-creators.tsv' = '8c075087ab1c1ed150ad7928513fa51728d75d3c'
        'names-kept-c.tsv' = '9d5cf43452f6930bc16f496907d3774d9ea23ffc'
    }
    $data = Join-Path $RuntimeRoot 'data'
    Test-CompiledLexicon $data
    $lexiconNames = @(Get-ChildItem (Join-Path $upstream 'lexicon') -File | ForEach-Object Name) + @('names-kept-c.tsv','names-schools.tsv','word-boost.tsv')
    foreach ($name in $lexiconNames) {
        $file = [pscustomobject]@{ Name=$name }
        $built = Join-Path $data $file.Name
        if (!(Test-Path $built)) { Fail "dist/data is missing lexicon file $($file.Name)."; continue }
        if ($backportedLexicon.ContainsKey($file.Name)) {
            if ((git hash-object --no-filters $built) -cne $backportedLexicon[$file.Name]) {
                Fail "dist/data/$($file.Name) differs from its upstream backport."
            }
        } elseif (!(Same-AsUpstream $built "lexicon/$($file.Name)")) { Fail "dist/data/$($file.Name) differs from upstream." }
    }
    $backportedPacks = @{
        'meme-add.tsv' = '6e7f75283dec6a9a076fbdd0d8eba63cef6de361'
        'meme.json' = 'bfe6a8129f0c4c6163824a26c8714cf3230b0db8'
    }
    foreach ($id in $upstreamPacks) {
        foreach ($name in "$id-add.tsv", "$id.json") {
            $built = Join-Path $data "packs/$name"
            if (!(Test-Path $built)) { Fail "dist/data/packs is missing $name."; continue }
            if ($backportedPacks.ContainsKey($name)) {
                if ((git hash-object --no-filters $built) -cne $backportedPacks[$name]) { Fail "dist/data/packs/$name differs from its upstream backport." }
            } elseif (!(Same-AsUpstream $built "packs/$name")) { Fail "dist/data/packs/$name differs from upstream." }
        }
    }
    foreach ($name in $assets.Keys) {
        $built = Join-Path $data "models/builtin/$($sources.builtin.assets | Where-Object filename -eq $name | ForEach-Object { if ($_.mapped) { $_.mapped } else { $_.filename } })"
        if (!(Test-Path $built)) { Fail "dist/data/models/builtin is missing $name." }
    }
}

if ($failures.Count) { $failures | ForEach-Object { Write-Host "FAIL $_" }; throw "Upstream data coverage: $($failures.Count) problem(s)." }
Write-Host "Upstream data coverage ok: $($expected.Count) models, $($upstreamPacks.Count) packs$(if ($Dist) { ', built output compared' })."
