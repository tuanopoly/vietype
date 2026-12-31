# vietype

vietype types Vietnamese on Windows and macOS with Telex or VNI, and tells English words from Vietnamese ones on its own. Type `I like hats` and `em đi hát` in the same line and both come out right, with no key to switch. Both apps share one Rust typing engine with zero external crates.

- **Windows 10 and 11.** One 950 KB native `.exe`, no installer, no admin rights, and no runtime to download. It starts in about 31 ms and uses about 2.3 MB of private memory (less than UniKey 4.6 RC2's 3.0 MB on Windows 11). Vietnamese guide: [docs/huong-dan.txt](docs/huong-dan.txt).
- **macOS 13 (Ventura) or later.** One universal menu-bar app for Apple silicon and Intel Macs, signed with a Developer ID and notarized by Apple, with no Dock icon. Full macOS guide: [mac/docs/README-mac.md](mac/docs/README-mac.md) (English) and [mac/docs/huong-dan-mac.txt](mac/docs/huong-dan-mac.txt) (Vietnamese).

<p align="center">
  <img src="assets/demo.gif" alt="vietype typing mixed English and Vietnamese sentences in Telex with no mode switch" width="680">
</p>

## Download and install

Get the latest `v0.9.1` release from the [Releases page](https://github.com/tuanopoly/vietype/releases), or use a package manager:

| System | Command or file |
| --- | --- |
| macOS, with [Homebrew](https://brew.sh) | `brew install --cask tuanopoly/tap/vietype` |
| macOS, by hand | `vietype-mac-v0.9.1.dmg`: open it and drag `vietype.app` onto Applications |
| Windows, with [Scoop](https://scoop.sh) | `scoop install https://raw.githubusercontent.com/tuanopoly/vietype/main/packaging/scoop/vietype.json` |
| Windows, with WinGet | `winget install tuanopoly.vietype`, once [the package request](https://github.com/microsoft/winget-pkgs/pull/505067) is merged |
| Windows, by hand | `vietype-v0.9.1.zip`, as below |

Homebrew and the disk image install the same notarized app as the macOS zip. Scoop and WinGet install the same `vietype.exe` as the Windows zip and check its SHA-256 for you. After that, start at the step that opens the app.

### Windows (`vietype-v0.9.1.zip`)

The zip holds `vietype.exe` and `huong-dan.txt` (a guide in Vietnamese).

1. Unzip it into a folder of its own, such as `Documents\vietype`; do not run it straight from Downloads.
2. Check the hash. In Command Prompt, run `certutil -hashfile vietype.exe SHA256` and compare the result with the hash on the Releases page. Stop if they differ.
3. Double-click `vietype.exe`. The Windows `.exe` has no code signature yet, so Windows SmartScreen says "Windows protected your PC". Click "More info", then "Run anyway". On a PC with Smart App Control turned on, Windows blocks unsigned executables with no override.

A `V` icon appears in the system tray. Press and release Ctrl+Shift alone (or Alt+Z, if you pick it in "Phím bật/tắt tiếng Việt"), or left-click the icon, to switch between Vietnamese (`V`) and English (`E`). Right-click the icon for the menu: Telex or VNI, old or new tone placement (`hòa` or `hoà`), language detection, the toggle and flip keys, words that stay English, text shortcuts, start with Windows, and updates.

### macOS (`vietype-mac-v0.9.1.dmg` or `vietype-mac-v0.9.1.zip`)

1. Download `vietype-mac-v0.9.1.dmg` (or the zip) from the [Releases page](https://github.com/tuanopoly/vietype/releases).
2. Check the hash in Terminal with `shasum -a 256 ~/Downloads/vietype-mac-v0.9.1.dmg` and compare it with the SHA-256 in the release notes.
3. Open the disk image and drag `vietype.app` onto the Applications link. The zip holds the same `vietype.app` and `huong-dan-mac.txt`: unzip it and drag `vietype.app` into Applications. Do not run it from Downloads: macOS ties the Accessibility permission to the app's location.
4. Open vietype from Applications. Because the release is signed with a Developer ID and notarized, macOS asks once whether to open an app downloaded from the Internet; click Open.
5. Grant Accessibility permission when the first-run guide appears (System Settings > Privacy & Security > Accessibility > turn on vietype). No restart is needed; the window closes on its own as soon as permission takes effect.

A `VI` or `EN` icon appears in the menu bar. Press and release Control+Shift alone (or Option+Z, if you pick it in "Phím bật/tắt"), or use the menu, to switch languages. Turn off other Vietnamese input tools first. If Apple's built-in Vietnamese keyboard (Telex, Simple Telex, VNI, or VIQR) is active when vietype starts or turns on, vietype switches macOS to ABC or U.S. for you; if you switch back to it later, vietype pauses and shows a one-click switch in the menu. See [mac/docs/README-mac.md](mac/docs/README-mac.md) for troubleshooting, login-item setup, and importing shortcuts from Windows.

<p align="center">
  <img src="mac/assets/preview/menubar-light@2x.png" alt="vietype menu-bar icons for Vietnamese, English, and missing Accessibility permission" width="320">
</p>

<p align="center">
  <img src="mac/assets/preview/guide-permission-light.png" alt="First-run Accessibility permission guide on macOS" width="420">
  &nbsp;&nbsp;
  <img src="mac/assets/preview/shortcuts-window.png" alt="Text shortcuts editor window on macOS" width="420">
</p>

## How it types

On Windows, a low-level keyboard hook sees each key; on macOS, a CGEventTap does the same. When a key such as `s` or `w` changes the word, vietype swallows that key, sends Backspace for the letters that changed, and types the new letters. Plain letters pass through untouched. The word buffer resets on a click, an arrow key, a shortcut with Ctrl, Cmd, Alt, or Win, and a window change.

- **English and Vietnamese detection.** At the end of each word, vietype scores the raw keys as an English word and the Telex or VNI result as a Vietnamese syllable, using word frequencies from wordfreq and syllable pairs from Wiktionary. It also tracks the language of the line, so one `the` or `của` informs the words that follow. `we should try bún chả` keeps the dish, and `the buns are hot` stays English. Detection runs in both Telex and VNI.
- **Tone marks only on real syllables.** `class` and `string` stay as typed because they do not parse as a Vietnamese syllable. The tone moves as the word grows: `hoaf` gives `hòa`, and a following `n` gives `hoàn`.
- **Flip key.** Tap Shift twice with no other key to switch the last word between the Vietnamese result and the raw keys (`hair` and `hải`). In "Phím đổi chữ vừa gõ" you can make it Ctrl twice (Control on macOS), which keeps clear of Search Everywhere in JetBrains IDEs, or turn it off.
- **Words that stay English.** Add `list`, `host`, `mix` or any other English or code word to "Từ luôn giữ tiếng Anh..." once, and detection keeps it English even mid-sentence, while the words around it stay Vietnamese. The flip key still gives the Vietnamese form. Up to 500 words.
- **Chat spelling.** `z`, `dz`, and `q` start a syllable (`zaayj` gives `zậy`), chat finals take a tone (`khók`, `cũg`), and a drawn-out word stays Vietnamese (`owiii` gives `ơiii`).
- **Text shortcuts.** `ko` becomes `không`, `dc` becomes `được`, `vn` becomes `Việt Nam`, and you can add up to 500 entries in "Sửa gõ tắt...". A shortcut follows your capitals (`Ko` gives `Không`, `KO` gives `KHÔNG`) and fires only at the end of a word, so `tuoitre.vn` stays as typed. "Gõ tắt cả khi tắt tiếng Việt" expands shortcuts while Vietnamese is off too. On both platforms the editor imports and exports `.txt` and `.reg` files, so a table moves between Windows and macOS.
- **Per-app memory.** vietype remembers Vietnamese on or off for each program (by `.exe` name on Windows and bundle id on macOS).
- **Password fields.** On Windows, Win32 password boxes get every key untouched, and for browsers, WPF, Store, and Qt windows vietype asks Windows UI Automation whether the focused field is a password field. On macOS, Secure Input hides password keys from every app by default, and vietype also checks `AXSecureTextField` and Terminal password prompts.

In one test on 390,186 words of mixed English and Vietnamese sentences from Tatoeba, 510 words came out wrong (0.131%). Plain Telex gets 9.8% of the same words wrong.

## Privacy

This section is the privacy policy of vietype. `rust/source-rules.ps1` checks the Windows rules about the network, files, the registry, and the clipboard against the Rust source each time `test.cmd` runs.

- Nothing you type leaves your computer. The app keeps only the word being typed, its raw keys, and the last word in memory, and never writes a key press to disk. A click, an arrow key, or a window change drops them, and the buffers are cleared with zeros.
- The app makes one kind of network request. At most once a day it asks GitHub for the newest release: `GET https://api.github.com/repos/tuanopoly/vietype/releases/latest`. The request is identical from every copy. It carries no identifier, no setting, nothing typed, and not the version you run. GitHub sees your IP address and the time, as any website you open does, and handles them under the [GitHub General Privacy Statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- The update check is on by default. The first time it is due, the app shows a notice and sends nothing for a day. Untick "Tự kiểm tra bản mới" in the menu to turn it off completely; with the item unticked, the app makes no network request.
- A release only counts as an update when its assets include the build for your platform (`vietype-v<version>.zip` on Windows, `vietype-mac-v<version>.zip` on macOS). When a newer build exists, the app notifies you once and lets you open `https://github.com/tuanopoly/vietype/releases` in your browser. It downloads nothing and installs nothing.
- On Windows, the update request runs in a short-lived child process (`vietype.exe --check-update`) with no keyboard hook; `rust/src/update_check.rs` is the only file with network code, and `rust/source-rules.ps1` pins its two GitHub URLs. On macOS, the request runs through `/usr/bin/curl -q` in a background thread.
- On Windows, the app counts four numbers a day and keeps them locally for 30 days: words finished, Shift-twice flips, Ctrl+Shift switches, and auto-restores. No key, word, or program name is in them, and the app sends them nowhere. "Chép số liệu" in "Giới thiệu" copies them to the clipboard only when you click it; the app never reads the clipboard.
- On Windows, it reads no file (apart from checking that its start-up path exists) and writes one: a crash report at `%LOCALAPPDATA%\vietype\crash.txt`. The one exception is in the shortcuts editor: "Nhập từ file..." reads the file you pick, and "Xuất ra file..." writes the file you name, only when you click them. On macOS, crash reports go to `~/Library/Application Support/vietype/crash.txt`, and the Shortcuts window's Import and Export buttons read or write only the file you pick in the dialog they open. Both hold only the error kind, stack offsets, app and OS versions, time, and uptime; they never hold error message text or typed text, and are sent nowhere.
- On Windows, vietype asks Chromium browsers such as Chrome and Edge whether a text field has a character limit. For short fields, it checks the length and selection range through IAccessible2 so it can add a tone when the field is full. These checks never request the field's text.
- On macOS, just before editing a word, vietype reads a few characters before the caret via Accessibility so it does not delete the wrong text when a field is full or behind; it keeps none of it and never reads window titles.
- Settings live under `HKCU\Software\vietype` on Windows (`reg delete HKCU\Software\vietype /f` removes them) and `~/Library/Preferences/com.tuanopoly.vietype.plist` on macOS (`defaults delete com.tuanopoly.vietype` removes them). Neither version asks for admin rights.

A keyboard hook or event tap is also how keyloggers work. That is why every Vietnamese input tool needs one, why macOS requires Accessibility permission, and why some antivirus engines flag new unsigned Windows builds by heuristics.

## Known limits

- **Windows.** vietype cannot type into windows that run as Administrator, or into the Windows Security password prompt, because Windows isolates their keys from normal programs. Toolkits that do not report password fields through UI Automation (Java, GTK, many games) need a manual Ctrl+Shift before typing a password. Windows 11 Notepad needs special handling, and a key typed very fast after an arrow or dead key can still land in the wrong place. Tested in Win32 boxes, Chrome, Edge, WebView2, Word, Excel, Photoshop, VS Code, Windows Terminal, classic console, VLC (Qt5), PySide6 (Qt6), WPF, and Notepad; not tested in Zalo, Telegram, Slack, Discord, or Teams.
- **macOS.** See the known limits and tested app list in [mac/docs/README-mac.md](mac/docs/README-mac.md#known-limits).
- **Both platforms.** Keys sent by other programs (on-screen keyboards, password manager auto-type) pass through Telex or VNI like your own. `rust/tests/vietype_tests.rs` pins the lines that type wrong today.

## Build and test

### Windows

`build.cmd` builds `build\vietype.exe` from `rust\` with Rust (`stable-x86_64-pc-windows-gnu`, pinned in `rust\rust-toolchain.toml`) and zero external crates. Install Rust from [rustup.rs](https://rustup.rs) and run `rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal`.

| Command | What it does |
| --- | --- |
| `build.cmd` | Builds `build\vietype.exe` from `rust\` |
| `test.cmd` | Runs `rust\source-rules.ps1`, `tests\locked-rules.ps1`, and `cargo test --release` in `rust\` |
| `tests\live.ps1 capture`, `tray`, `real`, `hookloss`, `crash`, `update` | End-to-end tests that drive real windows on an idle PC (`tests/real-window/README.md` lists the parts) |

### macOS

The macOS app lives in `mac/` and links the shared `rust/` core crate with zero external crates. On a Mac with Xcode Command Line Tools and Rust `stable`:

| Command | What it does |
| --- | --- |
| `cd mac && cargo test --locked` | Runs the macOS unit tests |
| `cd mac && cargo clippy --locked --all-targets -- -D warnings` | Runs clippy with warnings denied |
| `mac/packaging/make-release.sh` | Builds the universal `.app` bundle and zip (see `mac/packaging/README.md` for signing and notarization) |

Comments in the code name items such as R1 or D2. They are ids from the maintainer's private plan and decision log.

The language tests are in `eval/`. `eval/m1/` holds the mixed Tatoeba set. Its locked half is scored once per release, and the tuning code never reads it.

## Licence

The code is under the MIT licence ([LICENSE](LICENSE)). The word tables inside the binaries come from wordfreq and Wiktionary under CC BY-SA 4.0, and [LICENSES.md](LICENSES.md) lists every outside source.

## Reporting a problem

Open an issue on this repository. Say whether you are on Windows or macOS, which app you typed in, what you typed, what came out, and the version from "Giới thiệu" in the menu. If the app stopped with an error, attach the crash report (`%LOCALAPPDATA%\vietype\crash.txt` on Windows, or `~/Library/Application Support/vietype/crash.txt` on macOS); it holds no typed text.
