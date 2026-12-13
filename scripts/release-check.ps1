# Checks that a build may become a release (roadmap U2 and U3). It refuses when any check
# fails, and with -Make it then writes the zip and the hashes.
#
#   scripts\release-check.ps1 -Version 0.5.0 -Build   builds build\vietype.exe and checks it
#   scripts\release-check.ps1 -Version 0.5.0          checks the build that is there
#   scripts\release-check.ps1 -Version 0.5.0 -Make    checks, then final\vietype-v0.5.0.zip
#   -AcceptGates   the eval numbers changed on purpose: write them to eval\gates.txt. Say why
#                  in the commit of eval\gates.txt, before the release.
#
# csc.exe of .NET Framework 4.8 does not build the same bytes twice, so the live tests must run
# on the build that the release ships: build with -Build, run tests\live.ps1, then -Make.
#
# The checks, in order:
#   1. git has no uncommitted change.
#   2. src\TrayApp.cs carries the version in both places.
#   3. build\vietype.exe is newer than every file under src\ and assets\ and build.cmd.
#   4. test.cmd deep ends with "0 failed".
#   5. The eval numbers (M1 tuning half, public text, the 157 lines, the traps) match
#      eval\gates.txt line for line.
#   6. tests\live.ps1 ran capture, tray, real, real -Parts notepad,layouts, hookloss, crash
#      and update on this exact vietype.exe (same SHA-256), each with exit 0, "all passed" and no
#      FAIL line.
#   7. eval\m1\scores.tsv has the M1 score row of this version (README, "Where things are").
# VirusTotal (U3) stays a step by hand after the zip: look up the hash, upload if unknown.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [switch]$Build, [switch]$Make, [switch]$AcceptGates)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
Set-Location $repo
$out = "$repo\scratch\release-check"
New-Item -ItemType Directory -Force $out | Out-Null
$failed = 0
function Ok([string]$what) { "ok   $what" }
function Bad([string]$what) { "FAIL $what"; $script:failed++ }

# 1
$dirty = @(git status --porcelain)
if ($dirty.Count -eq 0) { Ok 'git: no uncommitted change' } else { Bad "git: $($dirty.Count) uncommitted change(s)"; $dirty | Select-Object -First 10 | ForEach-Object { "     $_" } }

# 2
$cargo = Get-Content rust\Cargo.toml -Raw
$tray = Get-Content rust\src\tray_app.rs -Raw
if ($cargo.Contains("version = ""$Version""") -and ($tray.Contains('pub const VERSION: &str = env!("CARGO_PKG_VERSION");') -or $tray.Contains("pub const VERSION: &str = ""$Version"";"))) { Ok "version $Version in rust\Cargo.toml and rust\src\tray_app.rs" }
else { Bad "rust\Cargo.toml or rust\src\tray_app.rs does not carry version $Version" }

# 3
if ($Build) {
    $ErrorActionPreference = 'Continue'
    $made = & cmd /c ".\build.cmd" 2>&1
    $ErrorActionPreference = 'Stop'
    if ($LASTEXITCODE) { Bad 'build.cmd failed'; $made | Select-Object -Last 8; exit 1 }
}
if (-not (Test-Path build\vietype.exe)) { Bad 'no build\vietype.exe: run with -Build'; exit 1 }
$exe = Get-Item build\vietype.exe
$newest = @(Get-ChildItem rust\src, assets -File -Recurse) + @(Get-Item rust\Cargo.toml, rust\build.rs, rust\app.manifest, build.cmd) | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$hash = (Get-FileHash $exe.FullName -Algorithm SHA256).Hash
if ($exe.LastWriteTime -gt $newest.LastWriteTime) { Ok "build\vietype.exe, $($exe.Length) bytes, SHA-256 $hash, newer than the source" }
else { Bad "build\vietype.exe is older than $($newest.Name): run with -Build" }

# 4
$ErrorActionPreference = 'Continue'
$tests = & cmd /c ".\test.cmd" 2>&1
$testExit = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
$tests | Out-File "$out\test-$Version.txt" -Encoding utf8
$last = ($tests | Where-Object { $_ -match '^test result: ok\.' } | Select-Object -Last 1)
if ($testExit -eq 0 -and $last) { Ok "test.cmd: $last" } else { Bad "test.cmd failed (see scratch\release-check\test-$Version.txt)" }

