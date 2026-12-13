# assets (P1, P4)

Menu-bar indicator (P1): drawn in code in `src/menu.rs` (`Icon`), so there
are no image files to ship. `preview/` holds PNG renderings for review,
made with `vietype --previews assets/preview`: the icons (`icon-*`), a
light and a dark menu bar at 1x and 2x (`menubar-*`), every page of the
first-run guide (`guide-*`) and the About window (`about-*`), in light and
dark.

App icon (P4): `AppIcon.png` is the 1024 px master, drawn by
`packaging/make-icon.swift` from the Windows icon design. `build-app.sh`
makes `AppIcon.icns` from it.
