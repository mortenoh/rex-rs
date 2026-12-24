# rex-docker

A Docker block for the [Rex](https://www.superlogical.com/rex) terminal, in the style of
[lazydocker](https://github.com/jesseduffield/lazydocker). It shows containers, Compose
projects, images, volumes and networks next to each other, and follows the log of the
selected container.

![The block with the resource use of a container](pictures/docker.png)

- See at a glance what runs, what has failed, and how much processor time and memory each
  container needs.
- Follow the log of a container or of a whole Compose project.
- Start, stop, restart, pause, kill and remove containers, and bring projects up or down.
- Open a shell in a container in a new pane, or its port in the browser.
- See the layers of an image, and the processes and settings of a container.
- Find out what takes up space, and clean it up.

Everything also works with the mouse: click a panel, a tab or a row, and scroll the view
on the right.

## Setup

The `docker` program has to be installed. Build the block with
`cargo build --release -p rex-docker`, add it to your `init.lua`, and run
`rex config reload`:

```lua
rex.plugin({ name = "demo.docker", command = { "/path/to/rex-rs/target/release/rex-docker" } })
```

Then open it:

```sh
rex block new --split=right demo.rust.docker.default
```

It uses the current Docker context, so it also works with a remote one.

## Keys

`?` shows all keys of the current panel, and you can also run a command from there. These
are the most important ones:

| Key | |
|---|---|
| `1` to `5`, `tab`, `←` `→` | Go to a panel. The same number again shows its next tab. |
| `↑` `↓` or `j` `k` | Select a row |
| `/` | Show only the rows with a text |
| `,` `.` | Show another tab of the view: log, use, details, processes |
| `page up`, `page down` | Scroll the view. Scroll to the end to follow a log again. |
| `+` `_` | Make the view larger or smaller |
| `s` `r` | Start or stop, restart |
| `e` | Open a shell in a new pane |
| `d` | Remove |
| `D` | Clean up |
| `@` | List the Docker commands that the block has run |

## Good to know

- The block asks before it removes or kills anything, and says what would be lost.
- `escape` stops a command that takes too long.
- It listens to the events of Docker, so changes that are made elsewhere show up at once.
  While it is hidden, it does nothing.
- It keeps the last 10,000 lines of a log. `t` shows the time of each line.
- A project is only in the list while it has containers.

## Methods

Scripts and agents can call these with `rex block call`:

| Method | |
|---|---|
| `status` | All containers with their state, ports, and use of processor and memory |
| `refresh` | Read everything again |

## Tests

The tests start containers of their own from the image `busybox` and remove them
afterwards. Without Docker, these tests are skipped.
