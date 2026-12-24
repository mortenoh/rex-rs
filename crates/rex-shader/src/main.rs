//! Shows shaders in the Rex terminal, and draws them again whenever their file is saved.

use rex_block::Plugin;

mod block;

fn main() -> std::io::Result<()> {
    plugin().serve()
}

fn plugin() -> Plugin {
    Plugin::new().block::<block::ShaderBlock>()
}

#[cfg(test)]
mod tests;
