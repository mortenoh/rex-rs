//! A chart block for the Rex terminal. Scripts and agents add data with its methods,
//! and the chart updates while they run.

use rex_block::Plugin;

mod block;
mod data;

fn main() -> std::io::Result<()> {
    plugin().serve()
}

fn plugin() -> Plugin {
    Plugin::new().block::<block::Plot>()
}

#[cfg(test)]
mod tests;
