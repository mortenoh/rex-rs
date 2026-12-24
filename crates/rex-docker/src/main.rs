//! A Docker block for the Rex terminal, in the style of lazydocker.

use rex_block::Plugin;

mod block;
mod docker;
mod keys;
mod stats;
mod work;

fn main() -> std::io::Result<()> {
    plugin().serve()
}

fn plugin() -> Plugin {
    Plugin::new().block::<block::DockerBlock>()
}

#[cfg(test)]
mod tests;
