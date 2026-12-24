<#
.SYNOPSIS
  Preview disposable artifacts. Only -Apply plus an explicit category removes files.
.EXAMPLE
  .\scripts\cleanup.ps1 -Temporary -Run 24 -Preview
  .\scripts\cleanup.ps1 -Incremental -Preview
  .\scripts\cleanup.ps1 -Temporary -OldReports -OlderThanDays 60 -Apply
#>
[CmdletBinding(SupportsShouldProcess=$true)]
param(
    [switch]$Preview, [switch]$Apply, [switch]$Temporary,
    [switch]$Incremental, [switch]$OldReports, [switch]$Build,
    [ValidateRange(1,9999)][int]$Run=21,
    [ValidateRange(1,3650)][int]$OlderThanDays=30
)
$ErrorActionPreference='Stop'
$root=(Resolve-Path -LiteralPath (Split-Path -Parent $PSScriptRoot)).Path
if (!(Test-Path -LiteralPath (Join-Path $root 'Cargo.toml') -PathType Leaf)) { throw 'Expected a Shell++ checkout' }
if ($Apply -and $Preview) { throw 'Choose either -Apply or -Preview' }
$all = !($Temporary -or $Incremental -or $OldReports -or $Build)
if ($Apply -and $all) { throw 'Name a category explicitly with -Apply' }
$targets = [ordered]@{}
if ($Temporary -or $all) { $targets["target/run$Run/tmp"]='Temporary' }
if ($Incremental -or $all) {
    foreach ($base in 'target','server/target') {
        foreach ($mode in 'debug','release','dist','android') {
            if ($mode -eq 'debug' -and ($Build -or $all)) { continue }
            $targets["$base/$mode/incremental"]='Incremental'
        }
    }
}
if ($Build -or $all) {
    foreach ($path in 'target/debug','server/target/debug','apps/android/app/build/intermediates') {
        $targets[$path]='Build'
    }
}
if ($OldReports -or $all) {
    foreach ($path in 'target/ui-screens','target/verify','target/verify-linux','target/verify-android') {
        $targets[$path]='OldReports'
    }
}
function Test-ShellppBusy {
    $jobs = @(Get-Process -Name 'cargo','rustc','rustdoc','clippy-driver','shellpp','shellpp-*','shellpp_*','gradle','gradlew' -ErrorAction SilentlyContinue)
    if ($jobs.Count) { throw 'Build or Shell++ processes detected. Retry after they finish.' }
    if ($Build -and $env:OS -eq 'Windows_NT') {
        $gradle = Get-CimInstance Win32_Process -Filter "Name='java.exe'" |
            Where-Object { $_.CommandLine -match 'GradleDaemon|GradleWrapperMain' }
        if ($gradle) { throw 'Gradle is running. Skip -Build until it exits.' }
    }
}
function Resolve-ShellppArtifact([string]$relative) {
    $path=$root
    foreach($part in $relative.Split('/')) {
        $path=Join-Path $path $part
        if (!(Test-Path -LiteralPath $path -PathType Container)) { return }
        if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link excluded $path" }
    }
    $resolved=(Resolve-Path -LiteralPath $path).Path
    if ($resolved -ne $path -or !$resolved.StartsWith($root + [IO.Path]::DirectorySeparatorChar)) { throw "Unexpected path $resolved" }
    return $resolved
}
$cutoff=(Get-Date).AddDays(-$OlderThanDays)
if ($Apply) { Test-ShellppBusy }
# Inspect all categories before acting so a protected item in a later
# category never causes partial cleanup of earlier categories.
$plan = [Collections.Generic.List[object]]::new()
foreach ($name in $targets.Keys) {
    $path=Resolve-ShellppArtifact $name
    if (!$path) { continue }
    $latest=(Get-Item -LiteralPath $path).LastWriteTime
    $bytes=[long]0
    $dirs=[Collections.Generic.Stack[IO.DirectoryInfo]]::new()
    $dirs.Push([IO.DirectoryInfo]::new($path))
    while ($dirs.Count) {
        foreach($item in $dirs.Pop().EnumerateFileSystemInfos()) {
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Link excluded $item" }
            if ($item.Name -in '.git','.ssh','original','.env','id_rsa','id_ed25519','id_ecdsa','credentials' -or
                $item.Name -like '.env.*' -or $item.Name -match '\.(sqlite3?|db)-(shm|wal|journal)$') {
                throw "Protected file or directory $item"
            }
            if ($item.LastWriteTime -gt $latest) { $latest=$item.LastWriteTime }
            if ($item -is [IO.DirectoryInfo]) { $dirs.Push($item) }
            else {
                if ($item.Extension -in '.jks','.keystore','.bks','.pkcs12','.p12','.pfx','.apk','.aab','.zip','.pem','.key','.sqlite','.db','.sqlite3','.ppk','.kdbx','.ovpn','.jceks','.gpg','.asc','.p8','.keychain','.keychain-db') {
                    throw "Protected file in build directory $item"
                }
                $bytes+=$item.Length
            }
        }
    }
    if ($targets[$name] -eq 'OldReports' -and $latest -ge $cutoff) { continue }
    $plan.Add([pscustomobject]@{Name=$name;Path=$path;Bytes=$bytes;Latest=$latest})
}
foreach ($candidate in $plan) {
    $name=$candidate.Name
    $path=$candidate.Path
    $bytes=$candidate.Bytes
    $action='Preview'
    if ($Apply -and $PSCmdlet.ShouldProcess($path, 'Remove generated artifacts')) {
        Test-ShellppBusy
        if ((Resolve-ShellppArtifact $name) -ne $path) { throw 'Artifact changed during inspection' }
        Remove-Item -LiteralPath $path -Recurse -Force
        $action='Removed'
    }
    [pscustomobject]@{Action=$action; Category=$targets[$name]; MiB=[math]::Round($bytes/1MB,2); Path=$path; LastWriteTime=$candidate.Latest}
}
