# rex-map

A block for the [Rex](https://www.superlogical.com/rex) terminal that shows GeoJSON files as
maps. Scripts and agents can color the areas by values.

## Install

```sh
cargo build --release -p rex-map
```

Add the program to `~/.config/rex/init.lua` with its full path, then run
`rex config reload`:

```lua
rex.plugin({ name = "demo.map", command = { "/path/to/rex-rs/target/release/rex-map" } })
```

## Use it

Open a map and send values by the id or name of each area:

```sh
rex block new --split=right demo.rust.map.default '{"path":"~/districts.geojson","title":"Cases"}'

rex block call -b BLOCK set '{"name":"June","values":{"Bo":120,"Kenema":85}}'
```

The result lists names that are not in the file.

A map can have several sets of values, and `v` switches between them. Sets with the same
`scale` use the same colors for the same values, so that they can be compared:

```sh
rex block call -b BLOCK set '{"name":"June","scale":"cases","values":{"Bo":120}}'
rex block call -b BLOCK set '{"name":"July","scale":"cases","values":{"Bo":340}}'
```

Numbers among the properties of the file, such as a population, can be shown without
sending anything.

If the areas have a `parent` property with the id of another area, as in files from DHIS2,
the map starts with the outermost ones. Press Enter to see what is inside the selected area,
and Escape to go back.

### DHIS2

DHIS2 can export its organisation units as GeoJSON:

```sh
curl -u USER "$DHIS2/api/organisationUnits.geojson?level=2&level=3" -o units.geojson
```

This turns a response from the analytics API into values, with the organisation unit in the
second column and the value in the third:

```sh
curl -u USER "$DHIS2/api/analytics?dimension=dx:ID&dimension=ou:LEVEL-2&filter=pe:LAST_YEAR" |
  jq -c '{name: "Last year", values: (.rows | map({(.[1]): (.[2] | tonumber)}) | add)}' |
  xargs -0 rex block call -b BLOCK set
```

### Methods

| Method | Arguments |
|---|---|
| `open` | `path`. Optional: `name`, the property with the names of the areas |
| `set` | `values`. Optional: `name` (default `value`) and `scale` |
| `remove` | `name`, or nothing to remove all values |
| `select` | `name`: the id or name of an area |
| `configure` | `title`, `theme` (`dark` or `light`), `names`, `classes`, `show` |
| `data` | Returns the areas on the map with their values |

`classes` decides how values become colors. With `ranges`, the default, every color covers
the same range of values. With `counts`, every color has about the same number of areas,
which works better when a few values are much larger than the rest.

## Controls

| Input | |
|---|---|
| Mouse, or Tab | Select an area and show its value |
| Enter, or a click on the selected area | Show what is inside, or zoom to it |
| Escape | Back |
| Scroll, or `+` and `-` | Zoom |
| Drag, or the arrow keys | Move the map |
| `0` | Show everything |
| `/` or `t` | List all areas with their values, and search by typing |
| `v` and `V` | Next and previous set of values |
| `c` | Switch between `ranges` and `counts` |
| `n` | Show or hide names |

Coordinates should be longitudes and latitudes. The map keeps distances correct in the
middle of the area it shows, which suits countries and regions.
