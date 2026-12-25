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
| [`rex-plot`](crates/rex-plot/README.md) | A chart block that scripts and agents can send data to |
| [`rex-data`](crates/rex-data/README.md) | A block that shows Parquet, CSV, JSON and DuckDB files as tables and charts |
| [`rex-map`](crates/rex-map/README.md) | A block that shows GeoJSON files as maps, colored by values |
| [`rex-music`](crates/rex-music/README.md) | A music player block with a spectrum |
| [`rex-shader`](crates/rex-shader/README.md) | A block that shows shaders while you write them |
| [`rex-git`](crates/rex-git/README.md) | A Git block in the style of lazygit |
| [`rex-docker`](crates/rex-docker/README.md) | A Docker block in the style of lazydocker |

Run the tests with `cargo test --workspace`. On Linux, install the ALSA and udev
development packages first (`libasound2-dev` and `libudev-dev` on Debian).

## License

Licensed under either MIT or Apache-2.0, at your option.
