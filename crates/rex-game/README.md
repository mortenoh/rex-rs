# rex-game

The parts that every game in a [Rex](https://www.superlogical.com/rex) block needs:

- `Pace` runs frames at a fixed rate and skips frames after the machine was asleep.
- `Controllers` reads game controllers, with sticks and triggers, and tells which
  buttons are new since the last look.
- `Held` tracks which keys are held, also in clients that do not report key releases.
- `Capture` hides the pointer and captures the mouse, so that the view can follow it. A terminal cannot do that,
  so it works only on macOS, and only if the block runs on the Mac you are sitting at.
- `Speaker` plays the sound, with volume, mute and a choice of output device. It adjusts
  the sample rate slightly so that sound and video stay in sync.
- `view` draws the screen of a game as pixels, half blocks or letters.

`rex-emulator` uses all of them for console emulators.
