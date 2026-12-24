//! A Git block for the Rex terminal, in the style of lazygit.

use rex_block::Plugin;

mod block;
mod git;
mod keys;
mod patch;
mod rows;
mod work;

fn main() -> std::io::Result<()> {
    plugin().serve()
}

fn plugin() -> Plugin {
    Plugin::new().block::<block::GitBlock>()
}

#[cfg(test)]
mod tests;
