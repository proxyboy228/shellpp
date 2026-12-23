<#
.SYNOPSIS
  Test M1 -> current with prebuilt debug APK pairs and a dedicated API 37 emulator.
  See docs/mobile/migration.md. Never launches an emulator or selects a physical device.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$OldRepo,
    [Parameter(Mandatory)][ValidatePattern('^emulator-[0-9]+$')][string]$Serial,
    [Parameter(Mandatory)][ValidatePattern('^ShellppRun21[a-zA-Z0-9_-]*$')][string]$Avd,
    [switch]$DisplayChecks
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$sdk = if ($env:ANDROID_HOME) { $env:ANDROID_HOME } else { "$env:LOCALAPPDATA\Android\Sdk" }
$adb = Join-Path $sdk 'platform-tools\adb.exe'
$aapt = Join-Path $sdk 'build-tools\36.0.0\aapt.exe'
$bash = Join-Path (Split-Path -Parent (Split-Path -Parent (Get-Command git).Source)) 'bin\bash.exe'
$app = 'io.github.proxyboy228.shellpp.run21migration'
$installed = $false
$runner = $false
$server = $false
$work = Join-Path $root ('target\verify-android\migration-' + [guid]::NewGuid().ToString('N'))
function Assert-MigrationDevice {
    $deviceName = @(& $adb -s $Serial emu avd name)
    if ($LASTEXITCODE -ne 0 -or $deviceName[0] -cne $Avd) { throw 'Unexpected emulator' }
}
function Get-MigrationApk([string]$repo,[string]$suffix,[string]$version) {
    $folder = Join-Path $repo 'apps\android\app\build\outputs\apk'
    $file = if ($suffix) { Join-Path $folder 'androidTest\debug\app-debug-androidTest.apk' }
        else { Join-Path $folder 'debug\app-debug.apk' }
    $line = @(& $aapt dump badging $file | Select-String '^package:')[0]
    if ($LASTEXITCODE -ne 0 -or !$line -or !("$line").Contains("name='$app$suffix'") -or
        (!$suffix -and !("$line").Contains("versionCode='$version'"))) {
        throw "Unexpected APK identity or version in $file"
    }
    return $file
}
function Install-MigrationApk([string]$file,[switch]$Upgrade) {
    Assert-MigrationDevice
    $flags = @('-t')
    if ($Upgrade) { $flags += '-r' }
    $result = & $adb -s $Serial install @flags $file
    if ($LASTEXITCODE -ne 0 -or !($result -match '^Success')) { throw "Installation failed for $file" }
}
function Test-MigrationClass([string]$class) {
    Assert-MigrationDevice
    $result = & $adb -s $Serial shell am instrument -w -r -e class "dev.shellpp.android.$class" @instrumentArgs "$app.test/androidx.test.runner.AndroidJUnitRunner"
    if ($LASTEXITCODE -ne 0 -or !($result -match 'OK \(1 test\)') -or ($result -match 'INSTRUMENTATION_STATUS_CODE: -')) {
        # Only class names and source locations. Never log inputs, credentials or terminal output.
        $result | Select-String -Pattern 'at dev\.shellpp\.android\.[a-zA-Z0-9_$.]+\([a-zA-Z0-9_]+\.kt:[0-9]+\)' |
            ForEach-Object { Write-Output $_.Matches[0].Value }
        throw "$class did not pass"
    }
    Write-Output "$class passed"
}
Assert-MigrationDevice
if ((& $adb -s $Serial shell getprop ro.build.version.sdk) -ne '37') { throw 'Use an API 37 emulator' }
$existing = & $adb -s $Serial shell pm list packages $app
if ($LASTEXITCODE -ne 0 -or $existing) { throw 'Expected an empty migration sandbox' }
$old = Get-MigrationApk $OldRepo '' '2'
$oldTests = Get-MigrationApk $OldRepo '.test' ''
$new = Get-MigrationApk $root '' '3'
$newTests = Get-MigrationApk $root '.test' ''
try {
    New-Item -ItemType Directory -Path $work -Force | Out-Null
    & $bash (Join-Path $root 'tests\openssh\start.sh') $work
    if ($LASTEXITCODE -ne 0) { throw 'OpenSSH fixture failed to start' }
    $server = $true
    $data = Get-Content -Raw -LiteralPath (Join-Path $work 'server.json') | ConvertFrom-Json
    $instrumentArgs = @('-e','vaultPassword',('migration-' + [guid]::NewGuid().ToString('N')),
        '-e','sshPort',"$($data.port)",'-e','sshUser',"$($data.users.password.name)",'-e','sshPassword',"$($data.users.password.password)")
    Install-MigrationApk $old
    $installed = $true
    Install-MigrationApk $oldTests
    $runner = $true
    Test-MigrationClass 'VaultFirstRunTest'
    Install-MigrationApk $new -Upgrade
    Install-MigrationApk $newTests -Upgrade
    Test-MigrationClass 'VaultAfterRestartTest'
    Test-MigrationClass 'MigrationTest'
    Test-MigrationClass 'MobileFlowsTest'
    if ($DisplayChecks) { Test-MigrationClass 'MobileDisplayTest' }
} finally {
    try {
        if ($runner -or $installed) { Assert-MigrationDevice }
        if ($runner) { & $adb -s $Serial uninstall "$app.test" }
        if ($installed) { & $adb -s $Serial uninstall $app }
        $remaining = & $adb -s $Serial shell pm list packages $app
        if ($LASTEXITCODE -ne 0 -or $remaining) { throw 'Check cleanup of the migration sandbox' }
    } finally {
        if ($server) {
            & $bash (Join-Path $root 'tests\openssh\stop.sh') $work
            if ($LASTEXITCODE -ne 0) { throw 'Check cleanup of the OpenSSH fixture' }
        }
        foreach ($file in 'client_ed25519','client_ed25519.pub','server.json','server.json.tmp') {
            Remove-Item -LiteralPath (Join-Path $work $file) -Force -ErrorAction SilentlyContinue
        }
    }
}
