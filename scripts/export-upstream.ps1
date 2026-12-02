# Export committed bytes, independent of Git's Windows checkout newline conversion.
$upstreamLexiconBackports = @(
    'data/overlay-twin-keep.patch',
    'data/overlay-rare-prune.patch',
    'data/names-expansion.patch'
    'data/names-and-slang.patch'
    'data/school-names.patch'
    'data/user-submitted-lexicon.patch'
    'data/user-submitted-cli-goldens.patch'
    'data/user-submitted-digit-goldens.patch'
    'data/overlay-supplement.patch'
    'data/overlay-supplement-cli-goldens.patch'
    'data/word-boost.patch'
)
$upstreamCoreBackports = @(
    'platform/upstream/rerank-confident.patch'
    'platform/upstream/one-symbol.patch'
    'platform/upstream/flat-tables.patch'
    'platform/upstream/abbreviation.patch'
    'platform/upstream/lexicon-stream.patch'
    'platform/upstream/predict-index.patch'
    'platform/upstream/pack-layer.patch'
    'platform/upstream/prefix-kv.patch'
    'platform/upstream/pred-async.patch'
    'platform/upstream/sjlx-lexicon.patch'
    'platform/upstream/retire-overlay-score-tag.patch'
    'platform/upstream/retire-overlay-lm-tests.patch'
    'platform/upstream/supplement-prediction-tests.patch'
    'platform/upstream/word-boost.patch'
)

function Export-Upstream([string]$Destination, [string[]]$Paths, [switch]$WithLexiconBackport, [switch]$WithCoreBackport) {
    $project = Split-Path $PSScriptRoot -Parent
    $upstream = Join-Path $project 'upstream/shanjie'
    $pin = (Get-Content "$project/UPSTREAM.json" -Raw | ConvertFrom-Json).commit
    if ((git -C $upstream rev-parse HEAD) -ne $pin) { throw 'Upstream is not at the pinned commit.' }
    $destinationPath = [IO.Path]::GetFullPath($Destination)
    if (!$destinationPath.StartsWith([IO.Path]::GetFullPath("$project/build/") ,[StringComparison]::OrdinalIgnoreCase)) { throw 'Export must stay under build/.' }
    New-Item -ItemType Directory -Path $destinationPath -Force | Out-Null
    $archive = Join-Path $destinationPath 'upstream.zip'
    & git -c core.autocrlf=false -c core.eol=lf -C $upstream archive --format=zip -o $archive $pin -- @Paths
    if ($LASTEXITCODE) { throw 'Pinned upstream export failed.' }
    Expand-Archive -LiteralPath $archive -DestinationPath $destinationPath -Force
    if ($WithLexiconBackport -or $WithCoreBackport) {
        $relative = [IO.Path]::GetRelativePath($project, $destinationPath).Replace('\','/')
        $include = @(foreach ($path in $Paths) {
            "--include=$relative/$path"
            "--include=$relative/$path/*"
        })
        $patches = @(if ($WithLexiconBackport) { $upstreamLexiconBackports }) + @(if ($WithCoreBackport) { $upstreamCoreBackports })
        foreach ($patch in $patches) {
            # TSV source records retain their trailing empty columns byte for byte.
            $whitespace = if ($patch -in $upstreamLexiconBackports) { 'nowarn' } else { 'error' }
            & git -C $project apply "--whitespace=$whitespace" "--directory=$relative" @include -- "$project/$patch"
            if ($LASTEXITCODE) { throw "The upstream backport $patch did not apply." }
        }
    }
}
