use std::borrow::Cow;
use std::sync::mpsc::channel;
use std::time::Duration;

use wgpu::{
    BindGroup, Buffer, BufferDescriptor, BufferUsages, Device, Extent3d, MapMode, Origin3d,
    PollType, Queue, RenderPipeline, ShaderModuleDescriptor, ShaderSource, Texture, TextureFormat,
    TextureUsages,
};

use crate::language::VERTEX;
use crate::{Language, Problem, Scene, check};

/// A picture that takes longer than this is given up.
const PATIENCE: Duration = Duration::from_secs(4);
/// The size of the scene in the memory of the GPU, in bytes.
const SCENE: u64 = 48;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
/// The largest width and height that every GPU supports.
const LARGEST: u32 = 8192;

/// An open GPU.
pub struct Gpu {
    device: Device,
    queue: Queue,
    /// The name of the device, such as "Apple M3".
    pub name: String,
    /// The picture and the memory to read it from, kept between frames of the same size.
    target: Option<Target>,
}

struct Target {
    texture: Texture,
    buffer: Buffer,
    size: (u32, u32),
}

/// A shader that is ready to run.
pub struct Shader {
    pipeline: RenderPipeline,
    scene: Buffer,
    bind: BindGroup,
}

impl Gpu {
    /// Opens the GPU that uses the least power.
    pub fn open() -> Result<Self, String> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            ..Default::default()
        }))
        .map_err(|e| format!("No GPU: {e}"))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(|e| format!("Cannot use the GPU: {e}"))?;
        // Without this, an error would end the program. They are reported with the frame.
        device.on_uncaptured_error(std::sync::Arc::new(|_| {}));
        Ok(Self {
            device,
            queue,
            name: adapter.get_info().name,
            target: None,
        })
    }

    pub fn shader(&self, source: &str, language: Language) -> Result<Shader, Problem> {
        let module = check(source, language)?;
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let load = |source| {
            self.device.create_shader_module(ShaderModuleDescriptor {
                label: None,
                source,
            })
        };
        let vertex = load(ShaderSource::Wgsl(VERTEX.into()));
        let fragment = load(ShaderSource::Naga(Cow::Owned(module)));
        let name = match language {
            Language::Wgsl => "rex_fragment",
            Language::Glsl => "main",
        };
        let entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let group = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[entry],
            });
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&group)],
                immediate_size: 0,
            });
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &vertex,
                    entry_point: Some("rex_vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &fragment,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            });
        let scene = self.device.create_buffer(&BufferDescriptor {
            label: None,
            size: SCENE,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &group,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: scene.as_entire_binding(),
            }],
        });
        if let Some(e) = pollster::block_on(scope.pop()) {
            return Err(e.to_string().into());
        }
        Ok(Shader {
            pipeline,
            scene,
            bind,
        })
    }

    /// Draws one picture and returns its pixels, three bytes each.
    pub fn draw(
        &mut self,
        shader: &Shader,
        scene: &Scene,
        (width, height): (u32, u32),
    ) -> Result<Vec<u8>, String> {
        let size = (width.clamp(1, LARGEST), height.clamp(1, LARGEST));
        // Rows in a buffer start at multiples of this.
        let row = (size.0 * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        if self.target.as_ref().is_none_or(|t| t.size != size) {
            self.target = Some(self.target(size, row));
        }
        let Some(Target {
            texture, buffer, ..
        }) = &self.target
        else {
            return Err("There is no picture".into());
        };
        self.queue
            .write_buffer(&shader.scene, 0, &bytes(scene, size));
        let view = texture.create_view(&Default::default());
        let mut commands = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&shader.pipeline);
            pass.set_bind_group(0, &shader.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        commands.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            extent(size),
        );
        self.queue.submit([commands.finish()]);
        let (tell, done) = channel();
        buffer.map_async(MapMode::Read, .., move |result| {
            let _ = tell.send(result);
        });
        let wait = PollType::Wait {
            submission_index: None,
            timeout: Some(PATIENCE),
        };
        self.device
            .poll(wait)
            .map_err(|_| "The shader takes too long".to_owned())?;
        let mapped = done.try_recv().map_err(|_| "The GPU did not answer")?;
        mapped.map_err(|e| format!("The GPU stopped: {e}"))?;
        let mut rgb = Vec::with_capacity(size.0 as usize * size.1 as usize * 3);
        {
            let view = buffer.get_mapped_range(..).map_err(|e| e.to_string())?;
            for line in view.chunks(row as usize) {
                let (pixels, _) = line[..size.0 as usize * 4].as_chunks::<4>();
                rgb.extend(pixels.iter().flat_map(|[r, g, b, _]| [*r, *g, *b]));
            }
        }
        buffer.unmap();
        Ok(rgb)
    }

    fn target(&self, size: (u32, u32), row: u32) -> Target {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: extent(size),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let buffer = self.device.create_buffer(&BufferDescriptor {
            label: None,
            size: u64::from(row) * u64::from(size.1),
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Target {
            texture,
            buffer,
            size,
        }
    }
}

fn extent((width, height): (u32, u32)) -> Extent3d {
    Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// The scene in the order of the fields in the shaders.
fn bytes(scene: &Scene, size: (u32, u32)) -> Vec<u8> {
    let numbers = [
        size.0 as f32,
        size.1 as f32,
        scene.mouse[0],
        scene.mouse[1],
        scene.drag[0],
        scene.drag[1],
        scene.click[0],
        scene.click[1],
        scene.time,
        scene.delta,
        scene.frame as f32,
        f32::from(u8::from(scene.pressed)),
    ];
    numbers.iter().flat_map(|n| n.to_ne_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu() -> Option<Gpu> {
        let gpu = Gpu::open();
        if let Err(e) = &gpu {
            eprintln!("skipped: {e}");
        }
        gpu.ok()
    }

    #[test]
    fn both_languages_draw_the_same_picture() {
        let Some(mut gpu) = gpu() else { return };
        // Red grows to the right, green downwards, and blue with the time.
        let wgsl = "fn color(at: vec2f) -> vec3f { return vec3f(at / scene.size, scene.time); }";
        let glsl = "void mainImage(out vec4 c, in vec2 at) {
            vec2 uv = at / iResolution.xy; c = vec4(uv.x, 1.0 - uv.y, iTime, 0.0); }";
        let scene = Scene {
            time: 0.6,
            ..Scene::default()
        };
        // The width is no multiple of what the GPU wants.
        let size = (101, 50);
        for (source, language) in [(wgsl, Language::Wgsl), (glsl, Language::Glsl)] {
            let shader = gpu.shader(source, language).unwrap();
            for _ in 0..2 {
                let rgb = gpu.draw(&shader, &scene, size).unwrap();
                assert_eq!(rgb.len(), 101 * 50 * 3);
                let at = |x: usize, y: usize| &rgb[(y * 101 + x) * 3..][..3];
                assert_eq!(at(0, 0), [1, 3, 153], "{language:?}");
                assert_eq!(at(100, 0), [254, 3, 153]);
                assert_eq!(at(0, 49), [1, 252, 153]);
            }
        }
        let shader = gpu.shader(wgsl, Language::Wgsl).unwrap();
        assert_eq!(gpu.draw(&shader, &scene, (7, 3)).unwrap().len(), 63);
    }
}
