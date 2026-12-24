# Comparing with another emulator

An emulator can start every game and draw it correctly, and still be broken. In our
case the controller worked in menus but not in games, and no test noticed.

`compare.py` finds this kind of bug. It plays each game with the same input in our
emulator and in an established one, then scores how similar the picture and sound
are.

```sh
scripts/compare/compare.py all snes results.jsonl \
  --mine ../rex-snes/target/release/rex-snes \
  --core snes9x/libretro/snes9x_libretro.dylib --headers snes9x/libretro \
  --roms ~/roms/snes
```

- You need `uv`, a C compiler and a [libretro](https://www.libretro.com) core:
  Snes9x or bsnes for the SNES, Mesen for the NES. The cores are used only as a
  reference; our emulators contain none of their code.
- `all` resumes where it left off and prints the least similar games at the end. Add
  words to play only the games with one of them in their name.
- `sheet snes out.png 'zelda@600,1200'` shows both emulators side by side at the
  given frames.
- Recordings of the reference emulator are cached in `--work`, so later runs are
  faster.

Interpret low scores with care. In a fighting or racing game, a difference of a
single frame changes everything that follows, and even established emulators
disagree with each other. Look first at games that stay black, frozen or silent.