# 5
$gates = @()
$ErrorActionPreference = 'Continue'
foreach ($g in @('run-mixed', 'run-public-text', 'run-eval', 'run-tune --show')) {
    $name = $g -replace ' .*', ''
    if ($name -eq 'run-tune') { $text = & cmd /c ".\eval\run-tune.cmd" --show 2>&1 } else { $text = & cmd /c ".\eval\$name.cmd" 2>&1 }
    $text | Out-File "$out\$name-$Version.txt" -Encoding utf8
    $pick = switch ($name) {
        'run-mixed' { $text | Where-Object { $_ -match '^(vi|vi\+en|en|en\+vi|all)\s+\d' } }
        'run-public-text' { $text | Where-Object { $_ -match 'first four groups together|^\s+comments: ' } }
        'run-eval' { $text | Where-Object { $_ -match "^(157 sentences|trap: )|^P, the app's Composer" } }
        'run-tune' { $text | Where-Object { $_ -match '^\s+insVi ' } }
    }
    $gates += @($pick | ForEach-Object { "$name | " + ($_ -replace '\s+', ' ').Trim() })
}
$ErrorActionPreference = 'Stop'
$gates | Out-File "$out\gates-$Version.txt" -Encoding utf8
$expected = @()
if (Test-Path eval\gates.txt) { $expected = @(Get-Content eval\gates.txt | Where-Object { $_ -and -not $_.StartsWith('#') }) }
$diff = @(Compare-Object $expected $gates)
if ($gates.Count -lt 15) { Bad "eval: only $($gates.Count) number lines found; an eval script failed (see scratch\release-check)" }
elseif ($diff.Count -eq 0) { Ok "eval: $($gates.Count) number lines match eval\gates.txt" }
elseif ($AcceptGates) {
    @('# The eval numbers of the current build, written by scripts\release-check.ps1 -AcceptGates.',
      '# A change here needs a reason in the commit that makes it.') + $gates | Out-File eval\gates.txt -Encoding utf8
    Bad "eval: numbers changed and were written to eval\gates.txt; commit it with the reason, then run again"
}
else {
    Bad 'eval: numbers differ from eval\gates.txt (<= expected, => this build)'
    $diff | ForEach-Object { "     $($_.SideIndicator) $($_.InputObject)" }
}

# 6
$runs = @{}
foreach ($f in Get-ChildItem scratch\live-tests -Filter *.txt -ErrorAction SilentlyContinue) {
    $t = @(Get-Content $f.FullName -Encoding UTF8)
    if ($t.Count -lt 3 -or $t[0].TrimStart([char]0xFEFF) -ne "exe sha256: $hash") { continue }
    $kind = ($t[1] -replace '^test: ', '').Trim()
    $good = ($t[2] -eq 'exit: 0') -and ($t -contains 'all passed') -and -not ($t | Where-Object { $_ -match '^FAIL' })
    if (-not $runs.ContainsKey($kind) -or $good) { $runs[$kind] = @{ good = $good; file = $f.Name } }
}
foreach ($kind in @('capture', 'tray', 'real', 'real notepad,layouts', 'hookloss', 'crash', 'update')) {
    if (-not $runs.ContainsKey($kind)) { Bad "live: no run of '$kind' on this build (tests\live.ps1)" }
    elseif ($runs[$kind].good) { Ok "live: $kind passed ($($runs[$kind].file))" }
    else { Bad "live: $kind did not pass ($($runs[$kind].file))" }
}

# 7
$row = Get-Content eval\m1\scores.tsv | Where-Object { ($_ -split "`t")[1] -eq "v$Version" }
if ($row) { Ok "M1 score row: $((($row -split "`t")[7])) wrong words for v$Version" }
else { Bad "M1 score row: none for v$Version in eval\m1\scores.tsv (README, ""Where things are"")" }

if ($failed) { "$failed check(s) failed. No release."; exit 1 }
'all checks passed'
if (-not $Make) { exit 0 }

$zip = "$repo\final\vietype-v$Version.zip"
if (Test-Path $zip) { "FAIL $zip exists already. No release."; exit 1 }
New-Item -ItemType Directory -Force "$repo\final" | Out-Null
$stage = Join-Path $out "zip-$Version"
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item build\vietype.exe, docs\huong-dan.txt $stage
# An antivirus scan of the new copy can hold the file for a moment, so try up to five times.
for ($try = 1; ; $try++) {
    try { Compress-Archive -Path "$stage\vietype.exe", "$stage\huong-dan.txt" -DestinationPath $zip -ErrorAction Stop; break }
    catch {
        if (Test-Path $zip) { Remove-Item -Force $zip }
        if ($try -ge 5) { "FAIL could not write the zip: $($_.Exception.Message)"; exit 1 }
        Start-Sleep -Seconds 3
    }
}
"wrote final\vietype-v$Version.zip, $((Get-Item $zip).Length) bytes"
& "$PSScriptRoot\release-hashes.ps1"
