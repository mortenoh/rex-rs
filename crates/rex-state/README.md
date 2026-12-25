# rex-state

Saves and restores the whole state of an emulated console. It has no dependencies.

List the fields of each type with the `state!` macro. The compiler refuses a list that
leaves out a field, so a new one cannot be forgotten:

```rust
use rex_state::{load, save, state};

#[derive(Default)]
struct Cpu {
    a: u8,
    pc: u16,
    speed: f64,
}
state!(Cpu { a, pc } skip { speed });

let mut cpu = Cpu { a: 7, pc: 0x8000, speed: 1.0 };
let saved = save(&mut cpu, b"the game");
cpu.a = 0;
load(&mut cpu, b"the game", &saved).unwrap();
assert_eq!(cpu.a, 7);
```

A state is loaded into a console that already has the same game, so the game itself is not
part of it. `load` refuses states of another game, states made before the fields changed,
and damaged files. If that happens, the console keeps its state.
