# Files for the real-window test

`tests/RealWindowTest.cs` types into real windows and reads back what each one holds.
`tests/build-real-window.cmd` builds it. This folder has what the test opens or copies.

| File | Use |
| --- | --- |
| `page.html` | The test page: a normal box, a box with `maxlength=3` and a password box. Its title carries the state to the test |
| `rich.html` | A second test page: a box with several lines and a box that the page edits itself (`contenteditable`), the kind a chat page has |
| `live.js` | A script that `webhost.exe` runs in a public demo page. It gives the page's editor the focus and shows its text in the window title |
| `WebHost.cs` | A WinForms window with one WebView2 control that shows the page. With a script file as third argument it may load a page from the internet |
| `KpType.cs` | Calls KeePass's own auto-type code, `SendInputEx.SendKeysWait`, on a key sequence |
| `firefox-user.js` | Settings for the throwaway Firefox profile. A dead proxy keeps Firefox off the network |
| `firefox-policies.json` | Firefox policies: no updates, no telemetry, no first-run pages. The test copies it into the Firefox folder |
| `unbcj2.py` | Decodes the payload of the Cốc Cốc offline installer into a tar file |
| `qt-password.py` | A PySide6 (Qt 6) window with one normal `QLineEdit` and one password `QLineEdit`. Prints both values as JSON on stdout when stdin gets `done` or when the window closes |
| `requirements-qt.txt` | Pinned `PySide6` version for the `qtpassword` part |

## Programs from outside the repository

Four parts need a program that is not in git, and the part `editors` uses the WebView2 files of the part `webview`. They go in `scratch\real-window-programs\`, or
in the folder that the environment variable `VIETYPE_TEST_PROGRAMS` names. A part whose program
is missing prints "skip" and the other parts run. Edge and Chrome are used where Windows has
them installed.

None of the four is installed. Each is unpacked into its folder and started from there with a
throwaway profile in the temp folder, and Chromium browsers get `--host-resolver-rules="MAP *
127.0.0.1"`, so they reach nothing outside this PC. Check the signature of each download with
`Get-AuthenticodeSignature` before the first run.

| Part | What to get | Where it goes |
| --- | --- | --- |
| `keepass` | The portable zip of KeePass 2.x from `downloads.sourceforge.net/project/keepass/` (2.62 was tested) | Unzip into `keepass\app\`, so that `keepass\app\KeePass.exe` exists |
| `webview` | The package `Microsoft.Web.WebView2` from `nuget.org/api/v2/package/Microsoft.Web.WebView2`. It is a zip (1.0.4370.26 was tested) | Copy `lib\net462\Microsoft.Web.WebView2.Core.dll`, `lib\net462\Microsoft.Web.WebView2.WinForms.dll` and `runtimes\win-x64\native\WebView2Loader.dll` into `webview2\host\` |
| `firefox` | The Firefox installer for 64-bit Windows from `download.mozilla.org` (161.0.1 was tested) | Open the installer with 7-Zip and put its `core\` folder at `firefox\app\core\` |
| `coccoc` | The offline installer `coccoc_standalone_vi.exe` from `files.coccoc.com` (147.0.7727.150 was tested) | See below. `coccoc\app\Browser-bin\browser.exe` must exist |

Run `tests\build-real-window.cmd` after the files are in place. It builds `kptype.exe` beside
`KeePass.exe` and `webhost.exe` beside the WebView2 files.

### How to unpack the Cốc Cốc installer

The installer is a Google Omaha package and 7-Zip cannot open all of it.

1. `7z x coccoc_standalone_vi.exe` gives a resource named `102~`.
2. `python -I unbcj2.py 102~ payload.tar` turns it into a tar file. The resource is a 20-byte
   header with five sizes, then the four streams of the BCJ2 filter of the LZMA SDK 9.20.
3. The tar holds `<version>_coccocsetup.exe`. `7z x` on that gives `browser.7z`.
4. `7z x browser.7z` gives `Browser-bin\`. Move it to `coccoc\app\Browser-bin\`.

The browsers are about 450 MB each when unpacked. Delete them when the run is done.

### PySide6 for the `qtpassword` part

The `qtpassword` part runs `tests\real-window\qt-password.py` with `.venv\Scripts\python.exe` from the repository root and prints `skip qtpassword: ...` when `.venv\Scripts\python.exe` or `PySide6` is missing. To install `PySide6` into `.venv` (create `.venv` first with `python -m venv .venv` if it does not exist):

```
.venv\Scripts\pip install -r tests\real-window\requirements-qt.txt
```

## The Notepad part

The part `notepad` needs Windows 11 Notepad, whose editor has the window class
`RichEditD2DPT`. It writes an empty file `vietype-real-notepad-<number>.txt` in the temp
folder and opens it with `notepad.exe`, which gives it a new tab when Notepad is already open.
For each case it selects all, deletes, types, saves with Ctrl+S and reads the file, until two
saves in a row give the same text. Enter shows as `|` in the output. At the end it closes its
tab with Ctrl+W and deletes the file. It sends a key only while the window title carries the
file's name, so it types into no other tab. If another window comes to the front, the part
stops and says that its tab is still open.

In a line of the test, `{` presses Shift and `}` lets it go, `^` is a tap on Ctrl and `'` is
the apostrophe key. Since v0.4.7 three lines hold Shift over whole words, one presses
Shift+Enter and Shift+Backspace, and two tap Ctrl inside a word. Four cases press Ctrl or
Alt, stop Notepad, let the key go, type `o` or Backspace and let Notepad run. The release
then waits in Notepad's queue when the app's edit arrives. v0.4.6 lost a whole word there
with Ctrl. The Alt cases press Escape before they save, because Notepad takes a lone Alt as a
move to its menu. The Alt cases were added on 2026-12-05.

