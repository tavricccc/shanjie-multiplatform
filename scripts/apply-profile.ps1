#Requires -Version 7
param([Parameter(Mandatory)][string]$ProfileFile)
$ErrorActionPreference = 'Stop'
& (Join-Path $PSScriptRoot '../tools/featherkey-manager.exe') apply-profile (Resolve-Path -LiteralPath $ProfileFile).Path
if ($LASTEXITCODE) { throw '輕羽注音設定套用未完成。' }
