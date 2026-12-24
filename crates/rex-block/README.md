# rex-block

Write block types for the [Rex](https://www.superlogical.com/rex) terminal server in Rust.

This is an unofficial library. It is not made or supported by the makers of Rex.

**It can break with any version of Rex.** Rex 1.1 is a preview, and its protocol
for plugins is not documented: what this library does was found by watching the
messages between a server and its plugins. It was tried on 1.1.0-preview.2, on
macOS.

## A block

```rust,no_run
use rex_block::ratatui::buffer::Buffer;
use rex_block::ratatui::style::Stylize;
use rex_block::ratatui::widgets::{Paragraph, Widget};
use rex_block::serde_json::Value;
use rex_block::{Block, Cx, Error, Plugin, Spec};

struct Hello;

impl Block for Hello {
    type Options = Value; // what a caller may choose
    type State = (); // what survives a restart

    fn spec() -> Spec {
        Spec::new("demo.rust.hello", "Hello", "Says hello from Rust.")
    }

    fn new(_: Value, _: Option<()>, _: &mut Cx<'_>) -> Result<Self, Error> {
        Ok(Self)
    }

    fn state(&self) {}

    fn draw(&self, buffer: &mut Buffer) {
        Paragraph::new("Hello from Rust".bold().green()).render(buffer.area, buffer);
    }
}

fn main() -> std::io::Result<()> {
    Plugin::new().block::<Hello>().serve()
}
```

A block draws into a [ratatui](https://ratatui.rs) buffer, so every ratatui widget
works. Add `call` for methods, `event` for keys, `wake` with `cx.wake_in(...)` for
a timer, and `picture` for real pixels.

## Run it

Build the program, and name it with its whole path in `~/.config/rex/init.lua`:

```lua
rex.plugin({ name = "demo.hello", command = { "/path/to/target/release/examples/hello" } })
```

Then:

```sh
rex config reload
rex block new demo.rust.hello.default
```

| Example | Shows |
| --- | --- |
| `hello` | The least a block can be |
| `counter` | Options, state, keys, methods and an action |
| `clock` | A timer |
| `runs` | Events from the session |
| `synth` | Sound, and a picture in pixels |

Sound plays on the machine where the server runs.

To see every message, set `REX_BLOCK_LOG` to the name of a file. It can hold what
you type into the block.

## Test it

`rex_block::testing` is a stand-in for Rex. A test opens a pane, types, clicks,
closes it and reads the screen, and no server is needed:

```rust,ignore
let rex = Rex::start(Plugin::new().block::<Counter>());
let pane = rex.open("demo.rust.counter", json!({"start": 3}));
pane.key("arrow_up");
pane.wait_for("4");
rex.restart();
pane.wait_for("4");
```

It speaks the protocol as it was seen, so try a block in Rex too.

## License

MIT or Apache-2.0, as you choose.
