<#
.SYNOPSIS
  Account for the checkout, including ignored artifacts. No writes or link traversal.
#>
[CmdletBinding()]
param([switch]$Json)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$groups = [ordered]@{
    'Incremental' = '^(server/)?target/[^/]+/incremental/'
    'Desktop debug' = '^target/debug/'
    'Release binaries and intermediates' = '^target/(release|dist)/'
    'Android builds' = '^(apps/android/(app/)?build/|target/[^/]+-linux-android/)'
    'Gradle project cache' = '^apps/android/\.gradle/'
    'Server builds' = '^server/target/'
    'Linux artifacts' = '^target/(run\d+/)?(linux-desktop|verify-linux)/'
    'Screenshots' = $null # Classified by both directory and extension below.
    'Release packages' = '^(dist/|target/((run\d+/)?(packages?|package-[^/]+|windows)/|run\d+/(release|debian)/|release-dry-run/dist/))'
    'Tests and reports' = '^(target/(verify[^/]*|run\d+(-[^/]+)?|soak(-[^/]+)?|release-dry-run)/|docs/overnight/)'
    'Other Cargo artifacts' = '^target/'
    'Documentation' = '^docs/'
    'Git metadata' = '^\.git(/|$)'
    'Source and other files' = '.'
}
$screenshotDirs = '^(docs/overnight/run\d+/|target/(ui-screens|android-screens|linux-desktop)/|target/run\d+/(matrix|screens(-[^/]+)?|linux-desktop|visual)/)'
$bytes = @{}
$stack = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
$stack.Push([IO.DirectoryInfo]::new($root))
$skipped = 0
while ($stack.Count) {
    $dir = $stack.Pop()
    $rel = ($dir.FullName.Substring($root.Length).TrimStart('\','/') + '/').Replace('\','/')
    $containsScreenshots = $rel -match $screenshotDirs
    $sum = [long]0
    foreach ($entry in $dir.EnumerateFileSystemInfos()) {
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { $skipped++; continue }
        if ($entry -is [IO.DirectoryInfo]) { $stack.Push($entry); continue }
        if ($containsScreenshots -and $entry.Extension -in '.png','.jpg') {
            $bytes['Screenshots'] += [long]$entry.Length
        } else { $sum += $entry.Length }
    }
    foreach ($group in $groups.Keys) {
        if ($groups[$group] -and $rel -match $groups[$group]) { $bytes[$group] += $sum; break }
    }
}
$rows = foreach ($group in $groups.Keys) {
    [pscustomobject]@{ Category=$group; Bytes=[long]$bytes[$group]; MiB=[math]::Round($bytes[$group]/1MB,2) }
}
$total = ($rows | Measure-Object Bytes -Sum).Sum
if ($Json) {
    [pscustomobject]@{ Categories=$rows; TotalBytes=$total; LinksSkipped=$skipped } | ConvertTo-Json -Depth 4
} else {
    $rows
    [pscustomobject]@{ Category="Total ($skipped links skipped)"; Bytes=$total; MiB=[math]::Round($total/1MB,2) }
}
