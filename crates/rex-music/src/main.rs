//! A music player for the Rex terminal, with a spectrum.

use rex_block::Plugin;

mod block;
mod order;
mod spectrum;

fn main() -> std::io::Result<()> {
    plugin().serve()
}

fn plugin() -> Plugin {
    Plugin::new().block::<block::Music>()
}

#[cfg(test)]
mod tests;
