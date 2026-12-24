# rex-widgets

Widgets for [Rex](https://www.superlogical.com/rex) blocks that work with both the
keyboard and the mouse.

- `List` is a list you can search by typing, select in and click.
- `Table` shows rows and columns of any size. It asks only for the cells that are
  visible, so the data can stay in a file or a database.
- `Field` is a one-line text input, and `Editor` one with a cursor and several lines.
- `Rows` is a list with colors, and `View` a long text that can be scrolled and followed.
- `Panels` puts all of this together like lazygit does: panels with tabs on the left, a
  view on the right, and menus and questions on top. [`rex-git`](../rex-git) and
  [`rex-docker`](../rex-docker) are built with it.
- `Runner` runs the commands that the user asked for, one at a time, and can stop them.
- `ansi` turns the output of a program into colored lines.

A widget keeps track of its own selection and scroll position. Pass it the key and mouse
events, act on the `Action` it returns, and draw it:

```rust,ignore
fn event(&mut self, event: Event, cx: &mut Cx<'_>) {
    let action = match event {
        Event::Key(key) => self.list.key(&key),
        Event::Mouse(mouse) => self.list.mouse(mouse),
        _ => return,
    };
    if action == Action::Open {
        self.open(self.list.selected());
    }
    cx.redraw();
}

fn draw(&self, buffer: &mut Buffer) {
    self.list.draw(buffer, buffer.area);
}
```

The widgets use the colors of the terminal, so they fit dark and light themes.
