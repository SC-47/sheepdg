# Local changes to vt100 0.15.2

Source: [doy/vt100-rust at 4c9e5da](https://github.com/doy/vt100-rust/tree/4c9e5da3de10d838d792929f1691024d6bf59c85), MIT.

OSC 8 sets the active URI on the screen. Printed cells share that URI and expose it through `Cell::hyperlink()`. Erasing and overwriting update the metadata along with the cell contents. Sheepdg reads the metadata locally for mouse handling.

The OSC parser drops targets at vte's payload limits, where truncation is possible. A terminal soft reset clears the active URI before hc replaces the screen.

`Parser::restore_hyperlinks` carries missing URIs forward on matching cells after an attach repaint.
