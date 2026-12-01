#Requires -Version 7
param([ValidateSet('x64','x86')][string]$Architecture='x64',[string]$DataRoot,[switch]$Release)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot -Parent
Import-Module "$PSScriptRoot/test-support.psm1" -ErrorAction Stop
$target=if($Architecture -eq 'x64'){'x86_64-pc-windows-msvc'}else{'i686-pc-windows-msvc'}
$cacheCase='mixed_regression::sessions_on_one_model_share_the_digit_tables'
$boostCase='mixed_regression::school_word_boost_reaches_windows_models_without_changing_general_phrases'
# This assertion inspects process-wide cache identity. Other tests use enough
# lexicons to evict its entries while it opens the two sessions.
$previousDataRoot=$env:SHANJIE_TEST_DATA_ROOT
if($DataRoot){$env:SHANJIE_TEST_DATA_ROOT=[IO.Path]::GetFullPath($DataRoot)}
try {
foreach($phase in 'input','cache-identity','word-boost') {
    # The shipping F32 forward-pass check uses optimized code even in FULL;
    # its assertions and model/data fixture remain identical.
    $cargoProfile=@(if($Release -or $phase -eq 'word-boost'){Get-WindowsCargoReleaseArgs $Architecture})
    $arguments=if($phase -eq 'input'){@('--ignored','mixed_regression','--skip',$cacheCase,'--skip',$boostCase)}elseif($phase -eq 'word-boost'){@('--ignored','--exact',$boostCase)}else{@('--ignored','--exact',$cacheCase)}
    Invoke-Timed -Name "Mixed-input regression $phase ($Architecture)" -Category 'rust.mixed-regression' -Details @{target=$target;phase=$phase} -Action {
        $exactCasePassed = $false
        & cargo test @cargoProfile --manifest-path "$root/windows/Cargo.toml" --lib --target $target -- @arguments 2>&1 |
            ForEach-Object {
                $line = $_.ToString()
                if ($line -match '^test result: ok\. 1 passed; 0 failed; 0 ignored;') { $exactCasePassed = $true }
                Write-Host $line
            }
        if($LASTEXITCODE){throw "Mixed-input regression $phase failed for $Architecture."}
        if($phase -ne 'input' -and !$exactCasePassed){throw "Mixed-input regression $phase must execute exactly one test for $Architecture."}
    }
}
}
finally{$env:SHANJIE_TEST_DATA_ROOT=$previousDataRoot}
