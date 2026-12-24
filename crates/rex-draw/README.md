# rex-draw

Shapes, charts and maps for [Rex](https://www.superlogical.com/rex) blocks.

- `Canvas` draws anti-aliased lines, polygons, circles, bars and images, and returns a
  `Picture` for `Block::picture`.
- `Chart` draws line, area, scatter and bar charts with number, time or category axes.
  It also handles zooming and a cursor that shows the values at a position.
- `Ranking` draws horizontal bars, one per row, with room for long names.
- `Map` draws areas, lines and places from longitudes and latitudes, colored by amounts,
  with a legend, names and zooming.
- `scale` calculates round tick values and formats numbers and times.

Only the marks and grid lines are pixels. Titles, labels and values are normal terminal
text in your own font, and grid lines are always centered on a row so that they line up
with their labels.

```rust,ignore
fn draw(&self, buffer: &mut Buffer) {
    self.chart.draw(buffer, buffer.area);
}

fn picture(&self, room: Room) -> Option<Picture> {
    self.chart.picture(Rect::new(0, 0, room.columns, room.rows), room)
}
```

A chart can have up to eight series. The colors were chosen so that neighboring series
stay distinguishable with common forms of color blindness, in a dark and a light theme.

See [`rex-plot`](../rex-plot/README.md) for a complete block built with this crate.
