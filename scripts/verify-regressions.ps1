#Requires -Version 7
# The real-TSF regressions on owned windows and private desktops, against the built dist/ of one architecture:
# Shift and the add-word popup, English, Caps Lock and Enter keys, focus handoff and add-word rejection, popup lifecycle.
# No registration, foreground activation or desktop input; each case gets its own profile under build/.
param([ValidateSet('x64','x86')][string]$Architecture='x64',[string]$ResultRoot,
    [ValidateSet('add-word','english-keys','submission','tsf_compat','popup_lifecycle')][string[]]$Suites=@('add-word','english-keys','submission','tsf_compat','popup_lifecycle'))
$ErrorActionPreference='Stop'
Import-Module "$PSScriptRoot/test-support.psm1" -ErrorAction Stop
. "$PSScriptRoot/msvc-command.ps1"
$root=Split-Path $PSScriptRoot -Parent
$null=Initialize-TestTimings -ProjectRoot $root -Name 'verify-regressions'
if(!$ResultRoot){$ResultRoot=Join-Path $root ('build/regressions-'+[guid]::NewGuid().ToString('N'))}
$ResultRoot=[IO.Path]::GetFullPath($ResultRoot)
if(Test-Path -LiteralPath $ResultRoot){throw 'Use a fresh result directory.'}
if('add-word' -in $Suites){& "$PSScriptRoot/verify-add-word.ps1" -Architectures $Architecture -ResultRoot "$ResultRoot/add-word"}
if('english-keys' -in $Suites){& "$PSScriptRoot/verify-english-keys.ps1" -Architectures $Architecture -ResultRoot "$ResultRoot/english-keys"}
if('submission' -in $Suites){& "$PSScriptRoot/verify-submission.ps1" -Architectures $Architecture -ResultRoot "$ResultRoot/submission"}
if(!@($Suites|Where-Object{$_ -in 'tsf_compat','popup_lifecycle'}).Count){return}
# The private-desktop harnesses read an uninstalled payload laid out like the installed folder.
$payload=[IO.Path]::GetFullPath("$ResultRoot/payload")
New-Item -ItemType Directory "$payload/$Architecture" -Force|Out-Null
Copy-Item "$root/dist/$Architecture/Featherkey.dll" "$payload/$Architecture" -Force
New-Item -ItemType Junction -Path "$payload/data" -Target "$root/dist/data"|Out-Null
Copy-TestTools -Source "$root/dist/tools" -Destination "$payload/tools"
Set-Content "$payload/installed.json" '{"version":"test","keyboards":3}' -Encoding utf8NoBOM
$lifecycle=@('cancel-command','cancel-deactivate','cancel-double','cancel-escape','cancel-focus-notification','cancel-keyboard-reading',
    'cancel-late','cancel-mouse','cancel-outside','cancel-owner-destroy','cancel-reentry','cancel-save','cancel-stale-notify',
    'cancel-theme-dark','cancel-theme-light')
# Every private desktop uses an isolated profile, TEMP directory and local engine; no process cleanup scans the user's cores.
foreach($suite in @(@('tsf_compat',$null),@('popup_lifecycle',$lifecycle))){
    if($suite[0] -notin $Suites){continue}
    $name=$suite[0];$out="$ResultRoot/$name";New-Item -ItemType Directory $out -Force|Out-Null
    $harness="$out/$name-$Architecture.exe"
    $command=@"
@echo off
$(Get-MsvcSetup $Architecture)
if errorlevel 1 exit /b 1
cl /nologo /std:c++20 /EHsc /O2 /MT /W4 /utf-8 /DUNICODE /D_UNICODE /DNOMINMAX /I"$root/tests/support" "$root/tests/$name.cpp" /Fo"$out/$name.obj" /Fe"$harness" /link ole32.lib oleaut32.lib uuid.lib user32.lib gdi32.lib advapi32.lib
"@
    Set-Content "$out/compile.cmd" $command -Encoding utf8NoBOM
    Invoke-Timed -Name "Compile $name harness ($Architecture)" -Category 'build.cpp.harness' -Details @{architecture=$Architecture;source="tests/$name.cpp"} -Action {
        Invoke-HarnessBuild $command "$out/compile.cmd" $harness "$out/compile.log"
        if($LASTEXITCODE){throw "$name harness compile failed: $Architecture ($out/compile.log)"}
    }
    $cases=if($suite[1]){@{Cases=$suite[1]}}else{@{}}
    & "$PSScriptRoot/verify-private-desktop.ps1" -Payload $payload -Harness $harness -Output "$out/cases" @cases
}
Write-Host "PASS real-TSF regressions ($Architecture)"
