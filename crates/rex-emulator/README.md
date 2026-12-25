# rex-emulator

Shared code for running console emulators as
[Rex](https://www.superlogical.com/rex) blocks. An emulator implements the
`Console` trait: load a game, run one frame with the given buttons held, and return
the picture and stereo sound. `rex_emulator::serve` provides everything else:

- a searchable list of the games in a folder and its subfolders, including zipped
  games
- video as real pixels, half blocks or text characters
- sound that stays in sync with the video, on the output device you choose
- keyboard, mouse and game controller input
- pause, reset and volume
- saved states: one per game, stored next to the battery saves, with undo
- rewind: hold B to go back up to five minutes
- battery saves, stored in `~/.local/share/NAME/saves` or in a folder under
  `REX_EMULATOR_SAVES`
- methods such as `play`, `press` and `status` for scripts and tests

An emulator whose state can be cloned can also implement `learn::Learner`.
`learn::run` then plays every game in a folder on its own, searches for screens it
has not seen before, and saves the inputs of the best run for each game.

To support saved states, implement `Console::state` with the `state!` macro of
[`rex-state`](../rex-state/README.md). `states::run` checks the result: it plays every game
in a folder, loads a state into a console that has just been switched on, and reports games
that do not continue in exactly the same way.

The crate contains no emulator and no games. See
[`testing`](../rex-block/src/testing.rs) in `rex-block` for how to test one.
