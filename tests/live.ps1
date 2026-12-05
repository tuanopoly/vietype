# Builds and runs one of the tests that take the keyboard focus, without losing the user's
# settings. It waits until nobody has touched the keyboard or mouse for 20 seconds, saves
# HKCU\Software\vietype, stops the installed copy, runs the test, puts the settings back and
# starts the installed copy again if it was running.
#
#   tests\live.ps1 capture [-Name run1]         end-to-end typing test, tests\HookCaptureTest.cs
#   tests\live.ps1 tray [-Out folder]           tray test, tests\TrayUiTest.cs, saves pictures
#   tests\live.ps1 real [-Parts notepad,layouts] [-Out folder]
#                                               real-window test, tests\RealWindowTest.cs
#   tests\live.ps1 hookloss                     hook check, tests\HookLossTest.cs: stops the
#                                               app's hook thread until Windows removes the
#                                               hooks, and times the repair
#   tests\live.ps1 hookloss -Parts control -Exe <a build with no check>
#                                               the same stall must leave that build broken
#   tests\live.ps1 crash [-Parts ui,thread] [-Out folder]
#                                               crash handler, tests\CrashTest.cs: starts the
#                                               app with --crash-test, saves pictures
#   tests\live.ps1 update -Latest <version> [-Parts child,notice,check,off,toast] [-Out folder]
#                                               update check, tests\UpdateLiveTest.cs: tests
#                                               --check-update, the one-time notice, daily check,
#                                               off switch and notification, saves pictures
#   -Exe <vietype.exe>  tests another build (default build\vietype.exe, made by build.cmd)
#   -BuildOnly          builds the test program and stops
#
# The output goes to scratch\live-tests\<Name>.txt. capture and real start from empty settings,
# so the Administrator part of real sees no AdminNotice. tray keeps the user's settings and
# changes none. With -Out, real saves its pictures of the Administrator notification there
# (VIETYPE_PICTURES). Look at the pictures before a release.
# crash makes the app write %LOCALAPPDATA%\vietype\crash.txt. A report that was there before
# the run is moved to the temp folder first and put back afterwards, and the folder goes
# again when the run made it.
#
# Windows gives the keyboard focus only to a window that the user started, so a test run from
# a background shell can fail with "lost focus". The tests type only into windows of their own.
param(
    [Parameter(Mandatory = $true, Position = 0)][ValidateSet('capture', 'tray', 'real', 'hookloss', 'crash', 'update')][string]$Test,
    [string]$Exe = '', [string]$Name = '', [string]$Out = '', [string]$Parts = '', [string]$Latest = '',
    [switch]$BuildOnly)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot
Set-Location $repo
$csc = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if (-not (Test-Path $csc)) { $csc = "$env:WINDIR\Microsoft.NET\Framework\v4.0.30319\csc.exe" }
New-Item -ItemType Directory -Force build | Out-Null

switch ($Test) {
    'capture' {
        $prog = 'build\hook-capture-test.exe'
        & $csc /nologo /codepage:65001 /target:exe /r:System.Windows.Forms.dll /r:System.Drawing.dll /out:$prog tests\HookCaptureTest.cs
    }
    'tray' {
        $prog = 'build\tray-ui-test.exe'
        & $csc /nologo /codepage:65001 /target:exe /r:System.Drawing.dll /out:$prog tests\TrayUiTest.cs
    }
    'real' {
        $prog = 'build\real-window-test.exe'
        & cmd /c tests\build-real-window.cmd
    }
    'hookloss' {
        $prog = 'build\hook-loss-test.exe'
        & $csc /nologo /codepage:65001 /target:exe /r:System.Windows.Forms.dll /r:System.Drawing.dll /out:$prog tests\HookLossTest.cs
    }
    'crash' {
        $prog = 'build\crash-test.exe'
        & $csc /nologo /codepage:65001 /target:exe /r:System.Windows.Forms.dll /r:System.Drawing.dll /out:$prog tests\CrashTest.cs
    }
    'update' {
        $prog = 'build\update-live-test.exe'
        & $csc /nologo /codepage:65001 /target:exe /r:System.Windows.Forms.dll /r:System.Drawing.dll /out:$prog tests\UpdateLiveTest.cs
    }
}
if ($LASTEXITCODE) { "build of $prog failed"; exit 2 }
if ($BuildOnly) { "built $prog"; exit 0 }

if (-not $Exe) { $Exe = 'build\vietype.exe' }
$Exe = (Resolve-Path $Exe).Path
if (-not $Name) { $Name = "$Test-" + (Get-Date -Format 'yyyyMMdd-HHmmss') }
if (($Test -eq 'tray' -or $Test -eq 'crash' -or $Test -eq 'update') -and -not $Out) { $Out = "scratch\live-tests\$Name" }
if ($Out) { New-Item -ItemType Directory -Force $Out | Out-Null; $Out = (Resolve-Path $Out).Path }

