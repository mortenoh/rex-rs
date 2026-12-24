# rex-emulator

What emulators that are [Rex](https://www.superlogical.com/rex) blocks have in
common. An emulator implements the trait `Console`: load a game, run one frame with
these buttons held, give a picture and stereo sound. `rex_emulator::serve` does the
rest:

- a list of the games in a folder and below it, with search, also out of zip files
- the picture in pixels, half blocks or letters
- sound, in step with the picture, on the device of your choice
- keys, pause, reset, volume
- the memory that a cartridge keeps with a battery, in `~/.local/share/NAME/saves`,
  or in a folder below the one named by `REX_EMULATOR_SAVES`
- the methods `play`, `press` and `status`, for scripts and tests

An emulator that can also be copied while it runs may implement `learn::Learner`. The
program `learn::run` then plays all games of a folder by itself, looking for pictures
that it has not seen, and saves the buttons of the best run of each.

It knows no console and has no games.
