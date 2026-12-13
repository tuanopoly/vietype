# vietype 0.8.0: first macOS release

The first version of vietype for the Mac. It uses the typing engine of vietype 0.7.0 for Windows,
so Telex, VNI, English and Vietnamese detection, the Shift-twice flip and the chat spellings
behave the same.

## Download

`vietype-mac-v0.8.0.zip` holds `vietype.app`: one universal app for Apple silicon and Intel Macs,
macOS 13 (Ventura) or later, signed with a Developer ID and notarized. Unzip it, drag
`vietype.app` into Applications, open it, and turn vietype on in System Settings > Privacy &
Security > Accessibility. That is the only permission it needs. The guide in Vietnamese is
`huong-dan-mac.txt`, the English one `README-mac.md`.

SHA-256:

```
31278de352b01bbd806eb9f453e1edb660c1fa12430a4ba13e2d2c8351ee1716  vietype-mac-v0.8.0.zip
1404d14ae9c232ba8b842ef9ddc702aea6a82a5ce82ebe05d0ddef98e04bd0d5  vietype-mac-v0.8.0/vietype.app/Contents/MacOS/vietype
```

## What it has

- A menu-bar app with no Dock icon. The icon is `VI` in a filled box while Vietnamese is on, `EN`
  in an outlined box while it is off, and gets a warning triangle while the Accessibility
  permission is missing.
- The Windows menu, in the same words: "Bật tiếng Việt (Control+Shift)", Telex, VNI, "Đặt dấu
  kiểu mới (oà, uý)", "Tự nhận tiếng Anh và tiếng Việt", "Bấm Shift hai lần để đổi chữ vừa gõ",
  "Nhớ bật/tắt theo từng ứng dụng", "Gõ tắt", "Sửa gõ tắt...", "Khởi động cùng macOS", "Tự kiểm
  tra bản mới", "Giới thiệu", "Thoát".
- A first-run window that walks through the Accessibility permission. Granting it works without a
  restart. When a grant breaks after an update, the window says to remove vietype from the list
  and add it again.
- Per-app on or off, by bundle id, as on Windows. Switching apps also ends the word being typed.
- Password fields: keys typed under Secure Input arrive as typed. For password fields that do not
  turn Secure Input on (`AXSecureTextField`) and for password prompts in Terminal (`sudo`, `ssh`),
  vietype leaves the keys alone.
- When another app holds Secure Input for 3 seconds with no password field in front, the menu
  names it: "<App> đang khóa bàn phím (Secure Input), vietype tạm dừng".
- The event tap is re-created after wake, screen unlock and a return to the user session, and when
  it stops getting keys.
- The "Sửa gõ tắt" window: the list as `key = text` lines, import of a Windows
  `reg export HKCU\Software\vietype\Shortcuts go-tat.reg` file or a text file, export to `.txt`
  or `.reg`. vietype leaves keys alone left of the `=` so a key like `ddc` can be typed.
- Start at login through a macOS login item.
- A daily update check, with a one-time notice before the first one; it can be turned off. Only a
  release with a `vietype-mac-v<version>.zip` file counts. A newer version shows once in an
  alert, then in the menu and in "Giới thiệu".
- Crash reports in `~/Library/Application Support/vietype/crash.txt`, never with typed text, told
  once on the next start.
- Settings in `~/Library/Preferences/com.tuanopoly.vietype.plist`, with the Windows names and
  defaults.

## Tests

Live suite, `live/run-suite.sh`, on the merged build (`final` at `d705c71`), macOS 27, 2026-12-13:

- 141 of 141 judged cases passed, in 367 s, in TextEdit, Terminal, Safari (textarea, text input,
  address bar) and Chrome (textarea, text input, address bar): Telex and VNI, fast typing at 10 ms
  per key, the flip, Control+Shift, a click or arrow inside a word, Caps Lock, a held key, password
  fields and full `maxlength` fields.
- New in this release: per-app on or off across TextEdit and Chrome, a word ended by an app
  switch, password fields in Safari and Chrome, a no-echo `Password:` prompt in Terminal, a long
  shortcut (`vt = vietype`) at the start of a document and mid-sentence, and the tap after a wake.
- Final text a median 13 ms after the last key (max 16 ms).
- The long-shortcut cases passed 36 of 36 over four runs.
- `cargo test`: 97 unit tests pass; `cargo clippy --all-targets -D warnings` is clean.
- The menu, the first-run window, About and the shortcuts window were checked on the built
  `vietype.app` through Accessibility (`live/results/final/CHECKS.md`).

## Known limits

- In Safari and Chrome, Cmd+Z steps back through vietype's edits one at a time.
- Tested in TextEdit, Notes, Terminal, Safari and Chrome only. Mail and other WebKit apps are not
  tested and may need the Safari fix.
- Built for macOS 13 or later, tested on macOS 27 only.
- Real sleep, screen lock and user switching were not tested live; the wake path was tested with a
  wake notice sent inside the app.