Add-Type @'
using System; using System.Runtime.InteropServices;
public static class VietypeIdle {
  [StructLayout(LayoutKind.Sequential)] struct LII { public uint cb; public uint t; }
  [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LII l);
  public static double Seconds() { LII l = new LII(); l.cb = 8; GetLastInputInfo(ref l); return unchecked((uint)Environment.TickCount - l.t) / 1000.0; }
}
'@
$wait = [Diagnostics.Stopwatch]::StartNew()
while ([VietypeIdle]::Seconds() -lt 20) {
    if ($wait.Elapsed.TotalSeconds -gt 420) { 'The keyboard or mouse was in use for 7 minutes. Not run.'; exit 2 }
    Start-Sleep -Milliseconds 500
}

$bak = "$env:TEMP\vietype-settings-backup-$Test.reg"
$hadKey = Test-Path HKCU:\Software\vietype
if ($hadKey) {
    reg export HKCU\Software\vietype $bak /y | Out-Null
    if (-not (Test-Path $bak) -or (Get-Item $bak).Length -lt 100) { 'Settings backup failed. Not run.'; exit 2 }
}
$runValue = (Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name vietype -ErrorAction SilentlyContinue).vietype
$installed = "$env:LOCALAPPDATA\Programs\vietype\vietype.exe"
$wasRunning = @(Get-Process vietype -ErrorAction SilentlyContinue).Count -gt 0
$reportDir = "$env:LOCALAPPDATA\vietype"
$report = "$reportDir\crash.txt"
$reportBak = "$env:TEMP\vietype-crash-backup.txt"
$hadReportDir = Test-Path $reportDir
$hadReport = Test-Path $report
if ($Test -eq 'crash' -and $hadReport) {
    Copy-Item $report $reportBak -Force
    if (-not (Test-Path $reportBak)) { 'Backup of the crash report failed. Not run.'; exit 2 }
}

$sw = [Diagnostics.Stopwatch]::StartNew()
# Set or cleared on every run, and put back afterwards: a second run in the same PowerShell
# must not inherit the parts or the picture folder of the first.
$oldParts = $env:VIETYPE_PARTS; $oldPictures = $env:VIETYPE_PICTURES
try {
    Get-Process vietype -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 800
    if ($Test -ne 'tray') { reg delete HKCU\Software\vietype /f 2>$null | Out-Null }
    $env:VIETYPE_PARTS = $Parts
    $env:VIETYPE_PICTURES = $(if ($Test -eq 'real') { $Out } else { '' })
    $ErrorActionPreference = 'Continue'
    if ($Test -eq 'update') { $lines = & $prog $Exe $Out $Latest 2>&1 }
    elseif ($Test -eq 'tray' -or $Test -eq 'crash') { $lines = & $prog $Exe $Out 2>&1 }
    else { $lines = & $prog $Exe 2>&1 }
    $code = $LASTEXITCODE
}
finally {
    $ErrorActionPreference = 'Continue'
    $env:VIETYPE_PARTS = $oldParts; $env:VIETYPE_PICTURES = $oldPictures
    Get-Process vietype -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 800
    reg delete HKCU\Software\vietype /f 2>$null | Out-Null
    if ($hadKey) { reg import $bak 2>&1 | Out-Null }
    if ($runValue) { Set-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name vietype -Value $runValue }
    if ($Test -eq 'crash') {
        if (Test-Path $report) { Remove-Item $report -Force }
        if ($hadReport) { Move-Item $reportBak $report -Force }
        elseif (-not $hadReportDir -and (Test-Path $reportDir) -and -not (Get-ChildItem $reportDir -Force)) { Remove-Item $reportDir -Force }
    }
    if ($wasRunning -and (Test-Path $installed)) { Start-Process $installed }
}
$dir = "$repo\scratch\live-tests"; New-Item -ItemType Directory -Force $dir | Out-Null
# The first three lines say which build ran which test, for scripts\release-check.ps1.
$head = @("exe sha256: $((Get-FileHash $Exe -Algorithm SHA256).Hash)", "test: $Test $Parts".TrimEnd(), "exit: $code")
$head + @($lines) | Out-File "$dir\$Name.txt" -Encoding utf8
"settings restored: $hadKey, installed copy started again: $wasRunning"
"exit $code, $([int]$sw.Elapsed.TotalSeconds) s, output in scratch\live-tests\$Name.txt"
$lines | Select-String -Pattern '^(FAIL|skip|limit|note|--|vietype at|all passed|\d+ (failed|right))' | ForEach-Object { $_.Line }
exit $code
