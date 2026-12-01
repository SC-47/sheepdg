# Omarchy theme icon

`docs/icon/sheepdg.svg` is the one icon source: a full-bleed light grey
background (`#bg`) and the dog (`#mark`). `sheepdg-themed-icon` turns it
into a desktop icon in the active Omarchy theme's colors: it drops the
background, fills the dog with the theme's `icon_mark` (or `accent`) and
adds a hard shadow in `darker_background`.

Install the theme-set hook and run it once:

```bash
omarchy hook install theme-set contrib/omarchy/20-sheepdg-icon
contrib/omarchy/sheepdg-themed-icon
omarchy restart shell
```

The hook expects the checkout at `~/Repositories/sheepdg`; set
`SHEEPDG_REPO` otherwise. The icon is written to
`~/.local/share/icons/hicolor/scalable/apps/sheepdg.svg`, which the
`Icon=sheepdg` line of the desktop entry picks up.
