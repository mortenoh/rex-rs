# rex-rs

Rust libraries for building custom blocks for the
[Rex](https://www.superlogical.com/rex) terminal.

This is an unofficial project. It is not made or supported by the makers of Rex.

| Crate | Description |
|---|---|
| [`rex-block`](crates/rex-block/README.md) | Build custom blocks, and test them without a Rex server |
| [`rex-draw`](crates/rex-draw/README.md) | Draw shapes, charts and maps as pixels |
| [`rex-widgets`](crates/rex-widgets/README.md) | Lists, tables, text fields and panels for keyboard and mouse |
| [`rex-audio`](crates/rex-audio/README.md) | Play sound and music files from a block |
| [`rex-gpu`](crates/rex-gpu/README.md) | Run shaders on the GPU and get the pixels |
| [`rex-game`](crates/rex-game/README.md) | Frame timing, controllers, held keys and sound for games |
| [`rex-pointer`](crates/rex-pointer/README.md) | Hides and moves the pointer of macOS for `rex-game` |
| [`rex-emulator`](crates/rex-emulator/README.md) | Shared code for running console emulators as Rex blocks |
| [`rex-state`](crates/rex-state/README.md) | Saves and restores the whole state of an emulated console |
| [`rex-plot`](crates/rex-plot/README.md) | A chart block that scripts and agents can send data to |
| [`rex-data`](crates/rex-data/README.md) | A block that shows Parquet, CSV, JSON and DuckDB files as tables and charts |
| [`rex-map`](crates/rex-map/README.md) | A block that shows GeoJSON files as maps, colored by values |
| [`rex-music`](crates/rex-music/README.md) | A music player block with a spectrum |
| [`rex-shader`](crates/rex-shader/README.md) | A block that shows shaders while you write them |
| [`rex-git`](crates/rex-git/README.md) | A Git block in the style of lazygit |
| [`rex-docker`](crates/rex-docker/README.md) | A Docker block in the style of lazydocker |

## Build and run the blocks

You need Rex 1.1.0-preview.2 or later and Rust 1.100 or later. On Linux, also install the
ALSA and udev development packages (`libasound2-dev` and `libudev-dev` on Debian).

```sh
git clone https://github.com/mortenoh/rex-rs.git
cd rex-rs
cargo build --release
```

This puts all the blocks in `target/release`. To build only one, add `-p`, as in
`cargo build --release -p rex-git`.

Add the blocks you want to `~/.config/rex/init.lua`:

```lua
local blocks = "/path/to/rex-rs/target/release/"
for _, name in ipairs({ "plot", "data", "map", "music", "shader", "git", "docker" }) do
  rex.plugin({ name = "demo." .. name, command = { blocks .. "rex-" .. name } })
end
```

Load the configuration, then open a block:

```sh
rex config check
rex config reload
rex block new --split=right demo.rust.git.default "{\"path\":\"$PWD\"}"
```

The other blocks work the same way, as `demo.rust.NAME.default`. The README of each one
lists its options and keys.

After an update, build again, close the open panes of the block and restart its plugin:

```sh
rex api call server.plugin_restart '{"name":"demo.git"}'
```

If a block does not open, `rex block types` shows whether Rex knows it.

## Write your own block

Start with [`rex-block`](crates/rex-block/README.md), which has a complete example.

## Development

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Several emulators and games in other repositories use these crates through a relative path,
so clone those next to this folder.

## License

Licensed under either MIT or Apache-2.0, at your option.
