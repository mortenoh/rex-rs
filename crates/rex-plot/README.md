# rex-plot

A chart block for the [Rex](https://www.superlogical.com/rex) terminal. Scripts and
agents send it data, and the chart updates while they run.

## Install

```sh
cargo build --release -p rex-plot
```

Add the program to `~/.config/rex/init.lua` with its full path, then run
`rex config reload`:

```lua
rex.plugin({ name = "demo.plot", command = { "/path/to/rex-rs/target/release/rex-plot" } })
```

## Use it

Open a chart and send data to it:

```sh
rex block new --split=right demo.rust.plot.default '{"title":"Training"}'

rex block call -b BLOCK add '{"series":"loss","y":[2.3,1.9,1.4]}'
rex block call -b BLOCK add '{"series":"loss","y":1.1}'
```

Text as `x` creates categories, and dates create a time axis:

```sh
rex block call -b BLOCK set '{"series":"people","kind":"bar","x":["Oslo","Bergen"],"y":[709000,289000]}'
```

| Method | Arguments |
|---|---|
| `add` | `y`: a value or a list. Optional: `series` (default `value`), `x`, `kind` (`line`, `area`, `scatter` or `bar`) |
| `set` | The same, but replaces the series |
| `remove` | `series`, or nothing to remove all data |
| `configure` | `title`, `theme` (`dark` or `light`), `window` |
| `data` | Returns the chart with all its data |

Without `x`, values are numbered from 0. With the option `"time":true` they are placed
at the current time instead, which suits live monitoring:

```sh
rex block new demo.rust.plot.default '{"title":"Load","time":true,"window":300}'
while sleep 1; do
  rex block call -b BLOCK add "{\"series\":\"load\",\"y\":$(uptime | awk '{print $(NF-2)}')}"
done
```

`window` limits the view to the latest part of the data, here five minutes. Each series
keeps its latest 5,000 points; change that with the option `keep`. The data is saved
and survives a restart of Rex.

## Controls

| Input | |
|---|---|
| Mouse, or Left and Right | Show the values at a position |
| Scroll, or `+` and `-` | Zoom |
| `0` | Show everything |
| `t` | Switch between the chart and a table of all values |
| Escape | Hide the cursor and reset the zoom |
