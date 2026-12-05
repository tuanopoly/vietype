# Checks the privacy promises in README.md against the source in src\. test.cmd runs it
# before the unit tests. Each rule prints the file and line that breaks it.
#  1. Network code: only UpdateCheck.Fetch(), which runs in the child process
#     "vietype.exe --check-update" (checked before Crash.Install in Program.Main). Its body
#     is pinned by SHA-256 hash, the two GitHub URLs are the only addresses in src\,
#     UpdateCheck.cs touches no typing or settings class, and Process.Start is pinned to its
#     three calls.
#  2. No file access, apart from one File.Exists on the saved start-up path and the two
#     calls in CrashReport.cs that write the crash report.
#  3. No window titles are read.
#  4. The registry: only HKCU, only the five keys below, only the fifteen value names below,
#     and only the three variable-name writes (Apps, Shortcuts, Usage).
#  5. The crash report holds no text of an error and nothing from the rest of the app: what
#     goes to disk is the result of CrashReport.Build and nothing else, Build takes no text
#     but the version, and CrashReport.cs reads none of the properties of an error that can
#     quote a value (decision D2). No other file shows or keeps the text of an error either.
#  6. Hook callbacks (OnKey, OnMouse) keep their normal path and report at most one error.
#  7. Usage.cs has no clock, registry or typing class, and the clipboard is write-only.
# When a promise changes on purpose (decision D3 allows an update check), change the rule here
# and the promise in README.md, docs\huong-dan.txt and the About box in the same commit.
# -src: another source folder, for a check of the rules themselves on a changed copy.
param([string]$src = (Join-Path (Split-Path $PSScriptRoot) 'src'))
$ErrorActionPreference = 'Stop'
$bad = 0
function Fail([string]$rule, $hit) {
    $script:bad++
    Write-Output ("FAIL source rule {0}: {1}:{2}: {3}" -f $rule, (Split-Path $hit.Path -Leaf), $hit.LineNumber, $hit.Line.Trim())
}
function FailMsg([string]$rule, [string]$msg) {
    $script:bad++
    Write-Output ("FAIL source rule {0}: {1}" -f $rule, $msg)
}
function Extract-Method([string]$text, [string]$sig) {
    $idx = $text.IndexOf($sig)
    if ($idx -lt 0) { return $null }
    $open = $text.IndexOf('{', $idx)
    if ($open -lt 0) { return $null }
    $depth = 0
    for ($i = $open; $i -lt $text.Length; $i++) {
        if ($text[$i] -eq '{') { $depth++ }
        elseif ($text[$i] -eq '}') {
            $depth--
            if ($depth -eq 0) { return $text.Substring($open, $i - $open + 1) }
        }
    }
    return $null
}
function Strip-Comments([string]$s) {
    return [regex]::Replace($s, '//[^\r\n]*', '')
}
function Strip-CatchBlocks([string]$body) {
    $res = New-Object System.Text.StringBuilder
    $i = 0
    while ($i -lt $body.Length) {
        $m = [regex]::Match($body.Substring($i), '\bcatch\b[^{]*\{')
        if (-not $m.Success) { [void]$res.Append($body.Substring($i)); break }
        [void]$res.Append($body.Substring($i, $m.Index))
        $pos = $i + $m.Index + $m.Length - 1
        $depth = 0
        for ($j = $pos; $j -lt $body.Length; $j++) {
            if ($body[$j] -eq '{') { $depth++ }
            elseif ($body[$j] -eq '}') {
                $depth--
                if ($depth -eq 0) { $i = $j + 1; break }
            }
        }
    }
    return $res.ToString()
}

$files = Get-ChildItem $src -Filter *.cs

# Rule 1. Network code only inside UpdateCheck.Fetch(), pinned by SHA-256 hash.
$net = 'System\.Net|\bSocket\b|WebClient|HttpClient|WebRequest|HttpWebRe|WebSocket|ServicePointManager|NetworkCredential|\bDns\.|TcpClient|UdpClient|WinHttp|WinINet|InternetOpen|URLDownload'
$files | Where-Object { $_.Name -ne 'UpdateCheck.cs' } | Select-String -Pattern $net | ForEach-Object { Fail 'no-network' $_ }

