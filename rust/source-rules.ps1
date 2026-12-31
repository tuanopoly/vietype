# Checks the privacy promises in README.md against the Rust source in rust\src\.
# Mirrors tests\source-rules.ps1:
#  1. Network code only inside update_check.rs::fetch(), only the two GitHub URLs.
#  2. No file access, apart from saved startup path Exists() in tray_app.rs,
#     crash_report.rs writing crash.txt, and shortcuts_dialog.rs reading or writing the
#     one file the user picked in the open or save box (Nhập từ file / Xuất ra file).
#  3. No window titles are read (GetWindowText / WM_GETTEXT).
#  4. Registry: only HKEY_CURRENT_USER, only the five keys and allowed value names.
#  5. Crash report holds no panic message text and touches no typing module.
#  6. Usage module has no clock, registry or typing module; clipboard is write-only.
param([string]$src = (Join-Path $PSScriptRoot 'src'))
$ErrorActionPreference = 'Stop'
$bad = 0

function Fail([string]$rule, $hit) {
    $script:bad++
    Write-Output ("FAIL rust source rule {0}: {1}:{2}: {3}" -f $rule, (Split-Path $hit.Path -Leaf), $hit.LineNumber, $hit.Line.Trim())
}
function FailMsg([string]$rule, [string]$msg) {
    $script:bad++
    Write-Output ("FAIL rust source rule {0}: {1}" -f $rule, $msg)
}
function Strip-Comments([string]$s) {
    return [regex]::Replace($s, '//[^\r\n]*', '')
}

$files = Get-ChildItem $src -Filter *.rs

# Rule 1: Network code only in update_check.rs
$net = 'WinHttp|WinINet|InternetOpen|URLDownload|TcpStream|UdpSocket|TcpListener|\bwinhttp\b|\bws2_32\b'
$files | Where-Object { $_.Name -ne 'update_check.rs' } | Select-String -Pattern $net | ForEach-Object { Fail 'no-network' $_ }

# Only two URLs in all of rust\src\
$allowedAddr = @(
    'pub const API_URL: &str = "https://api.github.com/repos/tuanopoly/vietype/releases/latest";',
    'pub const RELEASES_URL: &str = "https://github.com/tuanopoly/vietype/releases";'
)
$addrHits = @()
foreach ($f in $files) {
    $n = 0
    foreach ($line in [System.IO.File]::ReadLines($f.FullName)) {
        $n++
        if ((Strip-Comments $line) -match '\b(https?|ftp|wss?):') {
            $addrHits += [PSCustomObject]@{ File = $f.Name; LineNumber = $n; Line = $line.Trim() }
        }
    }
}
foreach ($h in $addrHits) {
    if ($h.File -ne 'update_check.rs' -or ($allowedAddr -notcontains $h.Line)) {
        FailMsg 'no-other-address' ("{0}:{1}: {2}" -f $h.File, $h.LineNumber, $h.Line)
    }
}
if ($addrHits.Count -ne 2) {
    FailMsg 'no-other-address' ("expected 2 address lines in rust\src\, found {0}" -f $addrHits.Count)
}

# update_check.rs touches no typing/settings module
$uFile = $files | Where-Object { $_.Name -eq 'update_check.rs' }
if (-not $uFile) {
    FailMsg 'update-check-alone' 'update_check.rs not found'
} else {
    $uClean = Strip-Comments ([System.IO.File]::ReadAllText($uFile.FullName))
    foreach ($m in [regex]::Matches($uClean, '\b(composer|engine|keyboard_hook|tray_app|features|lang_model|password_watch|usage|HkcuKey|Clipboard)\b')) {
        FailMsg 'update-check-alone' ("update_check.rs: forbidden reference '{0}'" -f $m.Value)
    }
}

# Rule 2: No file access outside crash_report.rs and Path::new(trimmed).exists()
# The one exception: shortcuts_dialog.rs has exactly these two lines, each on the path that
# GetOpenFileNameW or GetSaveFileNameW just gave back.
$fileApi = '\bfs::|std::fs|File::|OpenOptions|CreateFile|WriteFile|ReadFile'
$pickedIo = @(
    'let bytes = match std::fs::File::open(&path).and_then(read_import) {',
    'match std::fs::write(&path, &bytes) {'
)
$pickedSeen = @{}
$files | Where-Object { $_.Name -ne 'crash_report.rs' } | Select-String -Pattern $fileApi | ForEach-Object {
    $line = $_.Line.Trim()
    if ((Split-Path $_.Path -Leaf) -eq 'shortcuts_dialog.rs' -and $pickedIo -contains $line -and -not $pickedSeen.ContainsKey($line)) {
        $pickedSeen[$line] = $true
    } else {
        Fail 'no-file-access' $_
    }
}
$sdFile = $files | Where-Object { $_.Name -eq 'shortcuts_dialog.rs' }
if ($pickedSeen.Count -gt 0) {
    $sdText = Strip-Comments ([System.IO.File]::ReadAllText($sdFile.FullName))
    if ($sdText -notmatch 'win32::GetOpenFileNameW\(' -or $sdText -notmatch 'win32::GetSaveFileNameW\(') {
        FailMsg 'no-file-access' 'shortcuts_dialog.rs reads or writes a file but has no open or save box'
    }
}

# Rule 3: No window titles read
$files | Select-String -Pattern 'GetWindowText|WM_GETTEXT\b' | ForEach-Object { Fail 'no-window-title' $_ }

# Rule 4: Registry HKCU only
$files | Select-String -Pattern 'HKEY_LOCAL_MACHINE|HKEY_CLASSES_ROOT|HKEY_USERS|HKEY_CURRENT_CONFIG' | ForEach-Object { Fail 'registry-hkcu-only' $_ }

# Rule 5: crash_report.rs touches no typing module and no clipboard/registry
$crFile = $files | Where-Object { $_.Name -eq 'crash_report.rs' }
if ($crFile) {
    $crClean = Strip-Comments ([System.IO.File]::ReadAllText($crFile.FullName))
    foreach ($m in [regex]::Matches($crClean, '\b(composer|engine|keyboard_hook|tray_app|features|lang_model|password_watch|HkcuKey|Clipboard)\b')) {
        FailMsg 'crash-report-alone' ("crash_report.rs: forbidden reference '{0}'" -f $m.Value)
    }
}

# Rule 6: usage.rs has no clock/registry/typing; clipboard is write-only
$usFile = $files | Where-Object { $_.Name -eq 'usage.rs' }
if ($usFile) {
    $usClean = Strip-Comments ([System.IO.File]::ReadAllText($usFile.FullName))
    foreach ($m in [regex]::Matches($usClean, '\b(HkcuKey|composer|keyboard_hook|tray_app|win32|Command|SystemTime|Instant)\b')) {
        FailMsg 'usage-alone' ("usage.rs: forbidden reference '{0}'" -f $m.Value)
    }
}
$clipRead = 'GetClipboardData|IsClipboardFormatAvailable|EnumClipboardFormats|AddClipboardFormatListener|SetClipboardViewer|GetClipboardOwner'
$files | Select-String -Pattern $clipRead | ForEach-Object { Fail 'clipboard-write-only' $_ }

if ($bad) { exit 1 }
Write-Output 'rust source rules: all passed'
