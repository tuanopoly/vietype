# vietype for macOS

vietype types Vietnamese on the Mac with Telex or VNI, and it tells English words from Vietnamese
ones on its own. Type `I like hats` and `em đi hát` in the same line and both come out right, with
no key to switch. It is a menu-bar app with no Dock icon, built from the same typing engine as
vietype 0.7.0 for Windows. The Vietnamese guide is `huong-dan-mac.txt`.

It runs on macOS 13 (Ventura) or later, on Apple silicon and Intel Macs (one universal app).
It has been tested on macOS 27 only.

## Install

With [Homebrew](https://brew.sh), one command installs vietype into Applications:

```
brew install --cask tuanopoly/tap/vietype
```

Then go to step 3. To install by hand:

1. Download `vietype-mac-v0.9.1.dmg` from the [Releases page](../../releases).
2. Open the disk image. Drag `vietype.app` onto the Applications link. (The release also has
   `vietype-mac-v0.9.1.zip` with the same app: open the zip and drag `vietype.app` into
   Applications.) Do not run it from Downloads: macOS ties the
   permission to the app where it is.
3. Open vietype from Applications. The release is signed with a Developer ID and notarized, so
   macOS asks once whether to open an app downloaded from the Internet. Click Open. If macOS says
   it cannot check the app, do not open it: it is not the release build.

An icon appears in the menu bar: `VI` in a filled box while Vietnamese is on, `EN` in an outlined
box while it is off. There is no Dock icon.

To check the download, run `shasum -a 256 ~/Downloads/vietype-mac-v0.9.1.dmg` (or the zip) and compare the
result with the SHA-256 in the release notes on the Releases page.

## Permission

vietype needs Accessibility, and only Accessibility, to see keys and edit text in other apps.
Until it has it, the menu-bar icon carries a warning triangle and the menu's first line is
"vietype chưa có quyền Trợ năng, chưa gõ được. Bấm để xem cách bật". On first start a window,
"vietype cần quyền Trợ năng để gõ", walks through it, with the buttons "Mở Cài đặt (Open
Settings)" and "Để sau (Later)".

1. Click "Mở Cài đặt (Open Settings)". It opens System Settings > Privacy & Security >
   Accessibility.
2. If macOS asks on its own whether vietype may control the computer with accessibility features,
   click Open System Settings, not Deny.
3. Turn on vietype. If it is not listed, click +, pick vietype in Applications, and click Open.

No restart is needed: within a few seconds the window says "Xong. vietype đã gõ được." and closes,
and the warning triangle goes away.

## Typing

- **Switch.** Press Control+Shift and release, or pick "Bật tiếng Việt (Control+Shift)" in the
  menu. The title shows `VI` (Vietnamese) or `EN` (English). "Phím bật/tắt" picks the key:
  Control+Shift (default) or Option+Z (Alt+Z on Windows). With Option+Z, Control+Shift does
  nothing, and Option+Z types no `Ω`.
- **English and Vietnamese detection** ("Tự nhận tiếng Anh và tiếng Việt", on by default). At the
  end of each word vietype keeps the Vietnamese result or puts back the keys you typed, from word
  frequencies and the language of the line: `anh test thwr` gives `anh test thử`.
- **Words that stay English** ("Từ luôn giữ tiếng Anh…", new in 0.9.0). A window with one word
  per line (`list`, `host`, `mix`): those words always keep the keys you typed, in any case. Tap
  the flip key twice to get the Vietnamese form once. Up to 500 words; "Lưu" (Cmd+S), "Hủy"
  (Esc), "Xóa hết". It works while detection is on.
- **Flip** ("Phím đổi chữ vừa gõ": "Shift hai lần", "Control hai lần" or "Tắt"). Tap Shift (or
  Control) twice to switch the last word between the Vietnamese result and the raw keys (`hair`
  and `hải`).