$apiConst = 'public const string ApiUrl = "https://api.github.com/repos/tuanopoly/vietype/releases/latest";'
$relConst = 'public const string ReleasesUrl = "https://github.com/tuanopoly/vietype/releases";'
$agentConst = 'public const string Agent = "vietype";'
$expectedFetchHash = 'd7954addfd6febb3602033c0647b610358aedbdb92abef5885d699a16ceaf651'

$updateFile = $files | Where-Object { $_.Name -eq 'UpdateCheck.cs' }
if (-not $updateFile) {
    FailMsg 'update-request-pinned' 'UpdateCheck.cs not found'
} else {
    $uText = [System.IO.File]::ReadAllText($updateFile.FullName)
    $uLines = [System.IO.File]::ReadAllLines($updateFile.FullName)
    $fetchBody = Extract-Method $uText 'static int Fetch()'
    if (-not $fetchBody) {
        FailMsg 'update-request-pinned' 'UpdateCheck.cs: static int Fetch() not found'
    } else {
        # No network match anywhere in UpdateCheck.cs outside Fetch(), comments removed.
        $idx = $uText.IndexOf('static int Fetch()')
        $open = $uText.IndexOf('{', $idx)
        $outside = $uText.Substring(0, $open) + $uText.Substring($open + $fetchBody.Length)
        if ((Strip-Comments $outside) -match $net) {
            FailMsg 'no-network' 'UpdateCheck.cs: network token outside static int Fetch()'
        }
        $norm = [regex]::Replace((Strip-Comments $fetchBody), '\s+', '')
        $sha = [System.Security.Cryptography.SHA256]::Create().ComputeHash([System.Text.Encoding]::UTF8.GetBytes($norm))
        $hex = ($sha | ForEach-Object { $_.ToString('x2') }) -join ''
        if ($hex -ne $expectedFetchHash) {
            FailMsg 'update-request-pinned' ("UpdateCheck.cs: Fetch() SHA-256 is {0} ({1} chars), expected {2}" -f $hex, $norm.Length, $expectedFetchHash)
        }
    }
    foreach ($c in @($apiConst, $relConst, $agentConst)) {
        $n = @($uLines | Where-Object { $_.Trim() -eq $c }).Count
        if ($n -ne 1) {
            FailMsg 'update-request-pinned' ("UpdateCheck.cs: expected constant once, found {0} times: {1}" -f $n, $c)
        }
    }

    # update-check-alone
    $uClean = Strip-Comments $uText
    $uForbidden = '\b(Composer|Engine|KeyboardHook|TrayApp|Features|LangModel|PasswordWatch|Program|Usage|Registry|Native|Clipboard|GetString|Encoding)\b'
    foreach ($m in [regex]::Matches($uClean, $uForbidden)) {
        FailMsg 'update-check-alone' ("UpdateCheck.cs: forbidden reference '{0}'" -f $m.Value)
    }
    if (-not $uClean.Contains('public static int Child()')) {
        FailMsg 'update-check-alone' 'UpdateCheck.cs: missing public static int Child()'
    }
    if (-not $uClean.Contains('public static int ParseTag(byte[] body, int length)')) {
        FailMsg 'update-check-alone' 'UpdateCheck.cs: missing public static int ParseTag(byte[] body, int length)'
    }
}

# no-other-address: only ApiUrl and ReleasesUrl in all of src\, comments removed.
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
$allowedAddr = @($apiConst, $relConst)
foreach ($h in $addrHits) {
    if ($h.File -ne 'UpdateCheck.cs' -or ($allowedAddr -notcontains $h.Line)) {
        FailMsg 'no-other-address' ("{0}:{1}: {2}" -f $h.File, $h.LineNumber, $h.Line)
    }
}
if ($addrHits.Count -ne 2) {
    FailMsg 'no-other-address' ("expected 2 address lines in src\, found {0}" -f $addrHits.Count)
}

