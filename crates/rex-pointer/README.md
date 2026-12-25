# rex-pointer

Hides and moves the pointer of macOS from a program in the background, such as a block.
[`rex-game`](../rex-game/README.md) uses it to capture the mouse. On other systems it does
nothing.

This is the only crate in the repository with `unsafe` code. It relies on two things that
Apple does not support:

- A private setting lets a program in the background control the pointer. If a version of
  macOS lacks it, `is_allowed` returns `false` and nothing here has any effect.
- After a program has moved the pointer, macOS ignores the mouse for a quarter of a second. A
  function that Apple advises against turns that off.
