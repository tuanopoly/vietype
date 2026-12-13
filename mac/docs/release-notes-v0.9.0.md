# vietype 0.9.0

Unified Windows and macOS release. Both apps run the same 0.9.0 Rust typing engine and use the
same setting names, so the new options below work the same way on both.

## Downloads and SHA-256

`vietype-v0.9.0.zip` (Windows) holds `vietype.exe` and `huong-dan.txt`. Unzip it into its own
folder, check the hash with `certutil -hashfile vietype.exe SHA256`, and double-click `vietype.exe`.

`vietype-mac-v0.9.0.zip` (macOS) holds `vietype.app` (universal arm64 and x86_64, macOS 13 or
later, Developer ID signed and notarized) and `huong-dan-mac.txt`. Check the hash with
`shasum -a 256 vietype-mac-v0.9.0.zip`, unzip it, and drag `vietype.app` into Applications.

`vietype-mac-v0.9.0.dmg` (macOS) is a disk image with the same notarized `vietype.app`, an
Applications link and `huong-dan-mac.txt`. The image is signed and notarized too. Open it and drag
`vietype.app` onto Applications. With Homebrew, one command installs it:
`brew install --cask tuanopoly/tap/vietype`.

On Windows, Scoop installs the same zip:
`scoop install https://raw.githubusercontent.com/tuanopoly/vietype/main/packaging/scoop/vietype.json`.
A WinGet package (`winget install tuanopoly.vietype`) is waiting for review by the winget-pkgs
maintainers.

```
BA476C18FC9F16F33BB0DBDF84F45951E6A62B62E5AA23142970FA52138F3EC7  vietype-v0.9.0.zip
DF477F9B17241B592006E968A54CBD224952C03539E425D86DE2711418DA8D89  vietype.exe
0256618fc4b6b13c43dbe4902460ef17360e18937c86ecedac4fdf6704412d2d  vietype-mac-v0.9.0.zip
f57e5180ae545ffac75f8e48f2ebd56a4f164e2b22448fbe5c72b169850d805c  vietype.app/Contents/MacOS/vietype
79f181711f6008d65d7c76a7d5475479a2236f34a1add6d34f0b7664a54938ed  vietype-mac-v0.9.0.dmg
```

## Words that always stay English

New menu item "Từ luôn giữ tiếng Anh...". Add an English or code word such as `list`, `host`,
`mix` or `hair` once, one word per line, and auto-detection keeps it English in any case, even in
the middle of a Vietnamese sentence. The words around it are still read as Vietnamese, so
`em hair tooi` gives `em hair tôi`. Tapping the flip key on a listed word still gives the
Vietnamese form once. The list holds up to 500 words and is used while "Tự nhận tiếng Anh và
tiếng Việt" is on.

## Hotkeys you can change

- "Phím bật/tắt tiếng Việt" switches the toggle key between `Ctrl+Shift` (the default) and
  `Alt+Z` on Windows, or `Control+Shift` and `Option+Z` on macOS. With `Alt+Z` or `Option+Z`
  chosen, `Ctrl+Shift` does nothing, Windows does not open the program's menu bar, and macOS types
  no `Ω`.
- "Phím đổi chữ vừa gõ" sets the flip key for the last word: double-tap `Shift` (the default),
  double-tap `Ctrl` (`Control` on macOS), or off. Double-tap `Ctrl` avoids the clash with Search
  Everywhere in JetBrains IDEs, which also opens on double `Shift`.

## Text shortcuts ("Gõ tắt")

- A shortcut follows the case you type: `ko` gives `không`, `Ko` gives `Không`, `KO` gives
  `KHÔNG`.
- "Gõ tắt cả khi tắt tiếng Việt" (off by default) expands shortcuts while Vietnamese is off too.
  Other keys still pass through untouched.
- The Windows shortcuts editor now has "Nhập từ file..." (merge a `.txt` or `.reg` file: a key
  already in the table is replaced, new keys are added up to 500), "Xuất ra file..." (save as
  `.txt` or `.reg`) and "Khôi phục mặc định", like the macOS Shortcuts window. Files in either
  format move between Windows and macOS. Nothing is saved until you click "Lưu".

## Privacy

The app still reads or writes no file of yours on its own. The one exception, on both platforms,
is the shortcuts editor: "Nhập từ file..." reads the file you pick and "Xuất ra file..." writes the
file you name, only when you click them. The word list is kept with the other settings
(`HKCU\Software\vietype` on Windows, `com.tuanopoly.vietype` on macOS).