The case "no window in front", also from 2026-12-05, starts a second window of the test in
another process (`real-window-test.exe --front-box`). Notepad holds `một `. The test stops the
second window's process with `NtSuspendProcess` and gives that window the front. Windows then
names no window in front until the process runs again, and the test types `tooi ` in that
state. Notepad's text must stay `một `. v0.4.6 put `tôi ` into it. Windows gives keys typed in
that state to no window, so the second window gets nothing, with or without the app. The
test prints what it got and does not check it.

`VIETYPE_ALT_REPEAT=n` runs only the case with Alt and `o`, n times, and then ends the part. It
was added to look for one wrong result that a live run gave once.

The part `layouts` runs in the same tab, after those cases, and only when `VIETYPE_PARTS`
names it together with `notepad`. For each layout it calls `LoadKeyboardLayout`, asks Notepad's
window to use the layout with `WM_INPUTLANGCHANGEREQUEST`, and types each line at 15 ms per
key event and with no pause. Since 2026-12-05 it has seven layouts: US-International
(`00020409`), Greek (`00000408`), French (`0000040C`), German (`00000407`), Polish
programmers (`00000415`), Russian (`00000419`) and Vietnamese (`0000042A`). In a line, `[DD]`
taps the key with that virtual-key code and `@q` is AltGr with the Q key. The test sends AltGr
as a keyboard does: the right Alt key with scan code `0x38`, and Windows adds the left Ctrl.
A line with a dead key that comes out wrong with no pause prints "limit", because a dead key
goes to Notepad as a real key. Since v0.4.8 the AltGr keys have lines of their own with no
dead key, and those lines count as right or wrong at both speeds. v0.4.7 fails all three
with no pause. `VIETYPE_LAYOUTS`, a comma list of layout numbers, runs
only those layouts and skips the other Notepad cases.

At the end the part asks for the first layout again, unloads the layouts that were not loaded
before, and prints "Notepad has its first keyboard layout again". Only Notepad's window
changes its layout. If the run is cut short in this part, a click on the language icon of the
taskbar puts the layout back.

After the editor it opens Notepad's Find box with Ctrl+F, types the same kind of lines, reads
the box through UI Automation, empties it and closes it with Escape.

## Typing while the program is stopped

A fast PC takes every key at once, so a fault that needs a program to be behind does not show
at 15 ms per key event. The parts `notepad`, `boxes`, `wpf`, `qt`, `rich`, `editors`,
`vscode`, `word`, `excel`, `terminal` and `firefox` each have cases that say "typed while the
program did not run". The
test stops the program in front with `NtSuspendProcess`, types the line at 4 ms per key event
and lets the program run again. The whole line then waits in the program's queue, and the
program takes it in one go. For a browser, an Electron program and a terminal the test also
stops every process that the program started, because the editing happens there.

The method shows the Notepad fault: v0.4.5 fails both stopped cases in Notepad's editor, and
v0.4.6 passes them. The stop lasts about one second. A Notepad or a Word that the user has
open is the same process as the test's tab or document, so it stops for that second too and
loses nothing. The `explorer` part has no stopped case, because that process is also the
taskbar and the desktop.

## The parts that open other programs

