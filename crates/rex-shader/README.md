# rex-shader

A block for the [Rex](https://www.superlogical.com/rex) terminal that shows shaders while
you write them. A shader is a small program that the GPU runs for every pixel. Edit the file
in one pane, and the picture in the other changes whenever you save.

A mistake is shown with its line number, and the last working picture stays.

## Install

```sh
cargo build --release -p rex-shader
```

Add the program to `~/.config/rex/init.lua` with its full path, then run
`rex config reload`:

```lua
rex.plugin({ name = "demo.shader", command = { "/path/to/rex-rs/target/release/rex-shader" } })
```

Then open a file, a folder with several, or nothing to see the examples:

```sh
rex block new --split=right demo.rust.shader.default '{"path":"~/shaders"}'
```

## Writing a shader

In a `.wgsl` file, write a function that returns the color of a pixel, with red, green and
blue from 0 to 1:

```wgsl
fn color(at: vec2f) -> vec3f {
    let uv = at / scene.size;
    return vec3f(uv, 0.5 + 0.5 * sin(scene.time));
}
```

`at` is counted in pixels from the top left corner. The variable `scene` has these fields:

| Field | Meaning |
|---|---|
| `size` | The size of the picture in pixels |
| `time`, `delta` | Seconds since the start, and since the last picture |
| `frame` | The number of pictures so far |
| `mouse` | Where the pointer is |
| `pressed` | 1 while a mouse button is held, otherwise 0 |
| `click`, `drag` | Where the button was pressed, and where the pointer went from there |

Files that end in `.glsl` or `.frag` are written as on [Shadertoy](https://www.shadertoy.com),
with `mainImage`, `iTime`, `iResolution`, `iMouse` and so on. Shaders that read pictures or
sound (`iChannel0`) do not work, nor do those with several passes.

[`shaders/`](shaders) contains the examples.

## Keys

| Key | Action |
|---|---|
| Space | Pause and go on |
| `r` | Start again from zero |
| `n`, `b` | Next shader in the folder, and back |
| `/` | Choose from a list |
| `-`, `+` | Fewer or more pixels. Fewer are faster, more are sharper. |

The option `fps` sets the number of pictures per second. The default is 30.

## Methods for scripts

`open`, `set`, `pause`, `shot` and `status`. An agent can send a shader with `set`, which
answers with the mistake if there is one, and look at the result with `shot`:

```sh
rex block call -b BLOCK shot '{"path":"~/picture.png"}'
```

It needs a GPU: Metal on macOS, or Vulkan on Linux.