# update-child-first: UpdateCheck.Child( once in TrayApp.Main before Crash.Install(; \bFetch\( twice in UpdateCheck.cs.
$childHits = @()
$fetchHits = @()
foreach ($f in $files) {
    $clean = Strip-Comments ([System.IO.File]::ReadAllText($f.FullName))
    foreach ($m in [regex]::Matches($clean, 'UpdateCheck\.Child\(')) { $childHits += $f.Name }
    foreach ($m in [regex]::Matches($clean, '\bFetch\(')) { $fetchHits += $f.Name }
}
if ($childHits.Count -ne 1 -or $childHits[0] -ne 'TrayApp.cs') {
    FailMsg 'update-child-first' ("expected UpdateCheck.Child( once in TrayApp.cs, found {0} ({1})" -f $childHits.Count, ($childHits -join ', '))
}
$trayFile = $files | Where-Object { $_.Name -eq 'TrayApp.cs' }
if ($trayFile) {
    $mainBody = Extract-Method ([System.IO.File]::ReadAllText($trayFile.FullName)) 'static void Main('
    if (-not $mainBody) {
        FailMsg 'update-child-first' 'TrayApp.cs: static void Main( not found'
    } else {
        $mClean = Strip-Comments $mainBody
        $ci = $mClean.IndexOf('UpdateCheck.Child(')
        $ki = $mClean.IndexOf('Crash.Install(')
        if ($ci -lt 0 -or $ki -lt 0 -or $ci -ge $ki) {
            FailMsg 'update-child-first' 'TrayApp.cs: UpdateCheck.Child( must appear in Main before Crash.Install('
        }
    }
}
if ($fetchHits.Count -ne 2 -or (@($fetchHits | Where-Object { $_ -ne 'UpdateCheck.cs' }).Count -gt 0)) {
    FailMsg 'update-child-first' ("expected \bFetch\( twice in UpdateCheck.cs, found {0} ({1})" -f $fetchHits.Count, ($fetchHits -join ', '))
} elseif ($updateFile) {
    $childBody = Extract-Method ([System.IO.File]::ReadAllText($updateFile.FullName)) 'public static int Child()'
    if (-not $childBody -or @([regex]::Matches((Strip-Comments $childBody), '\bFetch\(')).Count -ne 1) {
        FailMsg 'update-child-first' 'UpdateCheck.cs: Fetch() must be called once inside Child()'
    }
}

# process-start: exactly three pinned Process.Start( lines in src\.
$allowedStarts = @(
    'Process.Start(new ProcessStartInfo(TrayApp.GetExecutablePath()) { UseShellExecute = false })',
    'Process.Start(new ProcessStartInfo(ownExePath, UpdateCheck.ChildSwitch) { UseShellExecute = false, CreateNoWindow = true })',
    'Process.Start(new ProcessStartInfo(UpdateCheck.ReleasesUrl) { UseShellExecute = true })'
)
$startHits = @()
foreach ($f in $files) {
    $n = 0
    foreach ($line in [System.IO.File]::ReadLines($f.FullName)) {
        $n++
        $code = Strip-Comments $line
        if ($code.Contains('Process.Start(')) {
            $startHits += [PSCustomObject]@{ File = $f.Name; LineNumber = $n; Code = $code.Trim() }
        }
    }
}
$seenStarts = @{}
foreach ($h in $startHits) {
    $matched = $null
    foreach ($a in $allowedStarts) {
        if ($h.Code.Contains($a)) { $matched = $a; break }
    }
    if (-not $matched) {
        FailMsg 'process-start' ("{0}:{1}: {2}" -f $h.File, $h.LineNumber, $h.Code)
    } else {
        $seenStarts[$matched] = ($seenStarts[$matched] + 1)
    }
}
if ($startHits.Count -ne 3 -or $seenStarts.Count -ne 3) {
    FailMsg 'process-start' ("expected 3 pinned Process.Start( lines, found {0} ({1} distinct)" -f $startHits.Count, $seenStarts.Count)
}

