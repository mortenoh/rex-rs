# rex-game

The parts that every game in a [Rex](https://www.superlogical.com/rex) block needs:

- `Pace` runs frames at a fixed rate and skips frames after the machine was asleep.
- `Controllers` reads game controllers, with sticks and triggers, and tells which
  buttons are new since the last look.
- `Held` tracks which keys are held, also in clients that do not report key releases.
- `Speaker` plays the sound, with volume, mute and a choice of output device. It adjusts
  the sample rate slightly so that sound and video stay in sync.
- `view` draws the screen of a game as pixels, half blocks or letters.

`rex-emulator` uses all of them for console emulators.
