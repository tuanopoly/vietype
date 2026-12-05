# Checks the privacy promises in README.md against the source in src\. test.cmd runs it
# before the unit tests. Each rule prints the file and line that breaks it.
#  1. No network code: no System.Net, socket or web client.
#  2. No file access, apart from one File.Exists on the saved start-up path and the two
#     calls in CrashReport.cs that write the crash report.
#  3. No window titles are read.
#  4. The registry: only HKCU, only the four keys below, only the value names below.
#  5. The crash report holds no text of an error and nothing from the rest of the app: what
#     goes to disk is the result of CrashReport.Build and nothing else, Build takes no text
#     but the version, and CrashReport.cs reads none of the properties of an error that can
#     quote a value (decision D2). No other file shows or keeps the text of an error either.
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

$files = Get-ChildItem $src -Filter *.cs

$net = 'System\.Net|\bSocket\b|WebClient|HttpClient|WebRequest|\bDns\.|TcpClient|UdpClient|WinHttp|WinINet|InternetOpen|URLDownload'
$files | Select-String -Pattern $net | ForEach-Object { Fail 'no-network' $_ }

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
          'Software\Microsoft\Windows\CurrentVersion\Run')
$files | Select-String -Pattern 'const string \w+Key = @"([^"]*)"' | Where-Object {
    $keys -notcontains $_.Matches[0].Groups[1].Value } | ForEach-Object { Fail 'registry-keys' $_ }
$names = @('Enabled', 'Method', 'NewStyle', 'AutoRestore', 'FlipKey', 'PerApp', 'ShortcutsEnabled',
           'PasswordCheck', 'AdminNotice', 'vietype')
$files | Select-String -Pattern '\.SetValue\("([^"]*)"' -AllMatches | ForEach-Object {
    $hit = $_
    foreach ($m in $hit.Matches) { if ($names -notcontains $m.Groups[1].Value) { Fail 'registry-value-names' $hit } }
}
# The other writes take their name from a variable: the .exe name under Apps and the shortcut
# under Shortcuts. Count them, so that a new one shows up here.
$varWrites = @($files | Select-String -Pattern '\.SetValue\([^"]')
if ($varWrites.Count -ne 2) {
    $script:bad++
    Write-Output ("FAIL source rule registry-value-names: {0} SetValue calls with a name from a variable, expected 2 (Apps and Shortcuts)" -f $varWrites.Count)
    $varWrites | ForEach-Object { Write-Output ("  {0}:{1}: {2}" -f (Split-Path $_.Path -Leaf), $_.LineNumber, $_.Line.Trim()) }
}

# Rule 6. Hook callbacks (OnKey, OnMouse): the normal branch must stay as it is (no extra
# calls), and the error branch only keeps the first error and posts WM_APP_ERROR at most once
# per run, never writing a report inside the hook callback.
$hookFile = $files | Where-Object { $_.Name -eq 'KeyboardHook.cs' }
if ($hookFile) {
    $hookText = [System.IO.File]::ReadAllText($hookFile.FullName)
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

if ($bad) { exit 1 }
Write-Output 'source rules: all passed'
