# Local changes to vt100 0.18.1

Source: [doy/vt100-rust at fb0f54e](https://github.com/doy/vt100-rust/tree/fb0f54ec7222f4805f33cd3ca530229e0a0fe6ad), MIT.

OSC 8 sets the active URI on the screen. Printed cells share that URI and expose it through `Cell::hyperlink()`. Both cells of a wide character carry the same URI. Moving, erasing, and overwriting cells update the metadata along with the contents. Sheepdg reads the metadata locally for mouse handling.

Both vt100 and sheepdg use vte 0.15.0. The OSC handler rejoins semicolons in the URI and clears the active link when it receives 16 parameters or at least 1024 non-separator payload bytes, where vte may truncate the sequence. A terminal soft reset clears the active URI before hc replaces the screen.

The vendored manifest omits upstream's development dependencies. The repository's root lockfile resolves the dependencies used by sheepdg.
