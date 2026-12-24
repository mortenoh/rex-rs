# rex-git

A Git block for the [Rex](https://www.superlogical.com/rex) terminal, in the style of
[lazygit](https://github.com/jesseduffield/lazygit). It shows the changed files, branches,
commits and stashes of a repository next to each other, and most of what you do with Git
every day is one key away.

![The block with the changes in a file](pictures/git.png)

- Stage files, whole changes or single lines, and commit or amend.
- Make, switch, merge, rebase, rename and delete branches, and update one from its remote
  without checking it out.
- Reword, squash, move and drop commits, or add a forgotten change to an older one.
- Copy commits from another branch, revert them, or reset to any earlier state, including
  those that only the reflog knows.
- Push, pull and fetch, stash, tag, and settle conflicts.
- Open a file in your editor, in a new pane.

Everything also works with the mouse: click a panel, a tab or a row, click a row again to
open it, and scroll the view on the right.

## Setup

Git has to be installed. Build the block with `cargo build --release -p rex-git`, add it to
your `init.lua`, and run `rex config reload`:

```lua
rex.plugin({ name = "demo.git", command = { "/path/to/rex-rs/target/release/rex-git" } })
```

Then open a repository:

```sh
rex block new --split=right demo.rust.git.default "{\"path\":\"$PWD\"}"
```

Any folder in the repository will do. Press `o` to open another one. The block remembers
the last ones: press `1` and then `enter` to go back to one of them.

## Keys

`?` shows all keys of the current panel, and you can also run a command from there. These
work everywhere:

| Key | |
|---|---|
| `1` to `5`, `tab`, `←` `→` | Go to a panel. The same number again shows its next tab. |
| `↑` `↓` or `j` `k` | Select a row |
| `/` | Show only the rows with a text |
| `enter`, `escape` | Open the row, and go back |
| `page up`, `page down` | Scroll the view on the right |
| `,` `.` | Switch between unstaged and staged changes |
| `+` `_` | Make the view larger or smaller |
| `p` `P` `F` | Pull, push, fetch |
| `m` | Continue or abort a merge or rebase |
| `@` | List the Git commands that the block has run |

To stage a part of a file, press `enter` on it, choose a change with the arrow keys and
press `space`. `a` switches to single lines, and `v` selects several of them.

## Good to know

- The block asks before it throws anything away or changes commits. If a commit that you
  change is already on a remote, it says so.
- It runs the normal `git` program with your own settings, hooks and signing key. If a hook
  or a password manager takes too long, `escape` stops the command. The commit message is
  kept for the next try.
- Git cannot ask for a password in a block. Use an SSH agent or a credential helper.
- It looks for changes every few seconds while it is visible, but it never contacts a
  remote by itself.
- Commits below a merge cannot be reworded, moved or dropped.

## Methods

Scripts and agents can call these with `rex block call`:

| Method | |
|---|---|
| `status` | The branch, how far it is ahead or behind, and the changed files |
| `open` | Show another repository, with its `path` |
| `refresh` | Look for changes now |
