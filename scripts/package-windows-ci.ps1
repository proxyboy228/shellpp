# Use the same portable NSIS compiler in CI and for a tag. Do not install
# anything globally or rely on tools preinstalled on the runner.
$ErrorActionPreference = 'Stop'
$tools = Join-Path $env:RUNNER_TEMP ('shellpp-nsis-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tools | Out-Null
$archive = Join-Path $tools 'nsis.zip'
$url = 'https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip'
$sha256 = 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
& curl.exe --fail --location --retry 3 --output $archive $url
if ($LASTEXITCODE -ne 0 -or (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $sha256) {
    throw 'NSIS download or checksum verification failed'
}
Expand-Archive -LiteralPath $archive -DestinationPath $tools
$nsis = Join-Path $tools 'nsis-3.13'
$compiler = Join-Path $nsis 'makensis.exe'
if (!(Test-Path -LiteralPath $compiler -PathType Leaf)) { throw 'No NSIS compiler' }
$env:PATH = "$nsis;$env:PATH"
& "$PSScriptRoot\package-windows.ps1" -Installer
if ($LASTEXITCODE -ne 0) { throw 'Windows packaging failed' }
& "$PSScriptRoot\test-windows-package.ps1" -PackageDir "$PSScriptRoot\..\target\package" -Makensis $compiler
