# rex-rs

Rust for the [Rex](https://www.superlogical.com/rex) terminal. Unofficial: it is not
made or supported by the makers of Rex.

| Crate | What |
|---|---|
| [`rex-block`](crates/rex-block/README.md) | Write block types for Rex |
| [`rex-audio`](crates/rex-audio/README.md) | Sound, for games and all else |
| [`rex-emulator`](crates/rex-emulator/README.md) | What emulators that are blocks have in common |

`cargo test --workspace` runs the tests. On Linux, sound needs the development files
of ALSA (`libasound2-dev` on Debian).

## License

MIT or Apache-2.0, as you choose.
