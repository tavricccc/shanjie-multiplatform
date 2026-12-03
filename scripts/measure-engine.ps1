#Requires -Version 7
param(
    [switch]$Learning,
    [ValidateSet('x64','x86')][string]$Architecture = 'x64',
    [string]$RuntimeRoot
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/msvc-command.ps1"
$root = Split-Path $PSScriptRoot -Parent
$runtime = if ($RuntimeRoot) { [IO.Path]::GetFullPath($RuntimeRoot) } else { [IO.Path]::GetFullPath("$root/dist") }
$target = if ($Architecture -eq 'x64') { 'x86_64-pc-windows-msvc' } else { 'i686-pc-windows-msvc' }
$nativeDir = "$root/build/native-$Architecture"
$harnessName = if ($Architecture -eq 'x64') { 'engine-perf.exe' } else { "engine-perf-$Architecture.exe" }
$harnessExe = "$root/build/$harnessName"
$coreExe = Join-Path $runtime 'tools/featherkey-core.exe'
$dataDir = Join-Path $runtime 'data'
if (!(Test-Path -LiteralPath $coreExe)) { throw "Measurement runtime is missing core executable: $coreExe" }
if (!(Test-Path -LiteralPath $dataDir)) { throw "Measurement runtime is missing data directory: $dataDir" }
New-Item -ItemType Directory -Path $nativeDir -Force | Out-Null
$command = @"
@echo off
$(Get-MsvcSetup $Architecture)
if errorlevel 1 exit /b 1
cd /d "$nativeDir"
cl /nologo /std:c++20 /EHsc /O2 /MT /utf-8 /DUNICODE /D_UNICODE /DNOMINMAX /I"$root/tests/support" /I"$root/upstream/shanjie/core/include" "$root/tests/engine_perf.cpp" "$root/tests/support/engine.cpp" "$root/windows/target/$target/release/featherkey_windows.lib" /link /OUT:"$harnessExe" user32.lib shell32.lib advapi32.lib bcrypt.lib ntdll.lib ws2_32.lib userenv.lib psapi.lib ole32.lib oleaut32.lib gdi32.lib d2d1.lib dwrite.lib dwmapi.lib windowsapp.lib wer.lib
"@
Invoke-HarnessBuild $command "$nativeDir/engine-perf.cmd" $harnessExe
if ($LASTEXITCODE) { throw 'Engine benchmark build failed.' }
$envNames = @(
    'LOCALAPPDATA',
    'SHANJIE_TEST_PROFILE',
    'SHANJIE_HEADLESS',
    'SHANJIE_CORE_LOCAL',
    'SHANJIE_TEST_FAULT',
    'SHANJIE_TEST_FAULT_SEQUENCE',
    'SHANJIE_TEST_FAULT_OP'
)
$saved = @{}
foreach ($name in $envNames) { $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process') }
function Invoke-CoreControl([string]$Argument, [int]$TimeoutMs = 5000) {
    $start = [Diagnostics.ProcessStartInfo]::new($coreExe)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
    $start.StandardErrorEncoding = [Text.UTF8Encoding]::new($false)
    $start.ArgumentList.Add($Argument)
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        $stderrTask = $process.StandardError.ReadToEndAsync()
        $exited = $process.WaitForExit($TimeoutMs)
        if (!$exited) {
            $process.Kill($true)
            $process.WaitForExit()
        }
        return [pscustomobject]@{
            TimedOut = !$exited
            ExitCode = $process.ExitCode
            Stdout   = $stdoutTask.GetAwaiter().GetResult().Trim()
            Stderr   = $stderrTask.GetAwaiter().GetResult().Trim()
        }
    } finally { $process.Dispose() }
}
$benchmarkSucceeded = $false
try {
    $env:SHANJIE_TEST_PROFILE = '1'
    $env:SHANJIE_HEADLESS = '1'
    $env:SHANJIE_CORE_LOCAL = $null
    $env:SHANJIE_TEST_FAULT = $null
    $env:SHANJIE_TEST_FAULT_SEQUENCE = $null
    $env:SHANJIE_TEST_FAULT_OP = $null
    $profileBase = if ($Learning) { 'perf-profile-learning' } else { 'perf-profile' }
    $profileName = if ($Architecture -eq 'x64') { $profileBase } else { "$profileBase-$Architecture" }
    $measurementProfile = "$root/build/$profileName"
    $env:LOCALAPPDATA = [IO.Path]::GetFullPath($measurementProfile)
    New-Item -ItemType Directory -Path $env:LOCALAPPDATA -Force | Out-Null
    if ($Learning) {
        New-Item -ItemType Directory -Path "$env:LOCALAPPDATA/Featherkey" -Force | Out-Null
        $day = [int][Math]::Floor(([DateTime]::Today - [DateTime]::new(1970,1,1)).TotalDays)
        $rows = [Text.StringBuilder]::new("#shanjie-learning v1`n")
        foreach ($index in 0..7999) { [void]$rows.Append("字$([char](0x4e00+$index))`tㄋㄧˇ`t妳`t1`t$day`n") }
        [IO.File]::WriteAllText("$env:LOCALAPPDATA/Featherkey/learning.tsv",$rows.ToString())
    }
    $arguments = @($dataDir)
    if ($Learning) { $arguments += '--learning' }
    & $harnessExe @arguments
    if ($LASTEXITCODE) { throw 'Engine benchmark failed.' }
    $benchmarkSucceeded = $true
} finally {
    try {
        # Engine::free releases the session; the resident process has its own lifetime.
        # Keep the isolated profile selected while stopping only this measurement's core.
        $corePid = $null
        $status = Invoke-CoreControl '--status' 5000
        if (!$status.TimedOut -and $status.ExitCode -eq 0 -and $status.Stdout) {
            $corePid = [int]($status.Stdout | ConvertFrom-Json).pid
        }
        $resident = if ($corePid) { Get-Process -Id $corePid -ErrorAction SilentlyContinue }
        $stop = Invoke-CoreControl '--stop' 10000
        try {
            $residentExited = !$resident -or $resident.WaitForExit(5000)
            Write-Host "CLEANUP architecture=$Architecture core_pid=$corePid stop_exit=$($stop.ExitCode) stop_timed_out=$($stop.TimedOut) resident_exited=$residentExited stderr=[$($stop.Stderr)]"
            if (!$benchmarkSucceeded) { Write-Warning 'Benchmark failed; cleanup diagnostics are recorded above.' }
            elseif ($status.TimedOut -or $status.ExitCode -ne 0) {
                throw "Measurement core status failed (exit=$($status.ExitCode), timeout=$($status.TimedOut), stderr=$($status.Stderr))."
            }
            elseif ($stop.TimedOut) {
                throw "Measurement core stop request timed out after 10000 ms (core=$coreExe, profile=$env:LOCALAPPDATA)."
            }
            elseif ($stop.ExitCode -ne 0) {
                throw "Measurement core stop request failed (exit=$($stop.ExitCode), stderr=$($stop.Stderr), stdout=$($stop.Stdout), core=$coreExe, profile=$env:LOCALAPPDATA)."
            }
            elseif (!$residentExited) {
                throw "Measurement resident core (pid=$corePid) did not exit within 5000 ms after --stop."
            }
        } finally { if ($resident) { $resident.Dispose() } }
    } finally {
        foreach ($name in $saved.Keys) { [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process') }
    }
}
