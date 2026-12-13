# vietype 0.8.1

Unified Windows and macOS release. Both platforms share the 0.8.1 Rust typing engine and check
platform-specific release assets before showing an update prompt.

## Downloads and SHA-256

`vietype-v0.8.1.zip` (Windows) holds `vietype.exe` and `huong-dan.txt`. Unzip it into its own
folder, check the hash with `certutil -hashfile vietype.exe SHA256`, and double-click `vietype.exe`.

`vietype-mac-v0.8.1.zip` (macOS) holds `vietype.app` (universal arm64 and x86_64, macOS 13 or
later, Developer ID signed and notarized) and `huong-dan-mac.txt`. Check the hash with
`shasum -a 256 vietype-mac-v0.8.1.zip`, unzip it, and drag `vietype.app` into Applications.

```
FE84046AE8AF3AE6F64D2A797003858F5BFDE5BFE50D4240D054E7152868A55A  vietype-v0.8.1.zip
D75E6B02F39F8EDE1022E91235ED74378601B8BC9940D4284DB18AF6BD4C2C85  vietype.exe
4d6497624ec40d93275b8736644f16b45108d048f0bb6bfb667120738dd36e70  vietype-mac-v0.8.1.zip
2c9cd74bec3a2515eee82922b678cda2e72a4189b33d4f13f211f66c0b01f7f1  vietype.app/Contents/MacOS/vietype
```

## macOS changes (`vietype-mac-v0.8.1.zip`)

- Fixed a guaranteed crash on Intel Macs (`x86_64`) on first launch and when opening About by using
  `objc_msgSend_stret` for large struct returns.
- Fixed `objc::Bool` truthiness checks on `x86_64` to test `!= NO` instead of comparing against a
  single non-zero byte value.
- Made the signal handler image table lock-free and fixed multi-thread safety in `crash.rs`.
- Fixed CoreFoundation `Ax` `Drop` and timer leaks.
- Added runtime detection when Accessibility permission is revoked while vietype is running.
- Extended terminal password prompt detection to Ghostty, Warp, Kitty, Alacritty, WezTerm, Hyper,
  Tabby, and Rio, and handled `SecurityAgent` Touch ID prompts.
- Stopped `Ctrl+Shift+Click` from toggling Vietnamese and English mode.
- Bundled `huong-dan-mac.txt` inside `vietype-mac-v0.8.1.zip`.
- Fixed the Shortcuts window minimum width, layout, tab and `=` handling, and UTF-8 BOM parsing.
- Updated the About window to show update check status, allow selecting version text, and close on
  `Esc`.
- Updated the macOS update checker to require `--tlsv1.2`, link directly to the versioned release,
  and keep the last known update status while offline.

## Windows changes (`vietype-v0.8.1.zip`)

- Updated the update checker to verify that a release contains `vietype-v<version>.zip` so Windows
  and macOS releases do not trigger false update prompts, and kept the last known update status on
  transient network errors.
- Fixed a UTF-16 surrogate boundary off-by-one in `clean_expansion` when truncating shortcut
  expansions.
- Read the app version from `Cargo.toml` at compile time instead of a hardcoded constant.
