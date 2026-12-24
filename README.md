# rex-rs

Rust libraries for building custom blocks for the
[Rex](https://www.superlogical.com/rex) terminal.

This is an unofficial project. It is not made or supported by the makers of Rex.

| Crate | Description |
|---|---|
| [`rex-block`](crates/rex-block/README.md) | Build custom blocks, and test them without a Rex server |
| [`rex-draw`](crates/rex-draw/README.md) | Draw shapes and charts as pixels |
| [`rex-audio`](crates/rex-audio/README.md) | Play sound from a block |
| [`rex-emulator`](crates/rex-emulator/README.md) | Shared code for running console emulators as Rex blocks |
| [`rex-plot`](crates/rex-plot/README.md) | A chart block that scripts and agents can send data to |

Run the tests with `cargo test --workspace`. On Linux, install the ALSA and udev
development packages first (`libasound2-dev` and `libudev-dev` on Debian).

## License

Licensed under either MIT or Apache-2.0, at your option.