$fileApi = '\bFile\.|\bDirectory\.|FileStream|StreamWriter|StreamReader|FileInfo|DirectoryInfo|CreateFile|WriteFile|ReadFile|OpenFile'
$allowedFile = 'File\.Exists\(savedStart'
$report = 'CrashReport.cs'
$files | Where-Object { $_.Name -ne $report } | Select-String -Pattern $fileApi |
    Where-Object { $_.Line -notmatch $allowedFile } | ForEach-Object { Fail 'no-file-access' $_ }
# CrashReport.cs: these two lines, each once, and no other file call.
$writes = @('Directory.CreateDirectory(Folder);',
            'File.WriteAllText(FilePath, Build(error, place, ends, version, ranMs), Encoding.ASCII);')
$reportFile = $files | Where-Object { $_.Name -eq $report }
if ($reportFile) {
    $hits = @($reportFile | Select-String -Pattern $fileApi)
    $hits | Where-Object { $writes -notcontains $_.Line.Trim() } | ForEach-Object { Fail 'no-file-access' $_ }
    foreach ($w in $writes) {
        $n = @($hits | Where-Object { $_.Line.Trim() -eq $w }).Count
        if ($n -ne 1) {
            $script:bad++
            Write-Output ("FAIL source rule no-file-access: {0}: expected this line once, found it {1} times: {2}" -f $report, $n, $w)
        }
    }

    # Rule 5. Properties and calls that give text which can quote a value, a path or a name
    # from outside the app's own code.
    $text = '\.Message\b|\.Data\b|\.StackTrace\b|\.Source\b|\.HelpLink\b|\.TargetSite\b|(?<!\bsb)\.ToString\(\)|' +
        'FileName|ParamName|ObjectName|ActualValue|GetFileLineNumber|GetParameters|' +
        'Environment\.(UserName|MachineName|UserDomainName|CommandLine|CurrentDirectory|GetCommandLineArgs|GetEnvironmentVariable)|' +
        'string\.Format|\$"|Clipboard|Registry'
    $reportFile | Select-String -Pattern $text | Where-Object { $_.Line -notmatch '^\s*//' } |
        ForEach-Object { Fail 'crash-report-no-text' $_ }
    $reportFile | Select-String -Pattern 'new StackTrace\((?!e, false\))' | ForEach-Object { Fail 'crash-report-no-text' $_ }
    # Nothing from the classes that hold or see the typed word.
    $reportFile | Select-String -Pattern '\b(Composer|Engine|KeyboardHook|TrayApp|Features|LangModel|PasswordWatch|Program)\b' |
        Where-Object { $_.Line -notmatch '^\s*//' } | ForEach-Object { Fail 'crash-report-alone' $_ }
    # Build and Save take an error, three numbers or flags, and the version. No other text.
    $sig = '(Exception error, int place, bool ends, string version, long ranMs)'
    $reportFile | Select-String -Pattern 'static string (Save|Build)\(' |
        Where-Object { -not $_.Line.Contains($sig) } | ForEach-Object { Fail 'crash-report-no-text' $_ }
}
# The version is the only text a caller passes, and it is the constant.
$files | Where-Object { $_.Name -ne $report } | Select-String -Pattern 'CrashReport\.(Save|Build)\(' |
    Where-Object { $_.Line -notmatch 'CrashReport\.Save\([^;]*, Program\.Version, [^;]*\);' } |
    ForEach-Object { Fail 'crash-report-no-text' $_ }
