# rex-music

A music player for the [Rex](https://www.superlogical.com/rex) terminal, with a spectrum
drawn in real pixels.

It plays MP3, AAC and ALAC (`.m4a`), FLAC, Ogg Vorbis, WAV, AIFF and CAF files. Opus is not
supported yet.

## Install

```sh
cargo build --release -p rex-music
```

Add the program to `~/.config/rex/init.lua` with its full path, then run
`rex config reload`:

```lua
rex.plugin({ name = "demo.music", command = { "/path/to/rex-rs/target/release/rex-music" } })
```

Then open a folder:

```sh
rex block new --split=right demo.rust.music.default '{"path":"~/Music"}'
```

Nothing plays until you press Enter. After a restart of Rex, the player waits at the place
where it stopped.

The music goes on when you switch to another tab, and stops when you close the pane. It plays
on the machine that runs the block, which may not be the one you are sitting at.

## Keys

| Key | Action |
|---|---|
| Enter, or a second click | Play the selected file |
| Space, or a click on the title | Pause and go on |
| `n`, `b` | Next file, and back |
| Left and right, or a click on the bar | Go to another place in the file |
| `/` | Search by parts of the name |
| `-`, `+`, `m` | Volume, and mute |
| `s`, `r` | Shuffle, and repeat all or one |
| `o` | Next sound output |
| F5 | Look for files again |

## Options

| Option | Meaning |
|---|---|
| `path` | A folder, or a single file. The default is `~/Music`. |
| `play` | Start playing at once. |
| `shuffle` | Play in random order. |
| `output` | The name of a sound output. |
| `mute` | Never make any sound, for tests. |
| `theme` | The colors of the spectrum: `dark` or `light`. |

## Methods for scripts

`play`, `pause`, `next`, `previous`, `seek`, `set`, `open` and `status`. For example:

```sh
rex block call -b BLOCK play '{"name":"part of a name"}'
rex block call -b BLOCK set '{"volume":30,"repeat":"all"}'
```
