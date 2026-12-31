# vietype for macOS: architecture

vietype is a menu-bar app (no Dock icon) that rewrites keys in other apps
through a CGEventTap. Rust, zero external crates: raw FFI to system
frameworks and the Objective-C runtime only. The typing engine is the
Windows core, `vietype` (`../rust`), with `Composer`,
`LangModel`, `features`.

```
cargo build --release          # target/release/vietype
target/release/vietype         # the menu-bar app
target/release/vietype --check # permissions, process chain, tables
target/release/vietype [--telex|--vni] --dry-run "tieengs "
target/release/vietype [--telex|--vni] [--no-filler] [--no-ax] [--keys-only] [-v] --run
target/release/vietype --previews assets/preview   # PNGs of the icons, guide and About (P1)
target/release/vietype --render-shortcuts-window out.png   # the shortcuts window, + out-error.png (P3)
target/release/vietype --check-update          # one update request, prints the answer (P4)
vietype.app/Contents/MacOS/vietype --login-item status|on|off|test   # (P4, from the bundle)
target/release/vietype --crash-test panic|signal   # writes a crash report on purpose (P4)
packaging/build-app.sh && packaging/release-check.sh   # dist/vietype.app and the checks (P4)
```

`--run` is dev mode: the same app (NSApplication, menu-bar item, tap) with
settings kept in memory, so command-line options win and nothing is saved.
It exits at once if Accessibility is not granted. The live suite
(`live/run-suite.sh`) uses it. Use `RUSTUP_TOOLCHAIN=stable` for cargo.

## Modules

