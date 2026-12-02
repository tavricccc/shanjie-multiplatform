#Requires -Version 7
param(
    [ValidateSet('x64','x86')][string]$Architecture='x64',
    [string]$DataRoot,
    [switch]$Release,
    [string]$Scenario,
    [string]$FixtureRoot
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
Import-Module "$PSScriptRoot/test-support.psm1" -ErrorAction Stop
$target=if($Architecture -eq 'x64'){'x86_64-pc-windows-msvc'}else{'i686-pc-windows-msvc'}
$profile=if($Release){'release'}else{'test'}
$cargoProfile=@(if($Release){Get-WindowsCargoReleaseArgs $Architecture})
$cases=@(Get-Content -LiteralPath "$root/tests/mixed_regression_cases.txt")
$prefix='mixed_regression::'
# The shipping F32 forward-pass check needs optimized code even in FULL; its
# assertions, model and data stay the same as in the other cases.
$optimizedCases=@('school_word_boost_reaches_windows_models_without_changing_general_phrases')
if ($Scenario -and $Scenario -ne 'compile' -and $Scenario -cnotin $cases) {
    throw "Unknown mixed-input case: $Scenario"
}
if ([bool]$Scenario -ne [bool]$FixtureRoot) {
    throw 'A CTest mixed-input case and its binary fixture directory must be given together.'
}
$receiptPath=if($FixtureRoot){Join-Path $FixtureRoot "$Architecture-$profile.json"}
$previousManifest=$env:CARGO_MANIFEST_DIR
$previousManifestPath=$env:CARGO_MANIFEST_PATH
$previousDataRoot=$env:SHANJIE_TEST_DATA_ROOT
if($DataRoot){$env:SHANJIE_TEST_DATA_ROOT=[IO.Path]::GetFullPath($DataRoot)}
Push-Location "$root/windows"
try {
    if (!$Scenario) {
        # Keep the direct diagnostic wrapper's previous parallel input arm.
        # The identity assertion still requires its own process.
        $cacheCase="${prefix}sessions_on_one_model_share_the_digit_tables"
        $skipOptimized=@($optimizedCases | ForEach-Object { '--skip',"$prefix$_" })
        foreach ($phase in @('input','cache-identity') + @($optimizedCases)) {
            $phaseProfile=if($phase -cin $optimizedCases){@(Get-WindowsCargoReleaseArgs $Architecture)}else{$cargoProfile}
            $arguments=if($phase -eq 'input'){@('--ignored','mixed_regression','--skip',$cacheCase)+$skipOptimized}elseif($phase -eq 'cache-identity'){@('--ignored','--exact',$cacheCase)}else{@('--ignored','--exact',"$prefix$phase")}
            Invoke-Timed -Name "Mixed-input regression $phase ($Architecture)" -Category 'rust.mixed-regression' -Details @{target=$target;phase=$phase} -Action {
                & cargo test @phaseProfile --manifest-path "$root/windows/Cargo.toml" --lib --target $target -- @arguments
                if($LASTEXITCODE){throw "Mixed-input regression $phase failed for $Architecture."}
            }
        }
        return
    }
    # Match the workspace context the direct Cargo test used.
    $env:CARGO_MANIFEST_DIR="$root/windows"
    $env:CARGO_MANIFEST_PATH="$root/windows/Cargo.toml"
    if ($Scenario -eq 'compile') {
        $executable = Build-WindowsTestLibrary -Architecture $Architecture -Release:$Release
        $registered = @($cases | ForEach-Object { "$prefix$_" })
        $listed = @(& $executable --ignored --list --color never $prefix)
        if ($LASTEXITCODE) { throw "Cannot list ignored mixed-input tests for $Architecture." }
        $actual = @($listed | Where-Object { $_ -like "$prefix*: test" } | ForEach-Object { $_ -replace ': test$','' })
        if (@($registered | Sort-Object -Unique).Count -ne $registered.Count -or
            $actual.Count -ne $registered.Count -or @(Compare-Object $registered $actual -CaseSensitive).Count) {
            throw "Registered mixed-input cases differ from the actual ignored Rust tests for $Architecture. Registered: $registered. Actual: $actual."
        }
        $optimized = if ($Release) { $executable } else { Build-WindowsTestLibrary -Architecture $Architecture -Release }
        $null = New-Item -ItemType Directory -Path $FixtureRoot -Force
        @{executable=$executable; sha256=(Get-FileHash -LiteralPath $executable).Hash
          optimized_executable=$optimized; optimized_sha256=(Get-FileHash -LiteralPath $optimized).Hash} |
            ConvertTo-Json | Set-Content -LiteralPath $receiptPath -Encoding utf8NoBOM
        return
    }
    $receipt = Get-Content -LiteralPath $receiptPath -Raw | ConvertFrom-Json
    $executable, $expectedHash = if ($Scenario -cin $optimizedCases) {
        $receipt.optimized_executable, $receipt.optimized_sha256
    } else { $receipt.executable, $receipt.sha256 }
    if (!$executable -or (Get-FileHash -LiteralPath $executable).Hash -cne $expectedHash) {
        throw "The mixed-input test binary changed after compilation for $Architecture."
    }
    # Each case has its own process, including the cache-identity assertion.
    Invoke-Timed -Name "Mixed-input regression $Scenario ($Architecture)" -Category 'rust.mixed-regression' -Details @{target=$target;case=$Scenario;profile=$profile} -Action {
        & $executable --ignored --exact "$prefix$Scenario" --test-threads=1 --color never 2>&1 |
            Tee-Object -Variable output | Write-Host
        if ($LASTEXITCODE -or !($output -like 'test result: ok. 1 passed; 0 failed;*')) {
            throw "Mixed-input regression $Scenario failed or did not execute for $Architecture."
        }
    }
}
finally {
    Pop-Location
    $env:CARGO_MANIFEST_DIR=$previousManifest
    $env:CARGO_MANIFEST_PATH=$previousManifestPath
    $env:SHANJIE_TEST_DATA_ROOT=$previousDataRoot
}
