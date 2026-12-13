# packaging (P4)

How vietype.app is built, signed, notarized and zipped for friends. All
scripts run from any folder and need only the tools that come with macOS and
Xcode. Output goes to `dist/` (ignored by git).

```
packaging/build-app.sh        # dist/vietype.app, universal, signed (Developer ID or ad-hoc)
packaging/notarize.sh         # Apple notarization + staple + Gatekeeper check (Developer ID only)
packaging/make-release.sh     # dist/vietype-mac-v<version>.zip + dist/SHA256SUMS (refuses unless notarized)
packaging/make-release.sh --unsigned-test   # a test zip of any build, never a release
packaging/make-dmg.sh         # dist/vietype-mac-v<version>.dmg, signed, notarized, stapled (after the zip)
packaging/release-check.sh    # tests, clippy, build, every check below, the zip
packaging/release-check.sh --no-build       # the same on the app as it is (after notarize.sh)
swift packaging/make-icon.swift assets/AppIcon.png   # redraws the icon master (rarely)
```

## The bundle

```
vietype.app/Contents/
  Info.plist            from packaging/Info.plist, versions from Cargo.toml
  PkgInfo
  MacOS/vietype         one Mach-O with arm64 and x86_64 (lipo), macOS 13.0+, stripped
  Resources/AppIcon.icns
  _CodeSignature/
```

- Bundle id `com.tuanopoly.vietype` (the same as the settings domain).
- `LSUIElement` true: no Dock icon.
- `LSMinimumSystemVersion` 13.0, and the binary is linked with
  `MACOSX_DEPLOYMENT_TARGET=13.0`: "Khởi động cùng macOS" uses
  `SMAppService`, which macOS 13 brought.
- The version is `version` in `Cargo.toml` (now 0.8.0); `app::VERSION`, the
  update check and the crash report all read it from there.
- The icon is drawn by `make-icon.swift` from the Windows design (a red
  rounded square, a white bold V) at 1024 px on the macOS icon grid, kept as
  `assets/AppIcon.png`. `build-app.sh` makes every size with `sips` and the
  `.icns` with `iconutil`.
- `dist/vietype.app.dSYM` holds the symbols (see "Crash reports"). It is not
  in the zip; `make-release.sh` zips it next to the release so it can be kept.

## One-time steps for Developer ID and notarization

Without them every build is signed ad-hoc: it runs on this Mac, but on a
friend's Mac Gatekeeper blocks it (they would need right-click > Open, or
System Settings > Privacy & Security > Open Anyway), and macOS asks for
Accessibility again after every new build because an ad-hoc signature
changes each time. A Developer ID signature stays the same across versions,
so an update keeps the Accessibility permission.

1. Join the Apple Developer Program with your Apple Account
   (developer.apple.com/programs, paid yearly). Only the account holder can
   create a Developer ID certificate.
2. Xcode > Settings > Accounts: add the Apple Account, select the team,
   "Manage Certificates...", "+", "Developer ID Application".
3. Check: `security find-identity -v -p codesigning` lists
   `Developer ID Application: <name> (<TEAMID>)`. `sign.sh` picks it up by
   itself (or set `VIETYPE_SIGN_IDENTITY` to the full name).
4. At account.apple.com > Sign-In and Security > App-Specific Passwords,
   make a password for notarization.
5. In Terminal:
   `xcrun notarytool store-credentials vietype --apple-id <Apple Account email> --team-id <TEAMID>`.
   It asks for that password and keeps it in the login keychain under the
   profile name `vietype`. No script here asks for or stores a password.

`notarize.sh` prints these steps when the certificate or the profile is
missing. It looks for the profile in the keychain by notarytool's item
names; if that check is wrong on some macOS, `VIETYPE_SKIP_PROFILE_CHECK=1`
skips it.

## Making a release

```
packaging/build-app.sh          # signs with the Developer ID (needs network for the timestamp)
packaging/notarize.sh           # a few minutes; staples the ticket
packaging/release-check.sh --no-build
```

