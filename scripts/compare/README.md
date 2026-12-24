# Comparing with another emulator

An emulator can start every game, draw well and still be wrong: a controller
that works only in menus went unseen here until a person played. `compare.py`
finds such faults. It plays each game twice with the same buttons, in ours and
in a well-known emulator, and says how alike the pictures and the sound are.

```sh
scripts/compare/compare.py all snes results.jsonl \
  --mine ../rex-snes/target/release/rex-snes \
  --core snes9x/libretro/snes9x_libretro.dylib --headers snes9x/libretro \
  --roms ~/roms/snes
```

- It needs `uv`, a C compiler, and a [libretro](https://www.libretro.com) core
  that you build or download: Snes9x and bsnes for the SNES, Mesen for the NES.
  Nothing of theirs is in our emulators; they are only the yardstick.
- `all` goes on where it stopped, and ends with the games that are least alike.
  Add words to play only the games with one of them in the name.
- `sheet snes out.png 'zelda@600,1200'` shows both at these frames.
- What the other one played is kept in `--work`, so a second round is quicker.

Read a low score with care. In a fight or a race a difference of one frame
changes all that follows, and the well-known emulators do not agree there
either. What stands out are games that stay black, still or silent.
