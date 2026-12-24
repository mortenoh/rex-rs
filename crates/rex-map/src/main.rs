//! A block for the Rex terminal that shows GeoJSON files as maps, and colors the areas by
//! values that scripts and agents send.

use rex_block::Plugin;

mod block;
mod geojson;

fn main() -> std::io::Result<()> {
    plugin().serve()
}

fn plugin() -> Plugin {
    Plugin::new().block::<block::MapBlock>()
}

#[cfg(test)]
mod tests;
