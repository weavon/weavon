# Weavon Folio

Folio is the page and Purl is the thread. The crate draws both with Unicode
block characters. It has no dependencies.

## Command output

The build script runs the director and saves the changes between frames for
seven command events. Choose a `command::Motion`, pass elapsed seconds, the
drawing width and a `command::Palette` to `rows`, then pass the rows to
`FrameDiff::inline`. An empty frame clears the previous drawing.
`TerminalGuard::inline` resets the text style even when the drawing stops early.

The caller decides whether to draw, which output stream to use and when to
advance the frame. A command never needs to read terminal input. For a still
greeting call `Motion::Welcome.rows` with `command::DURATION_SECONDS`.

## Interactive sessions

Use `Director` with a `Folio` to run the full set of moves. A caller that opts
into mouse events or the alternate screen can use `TerminalGuard::new` to
restore the terminal on exit.