`release-check.sh` then writes `dist/vietype-mac-v<version>.zip` and its
line in `dist/SHA256SUMS` (the zip and the binary inside it). Upload the zip
to the GitHub release `v<version>` under exactly that name: the update check
counts a release as a Mac update only when it has an asset named
`vietype-mac-v<version>.zip`. A release without it stays invisible to Mac
users, so the Windows and Mac versions can move at their own pace. Put the
two SHA-256 lines in the release notes.

Then `packaging/make-dmg.sh` makes `dist/vietype-mac-v<version>.dmg` from the
same `dist/vietype.app` (it never rebuilds, so the binary matches the zip's),
signs, notarizes and staples the image, and adds its line to
`dist/SHA256SUMS`. Upload it to the same release and add its SHA-256 to the
notes. The Homebrew cask in `tuanopoly/homebrew-tap` (`Casks/vietype.rb`)
installs from this disk image: for a new version, set its `version` and
`sha256` and push. The update check ignores the `.dmg`; it still looks for
the zip.

The checks (`release-check.sh`): no uncommitted change; `cargo test`;
`cargo clippy --all-targets -D warnings`; the build; `lipo -archs` has arm64
and x86_64, each with minos 13.0; only system libraries linked; Info.plist
values (bundle id, both versions = Cargo.toml, LSUIElement, minimum
version, executable, icon, copyright); `codesign --verify --deep --strict`;
the signing state (Developer ID, hardened runtime, stapled, Gatekeeper's
`source=Notarized Developer ID`); a dry run of the binary as arm64, and as
x86_64 when Rosetta is installed; the zip's checksum and that the app in it
is the same binary and verifies.

## Start at login

`src/login_item.rs`: `SMAppService.mainAppService` register / unregister /
status. It works only when vietype runs from `vietype.app`; a bare binary
gets a message instead. macOS shows its own "login item added"
notification, and lists vietype in System Settings > General > Login Items.
If the user turned it off there, turning it on opens that page and says why.
From a shell: `vietype.app/Contents/MacOS/vietype --login-item status|on|off|test`
(`test` registers and unregisters at once).

## Update check

`src/update.rs`, the same rules as Windows: on by default, a one-time
notice first (no request that day), then at most one request a day, never
in the first two minutes after start. The request is
`GET https://api.github.com/repos/tuanopoly/vietype/releases/latest` with
`User-Agent: vietype` and `Accept: application/vnd.github+json`, run by
`/usr/bin/curl -q` on a background thread (10 s to connect, 20 s in all,
killed after 25 s). It sends no version, no identifier, nothing typed. The
answer counts only if the release has a `vietype-mac-v<version>.zip` asset.
A newer version is announced once in an alert ("Để sau" / "Mở trang tải
về") and offered by `update::available()` for the menu; choosing it opens
`https://github.com/tuanopoly/vietype/releases/latest`. vietype downloads
and installs nothing. `vietype --check-update` sends one request and prints
the answer without saving anything.

## Crash reports

`src/crash.rs` writes `~/Library/Application Support/vietype/crash.txt` on a
panic or a fatal signal: app and macOS versions, CPU, the binary's UUID, the
time, how long it ran, what happened, the thread, the panic's source line,
and the stack as image + offset. Never the panic message and never anything
typed. Nothing is sent. On the next start the app says once that a report
exists and offers to show it in Finder. `vietype --crash-test panic|signal`
writes one on purpose.

To turn offsets into function names, use the dSYM of the same build (its
UUID is in the report's `image:` line; `dwarfdump --uuid` shows the dSYM's):

```
atos -arch arm64 -o vietype.app.dSYM -l 0x100000000 0x100000000+<offset> ...
# e.g. "at vietype +0x2a06c" -> atos -arch arm64 -o vietype.app.dSYM -l 0x100000000 0x10002a06c
```

Use `-arch x86_64` when the report says `process x86_64`.
