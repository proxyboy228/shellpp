<#
.SYNOPSIS
  Build and check the isolated Run 21 emulator fixture, then restore normal debug APK outputs.
  Requires a prebuilt M1 fixture. See docs/mobile/migration.md.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OldRepo,
    [Parameter(Mandatory)][ValidatePattern('^emulator-[0-9]+$')][string]$Serial,
    [Parameter(Mandatory)][ValidatePattern('^ShellppRun21[a-zA-Z0-9_-]*$')][string]$Avd
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$old = (Resolve-Path -LiteralPath $OldRepo).Path
if ($old -eq $root) { throw 'M1 must be built in a separate directory' }
# Run in a child PowerShell process. Owner signing is not used for this test.
Remove-Item -ErrorAction SilentlyContinue Env:SHELLPP_ANDROID_SIGNING, Env:SHELLPP_ANDROID_STORE_PASSWORD, Env:SHELLPP_ANDROID_KEY_PASSWORD
$env:ANDROID_SERIAL = $Serial
$env:CARGO_BUILD_JOBS = '2'
$env:SHELLPP_TEST_RUN = 'run21-mobile'
if (!$env:JAVA_HOME) { $env:JAVA_HOME = 'C:\Program Files\Android\Android Studio\jbr' }
if (!$env:ANDROID_HOME) { $env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk" }
function Build-MobilePair([switch]$Migration) {
    $flags = @('assembleDebug', 'assembleDebugAndroidTest', '--max-workers=2', '--console=plain', '--offline')
    if ($Migration) { $flags += '-PshellppMigrationTest=true' }
    & .\gradlew.bat @flags
    if ($LASTEXITCODE -ne 0) { throw "Android debug build failed (migration=$Migration)" }
}
Push-Location $PSScriptRoot
try {
    try {
        Build-MobilePair -Migration
        & .\verify-migration.ps1 -OldRepo $old -Serial $Serial -Avd $Avd -DisplayChecks
    } finally {
        Build-MobilePair
    }
} finally {
    Pop-Location
}