- **Per-app memory** ("Nhớ bật/tắt theo từng ứng dụng"). When you switch with Control+Shift or the
  menu, vietype remembers on or off for that app, by bundle id, and restores it when the app comes
  back to the front. An app you never switched keeps the current state. vietype's own windows use
  the state of the app you came from.
- **Text shortcuts** ("Gõ tắt", edited in "Sửa gõ tắt..."). `ko` becomes `không`, `dc` becomes
  `được`, `vn` becomes `Việt Nam`, at the end of a word only. Up to 500 entries. The "Sửa gõ tắt"
  window lists them as `key = text` lines; "Lưu" (Cmd+S) saves, "Hủy" (Esc) cancels, "Khôi phục
  mặc định" restores the six defaults, and an error names its line. While the caret is left of
  the `=`, vietype leaves your keys alone so you can type a key like `ddc`; right of it, Telex
  works as usual. The switch is "Gõ tắt" in the menu; the window's last line says when it is off.
  Shortcuts follow your capitals: `Ko` gives `Không`, `KO` gives `KHÔNG`. "Gõ tắt cả khi tắt
  tiếng Việt" (off by default) expands them while Vietnamese is off too.
- **Tone style** ("Đặt dấu kiểu mới (oà, uý)"): `hòa` or `hoà`.

Telex: `s f r x j` for sắc, huyền, hỏi, ngã, nặng, `z` removes the tone, `aa ee oo aw ow uw dd`
give `â ê ô ă ơ ư đ`. VNI: `1`-`5` for the tones, `0` removes it, `6` â ê ô, `7` ơ ư, `8` ă, `9` đ.

Turn off other Vietnamese input tools (EVKey, OpenKey, GoTiengViet) first. vietype works on top of
the ABC or U.S. layout (tested with ABC). If macOS's built-in Vietnamese keyboard (Telex, Simple
Telex, VNI, VIQR, or Vietnamese) is selected when vietype starts or when you turn Vietnamese on,
vietype switches macOS to ABC or U.S. for you. If you switch back to macOS's built-in Vietnamese
layout while vietype is running, vietype pauses itself so the two do not fight, and shows a
one-click "Bấm để chuyển sang ABC" line in the menu. Other languages (Japanese, Korean, Chinese)
are left alone.

### Shortcuts from Windows

Windows 0.7.0 has no export button; its shortcuts live in the registry. On the Windows PC run
`reg export HKCU\Software\vietype\Shortcuts go-tat.reg` in Command Prompt, copy `go-tat.reg` to the
Mac, and pick it with "Nhập từ file…" in "Sửa gõ tắt...". A key already on the Mac takes the
file's text, new keys are added, and nothing is saved until you click "Lưu". "Nhập từ file…" also
reads `key = text` text files. "Xuất ra file…" writes a `.txt` file, or a `.reg` file when the
name ends in `.reg`, which Windows can import with a double-click.

## Start at login and updates

- "Khởi động cùng macOS" opens vietype at login (a macOS login item, listed in System Settings >
  General > Login Items, called Login Items & Extensions on newer macOS). It works only when
  vietype runs from `vietype.app`. If you turned vietype off on that page, vietype says so and opens
  it.
- "Tự kiểm tra bản mới" (on by default): at most once a day vietype asks GitHub for the newest
  release: `GET https://api.github.com/repos/tuanopoly/vietype/releases/latest`, with the user
  agent `vietype` and no version or identifier. The first time it shows a notice and sends nothing
  for a day. Only a release with a `vietype-mac-v<version>.zip` file counts. When a newer one
  exists, an alert "Có bản vietype mới: <version>" says so once, with "Để sau" and "Mở trang tải
  về" (opens the release page); the menu then shows "Có bản vietype mới: <version>. Bấm để tải
  về", and "Giới thiệu" names it too. It downloads nothing and installs nothing. Untick the item
  and it makes no network request.

## Privacy

- Nothing you type leaves the Mac. vietype keeps only the word being typed, its raw keys and the
  last word in memory, and never writes a key press anywhere. A click, an arrow key or an app
  change drops them.
