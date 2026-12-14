# vietype 0.9.1

Unified Windows and macOS release. macOS now handles Apple's built-in Vietnamese layouts automatically, both platforms type faster with lower word-end latency, and the macOS downloads are ~368 KB smaller.

## Downloads and SHA-256

`vietype-v0.9.1.zip` (Windows) holds `vietype.exe` and `huong-dan.txt`. Unzip it into its own folder, check the hash with `certutil -hashfile vietype.exe SHA256`, and double-click `vietype.exe`.

`vietype-mac-v0.9.1.dmg` (macOS) is a signed and notarized disk image with `vietype.app` (universal arm64 and x86_64, macOS 13 or later, Developer ID signed and notarized), an Applications link, and `huong-dan-mac.txt`. Open it and drag `vietype.app` onto Applications. With Homebrew, one command installs or upgrades it: `brew install --cask tuanopoly/tap/vietype`.

`vietype-mac-v0.9.1.zip` (macOS) holds the same notarized `vietype.app` and `huong-dan-mac.txt`. Check the hash with `shasum -a 256 vietype-mac-v0.9.1.zip`, unzip it, and drag `vietype.app` into Applications.

On Windows, Scoop installs the same zip: `scoop install https://raw.githubusercontent.com/tuanopoly/vietype/main/packaging/scoop/vietype.json`.

```
BC6829DD2EEBB72D0290EBA866466865524FF69535590E8958D06A7A82CB1EC6  vietype-v0.9.1.zip
380587FD67C38A4EFBB0121C83A79A8A029F2C374B2932F2A3843083A39EC6AA  vietype.exe
ec62c7827d69f07af8520b714a25dc7504a15d7141fd0fca99e84bb806be8664  vietype-mac-v0.9.1.zip
b848085c970bb31f9398fb16aba9079aefd7e63abbdde30c23dced20ed8c3b1d  vietype.app/Contents/MacOS/vietype
938b1b42f10b5209712c6387552803a44a2eaa6d1f491a298796e20fd760313a  vietype-mac-v0.9.1.dmg
```

## macOS: automatic handling of Apple's built-in Vietnamese keyboard

- When vietype starts (with Vietnamese on) or when you turn Vietnamese on with Control+Shift, Option+Z, or the menu, vietype checks the active macOS input source. If Apple's built-in Vietnamese keyboard (`Telex`, `Simple Telex`, `VNI`, `VIQR`, or legacy `Vietnamese`) is active, vietype switches macOS to `ABC` or `U.S.` (or another enabled ASCII layout) so the two do not fight.
- If you switch back to Apple's Vietnamese keyboard while vietype is already running, vietype pauses its typing hook instead of fighting in a loop, and shows a clickable line at the top of the menu ("Bấm để chuyển sang ABC") to switch back in one click.
- Other languages (Japanese, Korean, Chinese, and non-Vietnamese layouts) are never touched.
- `vietype --check` now prints the active macOS keyboard input source and conflict status.

## Faster typing engine and smaller downloads

- Word-end language detection is 2.7x faster (416 ns vs 1,124 ns in the mixed benchmark) and letter handling is 1.5x faster (59 ns vs 90 ns), with zero heap allocations on normal spacebar presses and the exact same accuracy across every eval set.
- The universal macOS app now stores `lang-data.bin.gz` once inside `Contents/Resources/` instead of embedding a copy in each CPU architecture slice, shrinking the `.dmg` from 2.12 MB to 1.75 MB and the `.zip` from 1.74 MB to 1.38 MB.
- `lang-data.bin.gz` uses tighter lossless deflate compression (368 KB vs 379 KB), shrinking `vietype.exe` to 950 KB.