| File | What it does |
|---|---|
| `main.rs` | Argument parsing; dev modes (`--check`, `--dry-run`, `--run`, `--previews`, `--render-shortcuts-window`, `--check-update`, `--login-item`, `--crash-test`); no mode starts `app::run`. |
| `app.rs` | NSApplication (accessory policy), start-up order, single-instance lock, main-thread queue (`run_on_main`, `defer`), timers (`every`), the tap retry loop, state -> Hook wiring, the Secure Input holder -> menu listener, `quit`. |
| `state.rs` | The one app state (`AppState`), main thread only, with change listeners (`subscribe`) and `Changes` bits; per-app memory rules. |
| `settings.rs` | CFPreferences store (`com.tuanopoly.vietype`), key names and defaults mirroring Windows; `load`/`save` to and from `AppState`; typed get/set for other modules. |
| `objc.rs` | Objective-C runtime layer: `class`, `sel`, `msg0..msg4`, `nsstring`/`to_string`, `autoreleasepool`, `ClassDecl`, `action_target`. |
| `menu.rs` | NSStatusItem with the indicator icon (VI / EN / no permission, drawn in code), the menu, status lines, command handling; API for P2/P4 (see "The menu"). |
| `ffi.rs` | Raw CoreFoundation, CoreGraphics, HIServices, Carbon, libproc declarations. |
| `tap.rs` | The CGEventTap: events -> `Hook` -> posted edits. `start`, `is_running`, `is_enabled`, `with_hook`; health: `recreate`, `on_system`, `app_switched`, `recreated_count`, `reenabled_count`. |
| `hook.rs` | Platform-free key decisions (Composer, Ctrl+Shift, Shift-Shift, screen model, password fields, dry-run simulator). |
| `ax.rs` | Accessibility probe of the focused field (text before the caret, autocomplete, password fields and terminal prompts); the Safari replacement path; per-app warm-up. |
| `inject.rs` | Turns an edit into posted events (Safari selection path). |
| `input_source.rs` | macOS input source watch and auto-switch (`TISCopyCurrentKeyboardInputSource`, `TISSelectInputSource`): switches away from Apple's built-in Vietnamese layouts (`VietnameseIM`, `keylayout.Vietnamese`) to ABC/U.S. at launch or when Vietnamese is turned on; pauses the Hook (`source_paused`) and offers a one-click menu switch if the user picks Apple Vietnamese later. |
| `onboarding.rs` | First-run and permission guide (P1): `show_if_needed()`, `show()`; pure `Guide` logic. |
| `about.rs` | About window (P1): `show()`. |
| `ui.rs` | Small AppKit helpers (P1): flipped content view, labels, buttons, windows, `open_url`, `alert`, drawing to bitmaps and PNG. |
| `shortcuts_window.rs` | The "Sửa gõ tắt" window (P3): the list as `key = text` lines, Windows rules and limits, errors with line numbers, restore defaults, import (text or a Windows `reg export` file) and export (.txt or .reg); pauses the Hook while the caret is before a line's `=`. `open()`, `render_png()`. |
| `apps.rs` | Frontmost app (NSWorkspace activation), sleep/wake, screen lock and user switching -> `tap::on_system`, the secure-input holder watch. `start(on_change)`, `front()`, `FrontApp { bundle_id, name, pid }`. |
| `login_item.rs` | P4: start at login through `SMAppService.mainAppService` (macOS 13+, from vietype.app only): `is_enabled`, `set_enabled` (Err: text for the user), `status`, `open_settings`; dev flag `--login-item status\|on\|off\|test`. |
| `update.rs` | P4: the daily update check, Windows rules, `/usr/bin/curl` on a background thread; a version counts only with a `vietype-mac-v<v>.zip` asset. For P1: `available()`, `open_release_page()`, `status_text()`, and `publish_to_menu()` (the call site for `menu::set_update_available`). Dev flag `--check-update`. |
| `crash.rs` | P4: panic hook and fatal-signal handlers write `~/Library/Application Support/vietype/crash.txt` (no message, nothing typed); told once on the next start. Dev flag `--crash-test panic\|signal`. |
| `notice.rs` | P4: `alert` (NSAlert), `open_url`, `reveal` (Finder) for P4's modules. |
| `packaging/` | P4: `build-app.sh`, `sign.sh`, `notarize.sh`, `make-release.sh`, `release-check.sh`, `Info.plist`, `make-icon.swift`; see packaging/README.md. |
| `assets/` | `AppIcon.png` (P4) and `preview/` PNGs of every window and icon (P1, P3); see assets/README.md. |
| `docs/` | User guides (P5): `huong-dan-mac.txt` (Vietnamese, goes in the zip), `README-mac.md`, release notes. |
| `live/` | Live typing suite (`run-suite.sh`, `run.py`, `drv.swift`), `p3-ax.swift` (drives vietype's own windows through Accessibility) and reports (`p1-check.md`, `p3-check.md`, `results/*`). `a-*`/`b-*` are old experiment scripts that still name the old binary. |

Each module's file header says what it does and how it connects.

## Threading

- **Main thread only** for AppKit, `state`, `settings`, `menu`, the tap and
  the Hook. The tap's run-loop source, all timers and the main-thread queue
  are on the main run loop, in common modes (they fire while a menu is
  open or a modal window runs).
- Background threads (P4: update check) never touch state or AppKit: they
  send results with `app::run_on_main(f)` (`f: Send`).
- `app::defer(f)` (main thread, `f` need not be `Send`) runs `f` on a later
  run-loop turn. Use it from callbacks that must not re-enter: the tap
  callback, AppKit actions, menu items.

### Re-entrancy rules

1. `state::with(|s| ..)` borrows the state: never run a modal loop, open a
   window or call `update` inside it. Copy what you need out first.
2. `state::update` may be called from a listener: the nested change is
   delivered after the current round. Listeners get a snapshot.
3. `tap::with_hook` refuses to run inside the tap callback (it would alias
   the tap's `&mut` state). The callback reports Ctrl+Shift through its
   `on_toggle` function, which defers.
4. Menu actions are deferred (`menu_action` -> `app::defer`), so a command
   may open a modal window or quit.

## The tap and the run loop

```
[NSApp run]  (main CFRunLoop, common modes)
   |- CGEventTap source  -> tap.rs on_event -> Hook -> post events
   |      `- Ctrl+Shift -> on_toggle -> app::defer -> state::update(enabled)
   |- tap.rs timers: watch (1 s: re-enable, invalid port, deaf tap), AX warm-up (0.2 s, until warm)
   |- app.rs timers: tap retry (2 s, until it exists), tick (1 s: secure input, tap health)
   |- apps.rs: NSWorkspace / distributed notifications -> state (front app), tap (on_system,
   |      app_switched); timer: secure-input holder (1 s)
   `- app.rs queue source: run_on_main / defer jobs
state::update -> listeners: settings::save (saved parts), apply_to_hook (engine parts), menu::refresh
```

- `try_start_tap` builds a `Hook` from the state (method, options,
  shortcuts, language tables loaded once at start) and calls `tap::start`.
  While Accessibility permission is missing, the app skips tap creation,
  keeps running with its menu-bar item, sets `flags.no_permission` (the
  icon gets a warning triangle, label `vietype VI!`; a menu line calls
  `onboarding::show`) and retries every 2 s, so granting permission works
  without a restart.
- `VIETYPE_DENY_TAP_S=<n>` makes tap creation fail for the first n seconds:
  a test hook for the no-permission path.
- Both the app and `--run` take an exclusive lock on
  `~/Library/Application Support/vietype/vietype.lock`. A second copy
  exits so two taps cannot rewrite the same word. When `HOME` is missing,
  the app uses `/tmp/vietype-<uid>.lock`. If it cannot open the file, it
  starts without a lock.

## State

`AppState` (state.rs): settings `enabled`, `method`, `new_style`,
`auto_detect`, `flip_key`, `per_app`, `shortcuts_enabled`,
`password_check`, `update_check`, `shortcuts`, `apps` (lowercased bundle id
-> on); runtime `current_app`, `conflict_source_name` and `flags` (`no_permission`, `tap_running`,
`secure_input`, `secure_input_stuck` after 30 s, `tables_failed`, `conflict_source`).

`Changes`: `ENABLED`, `METHOD`, `OPTIONS` (the seven booleans), `SHORTCUTS`,
`APPS`, `CURRENT_APP`, `FLAGS`; `SAVED` = the first five.

`flags.secure_input_pid` (i32, 0 = none) and `AppState::secure_input_app`
(Option<String>) name the process holding Secure Input (P2, apps.rs); they
are set together, so a `FLAGS` change covers both. See "Input reliability
(P2)" below.

Per-app memory follows `features::AppStateTracker`: a user toggle (menu or
Ctrl+Shift) is recorded for `current_app` when `per_app` is on; when an app
comes to the front (`apps.rs` -> `AppState::app_activated`) its saved state
is restored.

## Settings keys

CFPreferences, application id `com.tuanopoly.vietype`
(`~/Library/Preferences/com.tuanopoly.vietype.plist`;
`defaults read com.tuanopoly.vietype`). Same names and defaults as the
Windows registry values under `HKCU\Software\vietype`. Booleans are stored
as booleans; Windows-style 0/1 numbers also read as booleans.

| Key | Type | Default | Owner / notes |
|---|---|---|---|
| `Enabled` | bool | true | state |
| `Method` | string | `telex` | `telex` or `vni` |
| `NewStyle` | bool | false | oà, uý |
| `AutoRestore` | bool | true | English/Vietnamese detection |
| `FlipKey` | bool | true | two Shift taps |
| `PerApp` | bool | true | remember per app |
| `ShortcutsEnabled` | bool | true | gõ tắt on |
| `PasswordCheck` | bool | true | P2: the password-field rule before every edit (see "Passwords"); not in the menu, like Windows' browser-only item it replaces |
| `UpdateCheck` | bool | true | P4 |
| `UpdateNotice` | bool | false | P4 |
| `UpdateLast` | int | - | P4: Unix seconds of the last check or notice (Windows: .NET ticks) |
| `UpdateResult` | int | - | P4: core encoding (0x56MMmmpp), 0 no answer, 1 newest release has no Mac build |
| `UpdateTold` | int | - | P4: the version already announced |
| `CrashTold` | int | - | Mac only, P4: mtime of the crash report already told |
| `Apps` | dict bundle id -> bool | {} | per-app memory (Windows: subkey `Apps`, exe -> DWORD) |
| `Shortcuts` | dict key -> text | the six defaults | absent: `features::default_shortcuts()` |
| `WelcomeShown` | bool | false | Mac only, P1 (first-run window) |
| `HadPermission` | bool | false | Mac only, P1: the tap ran once; missing permission after that means a broken grant |

`VIETYPE_SETTINGS_ID=com.tuanopoly.vietype.<name>` (test hook) keeps the
app's settings in that domain instead, so live checks never touch the real
ones. Remove it afterwards: `defaults delete com.tuanopoly.vietype.<name>`.

The app writes all saved keys on first run and the changed ones after
every change (`CFPreferencesAppSynchronize` each time). Other modules use
`settings::get_bool/set_bool/get_int/set_int/get_string/set_string` with a
`settings::keys` constant; add new keys there.

## The menu

Same choices and wording as the Windows tray menu where they apply, then
the macOS additions. Top to bottom (`menu::GROUPS`):

```
(status lines, each only when it applies, then a separator)
  vietype chưa có quyền Trợ năng, chưa gõ được. Bấm để xem cách bật   -> onboarding::show
  Đang bật <Telex> của macOS, vietype tạm dừng. Bấm để chuyển sang ABC -> app::switch_away_from_vietnamese_im
  <App> đang khóa bàn phím (Secure Input), vietype tạm dừng            (disabled)
  Đóng ô mật khẩu hoặc thoát <App> để gõ tiếp.                         (disabled)
  Có bản vietype mới: <ver>. Bấm để tải về                              -> opens the URL
Bật tiếng Việt (Control+Shift)
--
Telex · VNI
--
Đặt dấu kiểu mới (oà, uý) · Tự nhận tiếng Anh và tiếng Việt ·
Bấm Shift hai lần để đổi chữ vừa gõ · Nhớ bật/tắt theo từng ứng dụng ·
Gõ tắt · Sửa gõ tắt... (shortcuts_window::open)
--
Khởi động cùng macOS (login_item) · Tự kiểm tra bản mới (turning it on calls update::check_in_background)
--
Giới thiệu (about::show) · Thoát (Cmd+Q)
```

Check marks come from the state each time the menu opens; a choice
changes the state, and the settings listener saves it at once. Not
ported: "Để nguyên phím trong ô mật khẩu của trình duyệt" (see
`PasswordCheck`; macOS secure input already hides password keys).

Indicator (`menu::Icon`, template image drawn with AppKit at 1x and 2x,
24x16 pt; previews in `assets/preview/`): **VI** filled box with the
letters cut out (Vietnamese on), **EN** outlined box (off), outlined **VI**
plus a warning triangle (no permission, 37x16 pt). The button's
accessibility label is `vietype VI`, `vietype EN` or `vietype VI!`;
the tooltip follows the Windows tray tooltip.

API for other streams (main thread; from a background thread wrap the call
in `app::run_on_main`):

| Call | Who | Effect |
|---|---|---|
| `menu::set_update_available(version, url)` | P4 | Status line "Có bản vietype mới: <version>. Bấm để tải về" (opens `url`), tooltip note, About shows it with a Download button. Hidden while "Tự kiểm tra bản mới" is off. |
| `menu::clear_update_available()` | P4 | Removes it. |
| `menu::update_available() -> Option<(String, String)>` | any | The (version, url) set above. |
| `menu::set_secure_input_app(Some(name) \| None)` | app.rs | Names the app holding Secure Input. app.rs's FLAGS listener passes `state.secure_input_app` while `flags.secure_input_pid` is set. The two secure-input lines (and the tooltip) show while `secure_input_pid != 0`; without a name they say "Một ứng dụng". |
| `menu::refresh()` | any | Re-reads the state (listeners already call it on ENABLED, METHOD, OPTIONS, FLAGS). |
| `onboarding::show()` | any | Opens the guide on the page that fits the state. |

## Permissions (first-run guide)

`onboarding.rs` shows one window, Vietnamese first and English below:
**Welcome** on the first start when permission is already there;
**Permission** whenever the tap cannot start; **Relist** when it cannot
start although it ran before (`HadPermission`), the usual result of an
update that changed the app's signature: the list shows vietype switched
on but macOS no longer trusts it, so the steps say remove it (−) and add
it again (+). The button calls `AXIsProcessTrustedWithOptions` with the
prompt on (once per run) and opens
`x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility`.
Every second the guide reads `AXIsProcessTrusted` and the tap state; when
the tap runs (app.rs retries every 2 s, no restart) it shows **Done** for
4 s and closes. If nothing happens 40 s after the button, it points at the
remove-and-add fix. A permission lost while running reopens the guide.

Only Accessibility is needed, not Input Monitoring. Evidence (2026-12-13,
macOS 27, `TapProbe.app`, an ad-hoc signed bundle launched with `open` so
it is its own TCC client with no grants): `CGEventTapCreate` returned NULL
for every active tap (`kCGEventTapOptionDefault`: keys, keys+mouse, mouse
only), while listen-only taps were created. tccd logged
`Notifying for access kTCCServicePostEvent` for the active tap (requested
by WindowServer; PostEvent is the Accessibility list) and
`kTCCServiceListenEvent` (Input Monitoring) only for the listen-only tap.
vietype's tap is active. macOS also shows its own "would like to control
this computer using accessibility features" dialog the first time an
active tap is refused (universalAccessAuthWarn adds the app to the list,
switched off); the guide tells friends to press Open System Settings there,
not Deny. Not tested: a client with Accessibility but no Input Monitoring
(that needs a System Settings change); every process here that has
Accessibility also has Input Monitoring.

## objc layer: pitfalls

- `msgN::<R, A..>` casts `objc_msgSend` to exactly the types you give. A
  wrong type is silent garbage or a crash: CGFloat is `f64`, NSInteger
  `isize`, NSUInteger `usize`, BOOL `objc::Bool` (i8). Annotate `R`
  explicitly (`msg0::<()>`, `let x: Id = msg0(..)`).
- NSRect returns: `msg0_rect` (x86_64 needs `objc_msgSend_stret`). Passing
  structs as arguments is fine.
- Ownership: `alloc/init/new/copy` are +1, keep or `release`; anything else
  is autoreleased. Code outside the run loop (tests, start-up before
  `[NSApp run]`, loops) wraps in `objc::autoreleasepool`.
- AppKit holds targets and delegates weakly. `action_target(closure)`
  objects live forever: make one per control, once, not per refresh.
- Never let a panic unwind into Objective-C: every `extern "C"` method or
  callback catches panics (`action_target` does it for you).
- Class names are process-global: prefix with `Vietype` and check
  `ClassDecl::new` for `None` (already registered).
- An accessory app's windows do not take focus by themselves: call
  `[NSApp activateIgnoringOtherApps:YES]` before showing one, and the tap
  sees keys typed into our own windows (see shortcuts_window.rs).
- No blocks: observe notifications with a target object
  (`addObserver:selector:name:object:`) built with `ClassDecl`.

## Integration (the `final` merge)

The five streams were built in parallel from `foundation` and merged in the
order P2, P1, P3, P4, P5. Where they meet:

- **Update check -> menu.** `update::publish_to_menu()` (after every check
  and when the check is turned on) calls `menu::set_update_available(version,
  update::RELEASE_PAGE)` or `menu::clear_update_available()`. The menu line,
  the tooltip note and About's Download button follow; they hide while
  "Tự kiểm tra bản mới" is off.
- **Secure Input -> menu.** apps.rs sets `flags.secure_input_pid` and
  `secure_input_app` when another process has held Secure Input for 3 s
  with no password field focused (vietype sees no keys at all). app.rs's
  listener hands the name to `menu::set_secure_input_app`; the two lines say
  the app is locking the keyboard (Secure Input) rather than "holding a
  password field", since Terminal's Secure Keyboard Entry and stuck apps
  have no password field. A focused password field alone shows no line: that
  is Secure Input doing its job. When the IORegistry names vietype's own pid
  (seen when the holder has no window and a vietype window is in front),
  the name is left out and the lines say "Một ứng dụng"
  (`apps::named_holder`). `flags.secure_input_stuck` (30 s) stays in
  the state but no longer drives the menu.
- **Permission facts.** The guide, the docs and the error texts say
  Accessibility only (see "Permissions").
- **Version.** `Cargo.toml` 0.8.0 is the one source: `app::VERSION` (About,
  update check, crash report) and `build-app.sh` writes it into the bundle's
  Info.plist (`packaging/Info.plist` also says 0.8.0; release-check.sh
  compares them).
- **Shortcuts on/off.** Only the menu has the switch ("Gõ tắt", like the
  Windows tray). The shortcuts window's count line says when it is off and
  redraws on an OPTIONS change while it shows the count.
- **Per-app memory and our own windows.** apps.rs never reports vietype
  itself, so opening "Sửa gõ tắt" (or the guide, About) changes no per-app
  state, and the Hook pause before `=` is a Hook-only switch that the
  per-app restore cannot undo: a state change while paused is re-paused by
  the window's listener, and leaving the window gives the Hook the state's
  value. A Ctrl+Shift in the window is recorded for the app the user came
  from (as on Windows).

## File ownership (parallel workstreams)

| Stream | Owns (free to change) |
|---|---|
| P1 menu and onboarding | `src/menu.rs`, `src/onboarding.rs`, `src/about.rs`, `src/ui.rs`, menu-bar icons and previews under `assets/` |
| P2 input reliability | `src/tap.rs`, `src/hook.rs`, `src/ax.rs`, `src/inject.rs`, `src/apps.rs`, `live/` |
| P3 shortcuts window | `src/shortcuts_window.rs` |
| P4 packaging and system | `packaging/` (incl. `packaging/Info.plist`), `src/login_item.rs`, `src/update.rs`, `src/crash.rs`, the app icon (`assets/AppIcon*`) |
| P5 docs | `docs/` |

Shared files: `src/main.rs`, `src/app.rs`, `src/state.rs`, `src/settings.rs`,
`src/objc.rs`, `src/ffi.rs`, `Cargo.toml`, `ARCHITECTURE.md`. Change them
only by small, separate additions so parallel branches merge cleanly:

- **ffi.rs**: add new `extern` blocks at the end of the file, in a section
  headed by your stream (`// ---- P2: ...`). Do not reorder or edit existing
  declarations. Module-private FFI may also stay in your own file (ax.rs
  does this).
- **objc.rs**: add helpers at the end, with a test if testable without a
  window server. Do not change existing signatures.
- **settings.rs**: add a `keys::` constant (with a doc comment: type,
  default, owner) and, if it is part of `AppState`, one line each in `load`
  and `save`.
- **state.rs**: add fields to `AppState` / `Flags` with their defaults; do
  not repurpose existing ones. A new `Changes` bit goes at the next free bit;
  update `all()`/`SAVED`.
- **app.rs**: one call per stream at the marked start-up step (`run`), or one
  listener. Keep the start-up order documented in its header.
- **main.rs**: new `mod` lines (alphabetical) and new dev flags only.
- **Cargo.toml**: no dependencies (zero crates). Version and metadata: P4.
- **ARCHITECTURE.md**: edit your own stream's rows; add sections rather
  than rewriting others'.

Expected touches: P1 uses `WelcomeShown` (exists) and may add a key; P2
adds `ffi.rs` declarations and may add `Flags`; P3 may add an objc helper;
P4 keeps the update keys' logic in `update.rs` and sets the version in
`Cargo.toml` (and `packaging/Info.plist`).

## Input reliability (P2)

### State for the menu (P1)

| Field | Meaning | Menu |
|---|---|---|
| `flags.secure_input` | Secure Event Input is on right now (app.rs tick). Normal while a password field has focus. | none |
| `flags.secure_input_stuck` | on for 30 s or more (app.rs). | none |
| `flags.secure_input_pid` + `secure_input_app` | Some app has held Secure Input for `apps::SECURE_HELD_S` (3 s) while the focused element is **not** a password field: vietype sees no keys at all. Cleared when it ends. The pid comes from the IORegistry (`IOConsoleUsers` -> `kCGSSessionSecureInputPID`, read in process at most once a second, only while Secure Input is on). | "<app> đang khóa bàn phím (Secure Input), vietype tạm dừng" and "Đóng ô mật khẩu hoặc thoát <app> để gõ tiếp." (e.g. `loginwindow`, `Terminal` with Secure Keyboard Entry, a password manager) |
| `tap::recreated_count()` / `tap::reenabled_count()` | how often the tap was re-created / re-enabled | diagnostics |

`apps::front()` gives the last reported frontmost app.

### Per-app EN/VI

`apps.rs` observes `NSWorkspaceDidActivateApplicationNotification` (an
`objc::action_target` observer) and reports every frontmost app except
vietype itself (own pid or bundle id: its windows keep the per-app state with
the app the user came from). Each bundle id is its own app (an unbundled tool:
its executable name). Rules are the Windows `AppStateTracker` ones, already in
`state.rs`: a user toggle (menu, Ctrl+Shift) is saved for `current_app` when
`PerApp` is on; an app with a saved state gets it back when it comes to the
front. An app with no saved state keeps the current setting. The first key
or the activation notification resets the composer, whichever arrives first.
A late notification leaves the new word intact. If Vietnamese typing or
English shortcuts are active, `Ax::warm_app` opens the Accessibility
connection ahead of the first edit. It uses the same 30 ms timeout per
message as the keyboard hook.

After a click or a cursor move, the hook asks what comes before the caret.
It can reopen a word for a tone correction or suppress shortcut expansion
inside a longer token. The field probe groups its requests for the role,
subrole and selection, then reads the text it needs. A missing attribute
and an app that timed out require different handling. A Safari request
that fails within 10 ms gets one retry. If the page never answers, the
hook leaves the key as typed. If Safari times out while selecting text,
the hook skips the backspaces and checks the caret again on the next word.

### Passwords (`PasswordCheck`)

- Native secure fields (NSSecureTextField, and web password inputs in Safari
  and Chrome) turn Secure Event Input on: macOS hides those keys from every
  event tap, whatever the setting.
- With `PasswordCheck` on by default, the hook checks for an
  `AXSecureTextField` role or subrole and for terminal prompts. It checks
  when reading the caret after a move and before every edit, including
  flips and shortcut expansions. For insertions it asks for the role and
  subrole alone unless the field can contain a terminal prompt.
  On detection, it clears both text buffers
  and passes the remaining keys in the word through without recording them.
  Turning off `PasswordCheck` leaves macOS Secure Input in effect.
- **Terminal rule** (Terminal, iTerm2, any `AXTerminalTextArea`), for `sudo`,
  `su`, `ssh`, `git` and other prompts while Secure Keyboard Entry is off:
  the probe reads the line before the caret (up to `ax::PROMPT_TAIL` = 80
  characters) and `ax::terminal_prompt` says yes when it ends, after trailing
  blanks, with `:` and contains password, passphrase, passcode, mật khẩu or
  the word PIN. Programs that ask for a password do not echo it, so the caret
  stays right after the prompt while the user types; once visible text
  follows a prompt it is not secret and the rule stops. Measured in the live
  suite (`terminal-pw`: a no-echo `Password:` prompt).
- With `--no-ax` there is no probe, so no password rule (Secure Input only).

### Tap health

- The callback and the one-second timer check permission before enabling
  a disabled tap. The timer recreates an invalid port. If permission is
  revoked or creation fails, vietype releases the old port and forgets the
  word. Once permission returns, the app tries to create a fresh tap.
- Deaf tap (enabled but no keys): the watch compares
  `CGEventSourceSecondsSinceLastEventType(HIDSystemState, keyDown)` with the
  tap's last key-down; a key the system saw less than 5 s ago that the tap
  missed by more than 2 s re-creates the tap, with a backoff (10 s, doubling,
  at most 5 min). Not while Secure Input is on, or for 8 s after it (or a user
  switch): those hide keys from every tap.
- Sleep/wake, screens wake, screen lock/unlock, fast user switching (apps.rs:
  NSWorkspace notifications, and `com.apple.screenIsLocked/Unlocked` through
  `CFNotificationCenter` with immediate delivery, since an accessory app is
  never active): `tap::on_system` forgets the word, and after wake, unlock and
  a return to the session re-creates the tap. `VIETYPE_FAKE_WAKE_S=<n>` posts a
  wake notification inside our own process (the live suite's `wake` pass).
- Test hook: `VIETYPE_TEST_SHORTCUTS="vt=vietype;..."` adds shortcuts in the
  dry run and the tap (`hook::with_test_shortcuts`; app.rs applies the
  state's map through `Hook::set_shortcuts`), for the suite's long-shortcut
  cases. Nothing is saved.

### Not done: other WebKit apps

The Safari single-event path stays limited to Safari and Safari Technology
Preview. Other WKWebView apps on this Mac are Mail and Notes, which hold the
user's data and may not be typed into; no other WebKit text field could be
tested safely, so there is no evidence for widening it.

## Shortcuts window (P3)

`shortcuts_window.rs` (its header has the details): one window, the list
as `key = text` lines with the Windows rules and limits
(`features::is_shortcut_key`, `MAX_SHORTCUT_KEY`, `MAX_EXPANSION`,
`MAX_SHORTCUTS` = 500), errors in Vietnamese and English that name and
select the line. Buttons "Khôi phục mặc định", "Nhập từ file…", "Xuất ra
file…", "Hủy", "Lưu"; Cmd+S, Esc, Cmd+W and the edit keys handled by the
window (an accessory app has no Edit menu). Import reads a text file in the
same format or what `reg export HKCU\Software\vietype\Shortcuts go-tat.reg`
writes on Windows (UTF-16 LE or UTF-8, REGEDIT4 or version 5.00); a key
already in the list takes the file's text. Both clients use
`vietype::shortcut_text` for file parsing and export. A full list still
accepts updates and reports how many new entries it skipped. Export writes `.txt` (UTF-8) or
`.reg` (UTF-16 LE, Windows can import it). Saving is
`state::update(|s| s.shortcuts = map)`; the settings listener and
`apply_to_hook` take it from there. The Hook pause before `=` is described
in the file header and in "Integration"; evidence in `live/p3-check.md`.

## Packaging and system (P4)

See `packaging/README.md` for the bundle, signing, notarization and the
release checks. In short: `build-app.sh` makes a universal (arm64 +
x86_64) `dist/vietype.app` with minimum macOS 13.0 (`SMAppService` needs
it), signed with a Developer ID when one is in the keychain, ad-hoc
otherwise; `notarize.sh` and `make-release.sh` need the Developer ID.
`login_item.rs` (SMAppService main app), `update.rs` (daily check, see
"Integration"), `crash.rs` (`~/Library/Application Support/vietype/crash.txt`,
told once on the next start) and `notice.rs` (alerts, Finder, URLs) are the
system pieces.

Turning off update checks or quitting cancels the pending request and stops
its curl process. Only the current request can update the menu. Both clients
use `vietype::update_check` to read release tags and match platform assets.