| Part | What it opens | What it leaves |
| --- | --- | --- |
| `explorer` | A File Explorer window on an empty folder `vietype-real-explorer-<number>` in the temp folder, then its search box with Ctrl+E. It never presses Enter, so Explorer keeps no search | Nothing: it closes the window and deletes the folder |
| `boxes` | `real-window-test.exe --boxes`, a window with a rich text box and a plain box | Nothing |
| `wpf` | `real-window-test.exe --wpf`, a WPF window with a text box and a rich text box | Nothing |
| `qt` | VLC, when it is installed, with `--ignore-config`. Ctrl+N opens "Open Media", whose address box is a box of the Qt toolkit. The test never presses Enter, so VLC opens nothing | Nothing: the test kills VLC, so it writes no settings |
| `qtpassword` | `qt-password.py` in `.venv`, a Qt 6 window with a normal box and a password box, twice (at 15 ms per key event and with no pause) | Nothing: the test sends `done` on stdin and closes the window |
| `credui` | The Windows Security prompt (`CredUIPromptForWindowsCredentials` with `CREDUIWIN_GENERIC`), opened by `real-window-test.exe --credui`. It runs above medium integrity, so the test types nothing into it: it checks the prompt's integrity level and that vietype noted a window it cannot type into. It runs last and starts vietype again with no note | Nothing: the test ends the helper process, which closes the prompt unanswered |
| `rich` | `rich.html` in Edge, Chrome and the WebView2 host, each with a throwaway profile and no network. The part `firefox` opens the same page in Firefox | Nothing: the profiles are deleted |
| `vscode` | Visual Studio Code with `--user-data-dir` and `--extensions-dir` in the temp folder, no extensions, updates and telemetry off, on an empty file of the test | Nothing: the profile and the file are deleted. The user's own VS Code settings are not read |
| `word` | A new document in Word through `Word.Application`. Each line starts with a capital, so AutoCorrect changes nothing | Nothing: the document is closed without saving. Word quits only when no other document is open |
| `excel` | A new workbook in Excel through `Excel.Application`. Each case ends with Enter and the test reads the cell; afterwards it times 400 key events in edit mode and leaves the cell with Escape | Nothing: the workbook is closed without saving |
| `terminal` | Two Windows Terminal windows (`cmd.exe /d` and `powershell.exe -NoProfile`) and one classic console window, each with the prompt `>`. The test reads the line through UI Automation | Nothing: Enter is never pressed, so the shells run nothing and PowerShell saves no history. Each window is closed |

## The editors part

A chat page does not use a plain box. It runs an editor library that takes each key and writes
the text itself. The part `editors` opens the public demo page of eight such libraries in the
WebView2 host and types the same lines. `live.js` finds the editor by a CSS selector, and the
list of pages and selectors is `Editors` in `RealWindowTest.cs`.

This part reaches the internet, so it runs only when `VIETYPE_PARTS` names it. The environment
variable `VIETYPE_EDITORS` picks editors by name, for example `Lexical,Quill`. The browser
profile is new for each page and deleted after it, and the test sends the pages nothing but
the requests that load them. A demo page that does not load, or that has changed so the
selector finds nothing, prints "skip". Lexical is the library that Meta names for Messenger,
Facebook, WhatsApp and Instagram.

## The Administrator part and its pictures

The part `elevated` opens a window that runs as Administrator, twice. Since v0.4.5 vietype
shows a notification the first time and none the second time. Windows 11 gives a program no
way to read another program's notification, so the test checks the value `AdminNotice` that
vietype writes under `HKCU\Software\vietype`, and a person checks the rest on two pictures.

Set the environment variable `VIETYPE_PICTURES` to a folder. The test saves
`admin-notice-first.png` and `admin-notice-second.png` there, each a picture of the
bottom-right corner of the main screen 2 seconds after the window opens. The first must show
the notification with its whole text, and the second must show none. Without the variable the
test makes no picture.

The part waits until 12 seconds after vietype started, because Windows shows one notification
at a time and the first-run notification would cover the new one. It needs a registry without
`AdminNotice` at the start. `tests\live.ps1 real -Out <folder>` saves the settings, clears
them for the run, sets `VIETYPE_PICTURES` to the folder and puts the settings back.

Since 2026-12-05 the part has a third run, for a click on vietype's icon over such a window. It
stops vietype, deletes `AdminNotice`, starts vietype again and turns Vietnamese off. The window
that runs as Administrator puts the taskbar in front and sends vietype's icon a left click.
Vietnamese must be on afterwards and `AdminNotice` must be set. The picture
`admin-notice-tray.png` is taken 4.5 seconds after the window opens and must show the
notification. v0.4.6 gave no notification there.
