# vietype

vietype types Vietnamese on Windows 10 and 11 with Telex or VNI, and it tells English words from
Vietnamese ones on its own. Type `I like hats` and `em đi hát` in the same line and both come out
right, with no key to switch. It is one 901 KB native `.exe` written in Rust with zero external
crates, no installer, and no admin rights. It starts in about 31 ms and uses about 2.3 MB of
private memory (less than UniKey 4.6 RC2's 3.0 MB on Windows 11).

It has no runtime dependency and nothing else to download.

## Download

Get the zip from the [Releases page](../../releases). It holds `vietype.exe` and `huong-dan.txt`, a
guide in Vietnamese.

1. Unzip it into a folder of its own, such as `Documents\vietype`, rather than running it straight
   from Downloads.
2. Check the file. In Command Prompt, run `certutil -hashfile vietype.exe SHA256` and compare the
   result with the hash on the Releases page. Stop if they differ.
3. Double-click `vietype.exe`. The `.exe` has no code signature yet, so Windows SmartScreen says
   "Windows protected your PC". Click "More info", then "Run anyway". On a PC with Smart App
   Control on, Windows blocks the app with no way to run it.

A `V` icon appears in the tray. Ctrl+Shift, pressed and released alone, turns Vietnamese on and
off. So does a left click on the icon. Right-click it for the menu: Telex or VNI, the old or new
tone place (`hòa` or `hoà`), detection, start with Windows, and the rest.

## How it types

A low-level keyboard hook sees each key. When a key such as `s` or `w` changes the word, vietype
swallows that key, sends Backspace for the letters that changed, and types the new letters.
Plain letters pass through untouched. The word resets on a click, an arrow key, a shortcut with
Ctrl, Alt or Win, and a change of window.

- **English and Vietnamese detection.** At the end of each word, vietype scores the raw keys as an
  English word and the Telex or VNI result as a Vietnamese syllable, using word frequencies from
  wordfreq and syllable pairs from Wiktionary. It also tracks the language of the line, so one
  `the` or `của` says a lot about the words that follow. `we should try bún chả` keeps the dish,
  and `the buns are hot` stays English. Detection runs in both Telex and VNI.
- **Tone marks only on real syllables.** `class` and `string` stay as typed, because they do not
  parse as a Vietnamese syllable. The tone moves as the word grows: `hoaf` gives `hòa`, and a
  following `n` gives `hoàn`.
- **Flip key.** Tap Shift twice, with no other key, to switch the last word between the Vietnamese
  result and the raw keys.
- **Chat spelling.** `z`, `dz` and `q` start a syllable (`zaayj` gives `zậy`), chat finals take a
  tone (`khók`, `cũg`), and a drawn-out word stays Vietnamese (`owiii` gives `ơiii`).
- **Text shortcuts.** `ko` becomes `không`, `dc` becomes `được`, `vn` becomes `Việt Nam`, and you can
  add your own in "Sửa gõ tắt...". A shortcut fires only at the end of a word, so `tuoitre.vn`
  stays as typed.
- **Per-app memory.** vietype remembers on or off for each program, by its `.exe` name.
- **Password fields.** A Win32 password box gets every key untouched. For browsers, WPF, Store
  and Qt windows, vietype asks Windows UI Automation whether the focused field is a password
  field, and passes the keys through on a yes.

In one test on 390,186 words of mixed English and Vietnamese sentences from Tatoeba, 510 words
came out wrong (0.131%). Plain Telex gets 9.8% of the same words wrong.

## Privacy

This section is the privacy policy of vietype. `rust/source-rules.ps1` checks the points
about the network, files, the registry and the clipboard against the source each time
`test.cmd` runs.

- Nothing you type leaves the PC. The app keeps only the word being typed, its raw keys and
  the last word in memory, and never writes a key press anywhere. A click, an arrow key or a
  window change drops them, and the buffers are filled with zeros.
- The app makes one kind of network request. At most once a day it asks GitHub for the
  newest version number:
  `GET https://api.github.com/repos/tuanopoly/vietype/releases/latest`. The request is the
  same from every copy. It carries no identifier, no setting, nothing typed, and not the
  version you run. GitHub sees your IP address and the time, as any website you open does,
  and handles them under the
  [GitHub General Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- The check is on by default. The first time, the app shows a notice and sends nothing for
  a day. To turn the check off, right-click the tray icon and untick "Tự kiểm tra bản mới".
  With the item unticked the app makes no network request.
- When a newer version exists, the app shows one notification. A click opens
  `https://github.com/tuanopoly/vietype/releases` in your browser. The app downloads nothing
  and installs nothing.
- The request runs in a second process, `vietype.exe --check-update`, which lives for a
  moment and has no keyboard hook. `rust/src/update_check.rs` is the only file with network code,
  and `rust/source-rules.ps1` pins its two GitHub URLs.
- The app counts four numbers a day and keeps them on the PC for 30 days: words finished,
  Shift-twice changes, Ctrl+Shift switches, and the times it put your typed keys back by
  itself. No key, no word and no program name is in them, and the app sends them nowhere.
  "Chép số liệu" in "Giới thiệu" copies them to the clipboard, so that you can send them if
  you want to help. The app writes to the clipboard only then and never reads it.
- It reads no file, apart from checking that its start-up path exists, and it writes one: a
  crash report.
- The crash report, `%LOCALAPPDATA%\vietype\crash.txt`, holds the error kind, stack offsets,
  the app and Windows versions, the time and how long the app ran. It never holds
  the text of an error or anything typed, and the app sends it nowhere.
- Settings and the daily counts live under `HKCU\Software\vietype`, plus one start-up value
  while "Khởi động cùng Windows" is ticked. `reg delete HKCU\Software\vietype /f` removes all
  of them.
- It runs as the normal user and asks for no admin rights.

A keyboard hook is also how keyloggers work. That is why every Vietnamese typing tool on Windows
uses one, and why some antivirus engines flag new unsigned builds by heuristics.

## Known limits

- vietype cannot type into windows that run as Administrator, because Windows hides their keys
  from normal programs. It says so once in a notification. Running vietype itself as
  Administrator is a bad idea: anything that can steer what it types would gain admin rights.
- The Windows Security password prompt also runs above a normal program, so vietype sees none of
  its keys there. Passwords arrive as typed, and Vietnamese does not work in that prompt.
- A program with its own toolkit (Java, GTK, many games) is not asked about password fields.
  Press Ctrl+Shift before you type a password there.
- Keys sent by other programs, such as an on-screen keyboard or a password manager's auto-type,
  go through Telex like your own.
- Windows 11 Notepad needs special handling, and a key typed very fast after an arrow or a dead
  key can still land in the wrong place.
- vietype has been tested in Win32 boxes, Chrome, Edge, WebView2, Word, Excel, Photoshop,
  VS Code, Windows Terminal, classic console, VLC (Qt5), PySide6 (Qt6), WPF and Notepad, and
  not in Zalo, Telegram, Slack, Discord or Teams.

`rust/tests/vietype_tests.rs` pins the lines that type wrong today.

## Build and test

`build.cmd` builds `build\vietype.exe` from `rust\` with Rust (`stable-x86_64-pc-windows-gnu`,
pinned in `rust\rust-toolchain.toml`) and zero external crates. Install Rust from
[rustup.rs](https://rustup.rs) and run `rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal`.

| Command | What it does |
| --- | --- |
| `build.cmd` | Builds `build\vietype.exe` from `rust\` |
| `test.cmd` | Runs `rust\source-rules.ps1`, `tests\locked-rules.ps1`, and `cargo test --release` in `rust\` |
| `tests\live.ps1 capture`, `tray`, `real`, `hookloss`, `crash`, `update` | End-to-end tests that drive real windows. They take the keyboard and focus, so run them on an idle PC. `tests/real-window/README.md` lists the parts |

Comments in the code name items such as R1 or D2. They are ids from the maintainer's own plan and
list of decisions, which stay private.

The language tests are in `eval/`. `eval/m1/` holds the mixed Tatoeba set. Its locked half is
scored once per release, and the tuning code never reads it.

## Licence

The code is under the MIT licence (`LICENSE`). The word tables inside the `.exe` come from wordfreq
and Wiktionary under CC BY-SA 4.0, and `LICENSES.md` lists every outside source.

## Reporting a problem

Open an issue on this repository. Say which program you typed in, what you typed, what came out,
and the version from "Giới thiệu" in the tray menu. If the app stopped with an error, attach
`%LOCALAPPDATA%\vietype\crash.txt`; it holds no typed text.