- The one network request is the update check above, and it can be turned off.
- Just before it edits a word, vietype asks the focused field through Accessibility what kind of
  field it is and reads a few characters before the caret, so that it does not delete the wrong
  text in a full field or when the screen differs from what it expects. It keeps none of it.
- For per-app memory it reads the front app's bundle id, never a window title.
- Settings live in `~/Library/Preferences/com.tuanopoly.vietype.plist`
  (`defaults read com.tuanopoly.vietype`): options, shortcuts, and bundle ids with on or off.
- If vietype crashes it writes `~/Library/Application Support/vietype/crash.txt`: the error kind,
  the source line and the stack as offsets, the app and macOS versions, the CPU, the time and how
  long it ran, never anything typed. The next start says once that it exists, with a button that
  shows it in Finder. The app sends it nowhere.
- Password fields: macOS hides their keys from every other app while Secure Input is on, so they
  arrive as typed. Tested in Safari and Chrome. For fields that do not turn Secure Input on,
  vietype asks the field before every edit and leaves the keys alone in a password field
  (`AXSecureTextField`) and in Terminal after a password prompt such as `Password:` (sudo, ssh).

## Troubleshooting

- **Typing stopped everywhere.** An app is holding Secure Input (a password field left open,
  Terminal's "Secure Keyboard Entry", some password managers), and macOS hides every key from
  vietype. When that lasts 3 seconds with no password field in front, the menu shows two lines at
  the top that name the app: "<App> đang khóa bàn phím (Secure Input), vietype tạm dừng" and
  "Đóng ô mật khẩu hoặc thoát <App> để gõ tiếp." They go away when the app lets go. Close the
  password field, untick Terminal > Secure Keyboard Entry, or quit the app.
- **Permission broke after an update.** In Privacy & Security > Accessibility, select vietype,
  click - to remove it, then + to add it again. vietype opens a window with these steps when it
  sees this.
- **After sleep, a screen lock or a user switch.** vietype reconnects by itself. If it does not
  type, quit and open it again.

## Uninstall

1. In the menu, untick "Khởi động cùng macOS", then pick "Thoát".
2. Move `vietype.app` from Applications to the Trash, or run `brew uninstall --cask vietype` if
   Homebrew installed it.
3. Remove vietype from Privacy & Security > Accessibility (select it, click -).
4. `defaults delete com.tuanopoly.vietype` removes the settings.
5. `rm -r ~/Library/Application\ Support/vietype` removes crash reports.

## Known limits

- In Safari and Chrome, Cmd+Z steps back through vietype's edits one at a time: after `tiếng`, it
  shows `tiêng`, then `tie`. An event tap cannot group them into one undo step. TextEdit undoes as
  usual.
- In a Chrome search field (`<input type=search>`), Cmd+Z can show a narrow filler space.
- If a Safari page falls 50 ms or more behind your typing, vietype leaves that word as typed rather
  than risk a wrong edit. It did not happen in testing.
- Detection gets about 99% of words right in tests, and words that are both English and
  Vietnamese (`hair`, `list`, `now`) can come out wrong mid-sentence. Tap Shift twice.
- Keys sent by other apps (on-screen keyboard, auto-type) go through Telex like your own.
- Tested in TextEdit, Notes, Terminal, Safari (textarea, text input, address bar) and Chrome
  (textarea, text input, address bar). In Notes, turn off macOS auto-correct if it rewrites
  Vietnamese words on space. Not tested in Mail, Messages, Zalo, Messenger, Telegram, Slack,
  Discord, Word or Firefox. Mail and other apps built on WebKit may have the edit race that Safari
  had before its fix.

## Reporting a problem

Open an issue on this repository. Say which app you typed in, what you typed, what came out, your
macOS version, and the version from "Giới thiệu" in the menu. If the app stopped with an error,
attach the crash report; it holds no typed text.
