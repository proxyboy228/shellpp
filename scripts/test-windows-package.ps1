# Local Windows artifact smoke test. Never run the distributed setup EXE.
# Test the file operations of the reviewed NSIS source on a disposable tree.
[CmdletBinding()]
param(
    [string]$PackageDir = 'target/run21/release',
    [string]$Makensis = 'makensis.exe'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
Add-Type -AssemblyName System.IO.Compression.FileSystem
Add-Type -AssemblyName System.Drawing
$repo = Split-Path -Parent $PSScriptRoot
$package = (Resolve-Path -LiteralPath $PackageDir).Path
$archive = @(Get-ChildItem -LiteralPath $package -File -Filter 'shellpp-*-windows-x64.zip')
if ($archive.Count -ne 1) { throw 'Expected one Windows x64 zip' }
$zip = $archive[0].FullName
$setup = Join-Path $package ($archive[0].BaseName + '-setup.exe')
foreach ($file in $zip,$setup) {
    $hash = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash
    if ([IO.File]::ReadAllText("$file.sha256").Trim() -ne "$hash  $([IO.Path]::GetFileName($file))") {
        throw "Checksum mismatch for $file"
    }
    Write-Output "Verified $([IO.Path]::GetFileName($file)) $hash"
}

$base = $repo
foreach ($segment in 'target','run21','win-qa') {
    $base = Join-Path $base $segment
    if (!(Test-Path -LiteralPath $base)) { New-Item -ItemType Directory -Path $base | Out-Null }
    if ((Get-Item -LiteralPath $base).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw "Refusing link $base"
    }
}
$root = Join-Path $base ([guid]::NewGuid().ToString('N'))
if ($root -match '[$!]') { throw 'Use an NSIS-safe checkout path' }
New-Item -ItemType Directory -Path $root | Out-Null
# Use only ASCII source text for Windows PowerShell 5.1.
$unicode = -join ([char[]](0x422,0x435,0x441,0x442))
$portable = Join-Path $root "$unicode portable"
$install = Join-Path $root "$unicode Shell++"
$profileDir = Join-Path $root "$unicode data"
$testInstaller = Join-Path $root 'test-setup.exe'
$testSource = Join-Path $root 'test.nsi'
$payload = @('shellpp.exe','LICENSE','THIRD_PARTY_NOTICES.md')

function Invoke-PackageProbe([string]$Exe,[string]$Arguments) {
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Exe
    $start.Arguments = $Arguments
    $start.WorkingDirectory = $root
    $start.CreateNoWindow = $true
    $start.WindowStyle = 'Hidden'
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.StandardOutputEncoding = [Text.Encoding]::UTF8
    foreach ($key in 'TEMP','TMP','APPDATA','LOCALAPPDATA','USERPROFILE') {
        $start.EnvironmentVariables[$key] = $root
    }
    $start.EnvironmentVariables['SHELLPP_TEST'] = '1'
    $start.EnvironmentVariables['SHELLPP_DATA_DIR'] = $profileDir
    $process = [Diagnostics.Process]::Start($start)
    try {
        $output = $process.StandardOutput.ReadToEndAsync()
        if (!$process.WaitForExit(60000)) {
            $process.Kill()
            throw "Timed out $Exe"
        }
        if ($process.ExitCode -ne 0) { throw "Probe failed $Exe ($($process.ExitCode))" }
        if ($Arguments -eq '--print-data-dir' -and $output.Result.Trim() -ne $profileDir) {
            throw "Profile redirection failed for $Exe"
        }
    } finally { $process.Dispose() }
}
function Test-PackagePayload {
    foreach ($name in $payload) {
        if ((Get-FileHash -LiteralPath (Join-Path $install $name)).Hash -ne
            (Get-FileHash -LiteralPath (Join-Path $portable $name)).Hash) { throw "Changed $name" }
    }
    Invoke-PackageProbe (Join-Path $install 'shellpp.exe') '--print-data-dir'
}

try {
    $reader = [IO.Compression.ZipFile]::OpenRead($zip)
    try {
        $expected = $payload + 'README-portable.txt'
        if ($reader.Entries.Count -ne $expected.Count) { throw 'Unexpected zip entry count' }
        New-Item -ItemType Directory -Path $portable,$profileDir | Out-Null
        foreach ($name in $expected) {
            $entry = $reader.GetEntry($name)
            if (!$entry -or !$entry.Length -or $entry.Length -gt 200MB) { throw "Bad zip entry $name" }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,(Join-Path $portable $name))
        }
    } finally { $reader.Dispose() }
    $exe = Join-Path $portable 'shellpp.exe'
    $targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $repo 'target' }
    $dist = Join-Path $targetDir 'dist/shellpp.exe'
    if ((Get-FileHash -LiteralPath $exe).Hash -ne (Get-FileHash -LiteralPath $dist).Hash) {
        throw 'Portable EXE differs from local dist. Refusing to run it.'
    }
    $version = [Diagnostics.FileVersionInfo]::GetVersionInfo($exe).ProductVersion
    if (!$version -or $archive[0].BaseName -ne "shellpp-$version-windows-x64") {
        throw 'EXE version does not match package name'
    }
    $icon = [Drawing.Icon]::ExtractAssociatedIcon($exe)
    if (!$icon) { throw 'No application icon' }
    $icon.Dispose()
    Invoke-PackageProbe $exe '--print-data-dir'
    Write-Output "Portable profile and icon OK. Product version $version"

    $source = [IO.File]::ReadAllText((Join-Path $repo 'release/windows-installer.nsi')).Replace("`r`n","`n")
    # Pin the reviewed template so newly added integrations cannot run accidentally.
    $sha = [Security.Cryptography.SHA256]::Create()
    try { $digest = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($source))).Replace('-','') }
    finally { $sha.Dispose() }
    if ($digest -ne 'FD583CA00DEA8710724BA031F996EC7F5B5E84E76996E10D1EB67BF696038BDF') {
        throw 'Installer template changed. Review file and integration commands before updating the hash.'
    }
    $source = $source -replace '(?m)^ *(?:WriteReg\w*|DeleteRegKey|CreateShortcut|Delete "\$SMPROGRAMS).*$', ''
    $source = $source.Replace('InstallDir "$LOCALAPPDATA\Programs\Shell++"',('InstallDir "' + $install + '"'))
    $source = $source.Replace('SetCompressor /SOLID lzma', "SetCompress off`nSilentInstall silent`nSilentUnInstall silent")
    if ($source -match 'HKCU|\$SMPROGRAMS|\$LOCALAPPDATA|CreateShortcut|WriteReg|DeleteReg') {
        throw 'Unexpected Windows integration'
    }
    [IO.File]::WriteAllText($testSource,$source,[Text.UTF8Encoding]::new($true))
    $compiler = (Get-Command $Makensis -CommandType Application).Source
    & $compiler '/V2' '/NOCD' "/DINSTALLER=$testInstaller" "/DPAYLOAD=$portable" '/DVERSION=qa' $testSource
    if ($LASTEXITCODE) { throw 'Test installer build failed' }

    $marker = Join-Path $profileDir 'shellpp.db'
    [IO.File]::WriteAllText($marker,[guid]::NewGuid().ToString())
    $original = (Get-FileHash -LiteralPath $marker).Hash
    Invoke-PackageProbe $testInstaller '/S'
    Test-PackagePayload
    Write-Output 'Clean installation OK'
    # Simulate a superseded payload without executing an old or foreign binary.
    $keep = Join-Path $install 'keep.txt'
    [IO.File]::WriteAllText($keep,'extra')
    foreach ($name in $payload) { [IO.File]::WriteAllText((Join-Path $install $name),'obsolete') }
    Invoke-PackageProbe $testInstaller '/S'
    Test-PackagePayload
    Write-Output 'Replacement of all three payload files OK'
    # NSIS copies its uninstaller to TEMP, launches it, then exits. Wait for
    # the last file operation instead of treating the launch as completion.
    $uninstaller = Join-Path $install 'Uninstall.exe'
    Invoke-PackageProbe $uninstaller '/S'
    for ($i = 0; $i -lt 100 -and (Test-Path -LiteralPath $uninstaller); $i++) {
        Start-Sleep -Milliseconds 100
    }
    foreach ($name in ($payload + 'Uninstall.exe')) {
        if (Test-Path -LiteralPath (Join-Path $install $name)) { throw "Uninstall retained $name" }
    }
    if ((Get-FileHash -LiteralPath $marker).Hash -ne $original -or [IO.File]::ReadAllText($keep) -ne 'extra') {
        throw 'Unexpected change to test data'
    }
    Write-Output 'Uninstall preserved the synthetic profile and unrelated file'
} finally {
    $resolved = (Resolve-Path -LiteralPath $root).Path
    if ($resolved -ne $root -or (Split-Path -Parent $resolved) -ne $base -or
        (Get-Item -LiteralPath $resolved).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Unexpected test directory, cleanup refused'
    }
    Remove-Item -LiteralPath $resolved -Recurse -Force
}