# No other file shows the text of an error, apart from the one line about the start-up
# setting (TrayApp.SetStartup), which shows it and keeps nothing.
$allowedMessage = ': " \+ ex\.Message, "vietype", Native\.MB_OK\);'
$files | Where-Object { $_.Name -ne $report } |
    Select-String -CaseSensitive -Pattern '\.Message\b|\b(ex|e|err|error|exception)\.(StackTrace\b|ToString\(|Data\b)' |
    Where-Object { $_.Line -notmatch $allowedMessage } | ForEach-Object { Fail 'no-error-text' $_ }
$shown = @($files | Select-String -Pattern $allowedMessage)
if ($shown.Count -gt 1) { $shown | ForEach-Object { Fail 'no-error-text' $_ } }

$files | Select-String -Pattern 'GetWindowText|WM_GETTEXT\b' | ForEach-Object { Fail 'no-window-title' $_ }

$files | Select-String -Pattern 'Registry\.(LocalMachine|ClassesRoot|Users|CurrentConfig)' |
    ForEach-Object { Fail 'registry-hkcu-only' $_ }
$keys = @('Software\vietype', 'Software\vietype\Apps', 'Software\vietype\Shortcuts',
          'Software\vietype\Usage', 'Software\Microsoft\Windows\CurrentVersion\Run')
$files | Select-String -Pattern 'const string \w+Key = @"([^"]*)"' | Where-Object {
    $keys -notcontains $_.Matches[0].Groups[1].Value } | ForEach-Object { Fail 'registry-keys' $_ }
$names = @('Enabled', 'Method', 'NewStyle', 'AutoRestore', 'FlipKey', 'PerApp', 'ShortcutsEnabled',
           'PasswordCheck', 'AdminNotice', 'vietype',
           'UpdateCheck', 'UpdateNotice', 'UpdateLast', 'UpdateResult', 'UpdateTold')
$files | Select-String -Pattern '\.SetValue\("([^"]*)"' -AllMatches | ForEach-Object {
    $hit = $_
    foreach ($m in $hit.Matches) { if ($names -notcontains $m.Groups[1].Value) { Fail 'registry-value-names' $hit } }
}
# The other writes take their name from a variable: the .exe name under Apps, the shortcut
# under Shortcuts, and the date under Usage. Count them, so that a new one shows up here.
$varWrites = @($files | Select-String -Pattern '\.SetValue\([^"]')
$usageWrite = 'if (row != null) k.SetValue(Usage.Name(today), row, RegistryValueKind.String);'
$usageWriteCount = @($varWrites | Where-Object { $_.Line.Trim() -eq $usageWrite }).Count
if ($varWrites.Count -ne 3 -or $usageWriteCount -ne 1) {
    $script:bad++
    Write-Output ("FAIL source rule registry-value-names: {0} SetValue calls with a name from a variable, expected 3 (Apps, Shortcuts and Usage); usage line found {1} times" -f $varWrites.Count, $usageWriteCount)
    $varWrites | ForEach-Object { Write-Output ("  {0}:{1}: {2}" -f (Split-Path $_.Path -Leaf), $_.LineNumber, $_.Line.Trim()) }
}

