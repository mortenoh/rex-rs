# rex-gpu

Runs fragment shaders on the GPU and returns the pixels, for blocks of the
[Rex](https://www.superlogical.com/rex) terminal. There is no window. It uses
[wgpu](https://wgpu.rs), with Metal on macOS and Vulkan on Linux.

- `Renderer` works in a thread of its own, so that a slow shader does not hold up the block.
  A picture that takes more than four seconds is given up.
- `Gpu` and `Shader` do the same without a thread.
- `check` finds errors in a shader without a GPU, and names the line.

A shader is a function that gives every pixel its color. In WGSL:

```wgsl
fn color(at: vec2f) -> vec3f {
    let uv = at / scene.size;
    return vec3f(uv, 0.5 + 0.5 * sin(scene.time));
}
```

`scene` has the fields `size`, `mouse`, `drag`, `click`, `time`, `delta`, `frame` and
`pressed`. GLSL shaders in the style of Shadertoy work too, unless they read pictures or
sound.
