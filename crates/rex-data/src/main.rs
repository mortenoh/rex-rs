//! A Rex plugin that shows data files as tables and charts. See the README.

mod block;
mod duck;
mod files;
mod histogram;
mod sql;
#[cfg(test)]
mod tests;

use rex_block::Plugin;

fn plugin() -> Plugin {
    Plugin::new().block::<block::Viewer>()
}

fn main() -> std::io::Result<()> {
    plugin().serve()
}