# Rule 6. Hook callbacks (OnKey, OnMouse): the normal branch must stay as it is (no extra
# calls), and the error branch only keeps the first error and posts WM_APP_ERROR at most once
# per run, never writing a report inside the hook callback.
$hookFile = $files | Where-Object { $_.Name -eq 'KeyboardHook.cs' }
if ($hookFile) {
    $hookText = [System.IO.File]::ReadAllText($hookFile.FullName)
    $kw = @('if', 'for', 'while', 'switch', 'catch', 'sizeof', 'typeof', 'unchecked', 'checked', 'lock', 'using')
    $hookChecks = @(
        @{ name = 'OnMouse'; sig = 'IntPtr OnMouse('; allow = @('ToInt32', 'Reset', 'CallNextHookEx') },
        @{ name = 'OnKey'; sig = 'IntPtr OnKey('; allow = @('CallNextHookEx', 'ReadIntPtr', 'ReadHookStruct', 'Handle', 'ToInt32', 'IntPtr') }
    )
    foreach ($hc in $hookChecks) {
        $body = Extract-Method $hookText $hc.sig
        if (-not $body) {
            $script:bad++
            Write-Output ("FAIL source rule hook-callback-path: KeyboardHook.cs: method {0} not found" -f $hc.name)
            continue
        }
        $clean = Strip-Comments $body
        if ($clean -match '\bCrashReport\b|\bCrash\.') {
            $script:bad++
            Write-Output ("FAIL source rule hook-callback-path: KeyboardHook.cs: {0} must not call Crash or CrashReport" -f $hc.name)
        }
        $normal = Strip-CatchBlocks $clean
        foreach ($cm in [regex]::Matches($normal, '\b([A-Za-z_]\w*)\s*\(')) {
            $fn = $cm.Groups[1].Value
            if ($kw -contains $fn) { continue }
            if ($hc.allow -notcontains $fn) {
                $script:bad++
                Write-Output ("FAIL source rule hook-callback-path: KeyboardHook.cs: unexpected call '{0}' on normal branch of {1}" -f $fn, $hc.name)
            }
        }
    }
    $noteBody = Extract-Method $hookText 'void NoteHookError('
    if (-not $noteBody) {
        $script:bad++
        Write-Output "FAIL source rule hook-callback-path: KeyboardHook.cs: NoteHookError not found"
    } else {
        $nc = Strip-Comments $noteBody
        if ($nc -match '\bCrashReport\b|\bCrash\.') {
            $script:bad++
            Write-Output "FAIL source rule hook-callback-path: KeyboardHook.cs: NoteHookError must not call Crash or CrashReport"
        }
        if ($nc -notmatch 'if\s*\(\s*hookError\s*!=\s*null\s*\)\s*return\s*;') {
            $script:bad++
            Write-Output "FAIL source rule hook-callback-path: KeyboardHook.cs: NoteHookError must guard against posting twice (if (hookError != null) return;)"
        }
        $posts = @([regex]::Matches($nc, '\bPostMessage\s*\(')).Count
        if ($posts -ne 1) {
            $script:bad++
            Write-Output ("FAIL source rule hook-callback-path: KeyboardHook.cs: expected 1 PostMessage in NoteHookError, found {0}" -f $posts)
        }
        if ((Strip-Comments $hookText) -match '\bhookError\s*=\s*null\b') {
            $script:bad++
            Write-Output "FAIL source rule hook-callback-path: KeyboardHook.cs: hookError must never be cleared back to null"
        }
    }
}

# Rule 7. Usage.cs has no clock, registry or typing class, and the clipboard is write-only.
$usageFile = $files | Where-Object { $_.Name -eq 'Usage.cs' }
if (-not $usageFile) {
    FailMsg 'usage-alone' 'Usage.cs not found'
} else {
    $usageClean = Strip-Comments ([System.IO.File]::ReadAllText($usageFile.FullName))
    $usageForbidden = '\b(Registry|Environment|Composer|KeyboardHook|TrayApp|Native|Process)\b|DateTime\.(Now|UtcNow|Today)\b'
    foreach ($m in [regex]::Matches($usageClean, $usageForbidden)) {
        FailMsg 'usage-alone' ("Usage.cs: forbidden reference '{0}'" -f $m.Value)
    }
}
$clipRead = 'GetClipboardData|IsClipboardFormatAvailable|EnumClipboardFormats|AddClipboardFormatListener|SetClipboardViewer|GetClipboardOwner|\bClipboard\.'
foreach ($f in $files) {
    $n = 0
    foreach ($line in [System.IO.File]::ReadLines($f.FullName)) {
        $n++
        if ((Strip-Comments $line) -match $clipRead) {
            FailMsg 'clipboard-write-only' ("{0}:{1}: {2}" -f $f.Name, $n, $line.Trim())
        }
    }
}

if ($bad) { exit 1 }
Write-Output 'source rules: all passed'
