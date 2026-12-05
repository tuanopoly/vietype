# Checks the M1 locked-set rules against eval\, scripts\ and eval\m1\.
# test.cmd runs this right after tests\source-rules.ps1.
#  1. deny-word: no .cs/.py/.cmd/.ps1 file under eval\ or scripts\ holds "locked"
#     in any case outside the five allowed files.
#  2. tatoeba-needs-split: any such file outside that list that holds "tatoeba"
#     in any case must also hold "m1_split".
#  3. manifest: SHA-256 of eval\m1\tuning.tsv and eval\m1\locked.tsv.gz match MANIFEST.txt.
#  4. one-score-per-version: eval\m1\scores.tsv has no two rows for one version
#     where the second has an empty note.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$bad = 0

function FailHit([string]$rule, $hit) {
    $script:bad++
    Write-Output ("FAIL locked rule {0}: {1}:{2}: {3}" -f $rule, (Split-Path $hit.Path -Leaf), $hit.LineNumber, $hit.Line.Trim())
}

function FailMsg([string]$rule, [string]$file, [int]$line, [string]$msg) {
    $script:bad++
    Write-Output ("FAIL locked rule {0}: {1}:{2}: {3}" -f $rule, $file, $line, $msg)
}

function Get-Sha256Hex([string]$path) {
    $sha = New-Object System.Security.Cryptography.SHA256CryptoServiceProvider
    $fs = [System.IO.File]::OpenRead($path)
    try {
        $bytes = $sha.ComputeHash($fs)
        return ([System.BitConverter]::ToString($bytes).Replace('-', '').ToLowerInvariant())
    } finally {
        $fs.Dispose()
        $sha.Dispose()
    }
}

$allowed = @(
    'eval\Locked.cs',
    'eval\run-locked.cmd',
    'eval\MixedSet.cs',
    'eval\m1_split.py',
    'eval\m1_build.py'
)
$exts = @('.cs', '.py', '.cmd', '.ps1')

$dirs = @(
    (Join-Path $root 'eval'),
    (Join-Path $root 'scripts')
) | Where-Object { Test-Path $_ }

$files = @()
foreach ($d in $dirs) {
    $files += Get-ChildItem -Path $d -Recurse -File | Where-Object { $exts -contains $_.Extension.ToLowerInvariant() }
}

foreach ($f in $files) {
    $rel = $f.FullName.Substring($root.Length + 1)
    if ($allowed -contains $rel) { continue }

    Select-String -Path $f.FullName -Pattern 'locked' | ForEach-Object { FailHit 'deny-word' $_ }

    $tatoebaHits = @(Select-String -Path $f.FullName -Pattern 'tatoeba' | Where-Object { $null -ne $_ })
    if ($tatoebaHits.Count -gt 0) {
        $hasSplit = [bool](Select-String -Path $f.FullName -Pattern 'm1_split' -Quiet)
        if (-not $hasSplit) {
            foreach ($h in $tatoebaHits) {
                FailHit 'tatoeba-needs-split' $h
            }
        }
    }
}

$m1Dir = Join-Path $root 'eval\m1'
$manifestPath = Join-Path $m1Dir 'MANIFEST.txt'
if (-not (Test-Path $manifestPath)) {
    FailMsg 'manifest' 'MANIFEST.txt' 0 'file is missing'
} else {
    $manifestLines = [System.IO.File]::ReadAllLines($manifestPath, [System.Text.Encoding]::UTF8)
    $inOutputs = $false
    $expected = @{}
    for ($i = 0; $i -lt $manifestLines.Length; $i++) {
        $line = $manifestLines[$i].Trim()
        if ($line -eq 'outputs:') {
            $inOutputs = $true
            continue
        }
        if ($inOutputs) {
            if ($line -eq '') { break }
            $parts = $line -split "`t"
            if ($parts.Length -ge 3) {
                $expected[$parts[0]] = @{ Hash = $parts[2].ToLowerInvariant(); Line = $i + 1 }
            }
        }
    }
    foreach ($name in @('tuning.tsv', 'locked.tsv.gz')) {
        if (-not $expected.ContainsKey($name)) {
            FailMsg 'manifest' 'MANIFEST.txt' 0 ("missing outputs entry for {0}" -f $name)
            continue
        }
        $entry = $expected[$name]
        $target = Join-Path $m1Dir $name
        if (-not (Test-Path $target)) {
            FailMsg 'manifest' 'MANIFEST.txt' $entry.Line ("{0} is missing" -f $name)
            continue
        }
        $actual = Get-Sha256Hex $target
        if ($actual -ne $entry.Hash) {
            FailMsg 'manifest' 'MANIFEST.txt' $entry.Line ("{0} SHA-256 mismatch (expected {1}, got {2})" -f $name, $entry.Hash, $actual)
        }
    }
}

$scoresPath = Join-Path $m1Dir 'scores.tsv'
if (-not (Test-Path $scoresPath)) {
    FailMsg 'one-score-per-version' 'scores.tsv' 0 'file is missing'
} else {
    $scoreLines = [System.IO.File]::ReadAllLines($scoresPath, [System.Text.Encoding]::UTF8)
    $seen = @{}
    for ($i = 1; $i -lt $scoreLines.Length; $i++) {
        $line = $scoreLines[$i]
        if ([string]::IsNullOrWhiteSpace($line)) { continue }
        $cols = $line -split "`t"
        if ($cols.Length -lt 2) { continue }
        $ver = $cols[1]
        $note = if ($cols.Length -ge 16) { $cols[15].Trim() } else { '' }
        if ($seen.ContainsKey($ver)) {
            if ($note -eq '') {
                FailMsg 'one-score-per-version' 'scores.tsv' ($i + 1) ("duplicate version '{0}' has an empty note" -f $ver)
            }
        } else {
            $seen[$ver] = $i + 1
        }
    }
}

if ($bad) { exit 1 }
Write-Output 'locked rules: all passed'
