# Writes final\SHA256SUMS.txt: the SHA-256 of every release zip in final\ and of the
# vietype.exe inside it, newest first. Then prints the newest release's two hashes in the form
# README.md uses under "Release hashes". Run it after a new zip is in final\.
# final\ is outside git. The hashes of each release also go in its release notes.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$final = Join-Path (Split-Path $PSScriptRoot) 'final'
$sha = [Security.Cryptography.SHA256]::Create()
function Hex([byte[]]$b) { -join ($b | ForEach-Object { $_.ToString('X2') }) }

$zips = Get-ChildItem $final -Filter 'vietype-v*.zip' | Sort-Object {
    [version]($_.BaseName -replace '^vietype-v', '') } -Descending
$lines = @()
foreach ($z in $zips) {
    $zipHash = (Get-FileHash $z.FullName -Algorithm SHA256).Hash
    $archive = [IO.Compression.ZipFile]::OpenRead($z.FullName)
    try {
        $entry = $archive.Entries | Where-Object { $_.Name -eq 'vietype.exe' } | Select-Object -First 1
        if (-not $entry) { throw "$($z.Name) has no vietype.exe" }
        $stream = $entry.Open()
        try { $exeHash = Hex $sha.ComputeHash($stream) } finally { $stream.Dispose() }
    } finally { $archive.Dispose() }
    $lines += "$zipHash  $($z.Name)"
    $lines += "$exeHash  $($z.BaseName)/vietype.exe"
}
$out = Join-Path $final 'SHA256SUMS.txt'
[IO.File]::WriteAllLines($out, $lines)
"wrote $out, $($zips.Count) releases"
""
$newest = $zips[0]
"$($newest.BaseName -replace '^vietype-', ''), built $($newest.LastWriteTime.ToString('yyyy-MM-dd')):"
""
"- ``vietype.exe`` SHA-256 ``$(($lines[1] -split '  ')[0])``"
"- ``$($newest.Name)`` SHA-256 ``$(($lines[0] -split '  ')[0])``"
