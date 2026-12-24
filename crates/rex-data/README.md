# rex-data

A viewer for data files in the [Rex](https://www.superlogical.com/rex) terminal. It opens
Parquet, CSV, JSON and DuckDB files, searches, filters and sorts them, and draws a chart
of any column.

The viewer uses [DuckDB](https://duckdb.org/install) to read the files, so the `duckdb`
program has to be installed. Only the rows you look at are loaded, and queries run in the
background, so files with millions of rows are fine.

## Install

```sh
cargo build --release -p rex-data
```

Add the program to `~/.config/rex/init.lua` with its full path, then run
`rex config reload`:

```lua
rex.plugin({ name = "demo.data", command = { "/path/to/rex-rs/target/release/rex-data" } })
```

## Use it

```sh
# Choose from the files in a folder
rex block new --split=right demo.rust.data.default '{"path":"~/data"}'

# Open one file, or several with the same columns
rex block new --split=right demo.rust.data.default '{"path":"~/data/sales/*.parquet"}'

# Show the result of a query
rex block new --split=right demo.rust.data.default '{"sql":"SELECT 42 AS answer"}'
```

Without a path it looks for files in `~/data`.

| Key | |
|---|---|
| Arrow keys, Page Up and Page Down, Home, End | Move around |
| `/` | Search in all columns |
| `w` | Filter with an SQL condition, such as `price > 100 AND city = 'Oslo'` |
| `s` | Sort by the selected column: ascending, descending, original order |
| `c` | Show a chart of the selected column. Left and Right switch columns |
| Enter | Show the whole row. Up and Down switch rows |
| Escape | Clear the filter, or go back |

With the mouse, click a heading to sort by it, click a row twice to open it, and point at a
chart to see the values.

## Use it from scripts

An agent can use the viewer to show you what it found:

```sh
rex block call -b BLOCK query '{"sql":"SELECT * FROM '\''orders.csv'\'' WHERE total < 0"}'
rex block call -b BLOCK chart '{"column":"total"}'
```

| Method | Arguments |
|---|---|
| `open` | `path`, and `table` for a DuckDB file |
| `query` | `sql` |
| `filter` | `search`, `condition`, `sort` and `descending`, all optional |
| `chart` | `column`, or nothing for the selected one |
| `status` | Returns the columns, the row count, the visible rows and any error |

Queries take a moment. `status` returns `"busy": true` while they run.

The viewer opens DuckDB files read-only and only reads other files. SQL that you or a
script pass to it is not restricted, however, so do not pass it SQL you do not trust.
