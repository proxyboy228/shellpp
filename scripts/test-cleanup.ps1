# Exercise the preview and refusal paths on disposable, empty marker files only.
$ErrorActionPreference='Stop'
$root=Join-Path (Split-Path -Parent $PSScriptRoot) ("target/cleanup-test-"+[guid]::NewGuid().ToString('N'))
$script=Join-Path $root 'scripts/cleanup.ps1'
$tmp=Join-Path $root 'target/run21/tmp'
New-Item -ItemType Directory -Path $tmp,(Split-Path -Parent $script) | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'cleanup.ps1') -Destination $script
$manifest=Join-Path $root 'Cargo.toml'
New-Item -ItemType File -Path $manifest | Out-Null
try {
    $preview=@(& $script -Temporary -Preview)
    if ($preview.Count -ne 1 -or $preview[0].Action -ne 'Preview') {throw 'Expected one temporary preview'}
    foreach ($extension in 'jks','keystore','pkcs12','bks','p12','pfx','key','pem','apk','aab','db','sqlite','zip') {
        $path=Join-Path $tmp "marker.$extension"
        New-Item -ItemType File -Path $path | Out-Null
        try {
            & $script -Temporary -Preview | Out-Null
            throw "Missed $extension"
        } catch {
            if ($_.Exception.Message -notlike 'Protected file*') { throw }
            if (!(Test-Path -LiteralPath $path)) { throw 'Preview removed a file' }
        } finally {Remove-Item -LiteralPath $path}
    }
    try {& $script -Apply;throw 'Unscoped cleanup was allowed'} catch {
        if ($_.Exception.Message -notlike 'Name a category*'){throw}
    }
    Write-Output 'Preview, scope and 13 protected extensions passed'
} finally {
    Remove-Item -LiteralPath $script,$manifest
    foreach ($child in 'target/run21/tmp','target/run21','target','scripts'){
        [IO.Directory]::Delete((Join-Path $root $child),$false)
    }
    [IO.Directory]::Delete($root,$false)
}
