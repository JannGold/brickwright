//! Draws parts with wgpu, to a window or to an image.

use std::error::Error;
use std::ops::Range;
use std::path::Path;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::camera::Camera;
use crate::font;
use crate::gui::Rect;
use crate::shapes::{self, Model, Vertex};
use crate::tree::Look;

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const SAMPLES: u32 = 4;
/// How many numbers the shader's `Scene` holds.
const SCENE: usize = 36;
/// The way to the sun. The shader has this too.
const SUN: Vec3 = Vec3::new(0.45, 0.8, 0.6);
/// How many dots wide the sun's picture is, how far it reaches to each side
/// in studs, and how far towards the sun and away from it.
const SHADOW_MAP: u32 = 2048;
const SHADOW_REACH: f32 = 110.0;
const SHADOW_DEPTH: f32 = 700.0;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RawPart {
    position: [f32; 3],
    rotation: [f32; 4],
    size: [f32; 3],
    color: [f32; 4],
    face: f32,
    surfaces: u32,
    finish: u32,
}

pub struct Renderer {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    scene: wgpu::Buffer,
    bindings: wgpu::BindGroup,
    shadow_pipeline: wgpu::RenderPipeline,
    shadow_bindings: wgpu::BindGroup,
    shadows: wgpu::TextureView,
    parts: wgpu::Buffer,
    /// The triangles of every shape, and which belong to each.
    shapes: wgpu::Buffer,
    models: Vec<Model>,
    /// Which triangles to draw for which parts.
    batches: Vec<(Range<u32>, Range<u32>)>,
    /// The same for what casts shadows.
    shadow_batches: Vec<(Range<u32>, Range<u32>)>,
    flat_pipeline: wgpu::RenderPipeline,
    rects: wgpu::Buffer,
    rect_count: u32,
    /// From 0 at night to 1 in the day.
    pub daylight: f32,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}

impl Renderer {
    pub fn new(
        adapter: &wgpu::Adapter,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        parts: &[Look],
        eye: Vec3,
    ) -> Result<Self, Box<dyn Error>> {
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                required_limits: adapter.limits(),
                ..Default::default()
            }))?;
        let shader = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    count: None,
                },
            ],
        });
        // While shadows are being drawn, they can't be read.
        let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadows"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("parts"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<RawPart>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3, 1 => Float32x4, 2 => Float32x3, 3 => Float32x4, 4 => Float32,
                        7 => Uint32, 8 => Uint32
                    ],
                }), Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Vertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![5 => Float32x3, 6 => Float32x3],
                })],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                // The camera's depth is reversed.
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let shadow_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadows"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&shadow_layout)],
                    ..Default::default()
                }),
            ),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("shadow_vertex"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<RawPart>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3, 1 => Float32x4, 2 => Float32x3
                        ],
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![5 => Float32x3],
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let flat_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("flat"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("flat_vertex"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Rect>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLES,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("flat_fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let (vertices, models) = shapes::all();
        let shapes = instance_buffer(&device, size_of_val(&vertices[..]));
        queue.write_buffer(&shapes, 0, bytemuck::cast_slice(&vertices));
        let rects = instance_buffer(&device, 4096);
        let scene = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scene"),
            size: size_of::<[f32; SCENE]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let letters = letters(&device, &queue);
        let shadows = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("shadows"),
                size: extent((SHADOW_MAP, SHADOW_MAP)),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadows"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadows"),
            layout: &shadow_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: scene.as_entire_binding(),
            }],
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&letters),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&shadows),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let buffer = instance_buffer(&device, parts.len() * size_of::<RawPart>());
        let (color, depth) = targets(&device, format, size);
        let mut renderer = Renderer {
            device,
            queue,
            pipeline,
            scene,
            bindings,
            shadow_pipeline,
            shadow_bindings,
            shadows,
            parts: buffer,
            shapes,
            models,
            batches: Vec::new(),
            shadow_batches: Vec::new(),
            flat_pipeline,
            rects,
            rect_count: 0,
            daylight: 1.0,
            format,
            size,
            color,
            depth,
        };
        renderer.set_parts(parts, eye);
        Ok(renderer)
    }

    /// Replaces what gets drawn. `eye` is where the camera is.
    pub fn set_parts(&mut self, looks: &[Look], eye: Vec3) {
        // See-through parts have to be drawn last, the farthest first.
        let visible = looks.iter().filter(|l| l.part.transparency < 1.0);
        let (mut glass, mut order): (Vec<&Look>, Vec<&Look>) =
            visible.partition(|l| l.part.transparency > 0.0);
        let distance = |l: &Look| l.part.position.distance_squared(eye);
        glass.sort_by(|a, b| distance(b).total_cmp(&distance(a)));
        // Things this small on the screen can do with fewer triangles.
        let small = |l: &Look| l.part.size.length() < distance(l).sqrt() * 0.08;
        // Only what's close to the camera, as the sun sees it, can cast a shadow
        // that shows. Those go first among the parts with the same shape.
        let sun = SUN.normalize();
        let casts = |l: &Look| {
            let away = (l.part.position - eye).reject_from_normalized(sun).length();
            away - l.part.size.length() / 2.0 < SHADOW_REACH * 2.1
        };
        // After that the nearest go first, as working out the colour of things
        // that end up hidden is slow. Distances sort the same as their bits.
        order.sort_by_cached_key(|l| {
            let near = (distance(l).sqrt() - l.part.size.length() / 2.0).max(0.0);
            (l.part.shape, small(l), !casts(l), near.to_bits())
        });
        let solid = order.len();
        order.extend(glass);
        let raw: Vec<RawPart> = order
            .iter()
            .map(|look| RawPart {
                position: look.part.position.to_array(),
                rotation: look.part.rotation.to_array(),
                size: look.part.size.to_array(),
                color: look
                    .part
                    .color
                    .extend(1.0 - look.part.transparency)
                    .to_array(),
                face: f32::from(u8::from(look.face)),
                surfaces: look.surfaces,
                finish: look.finish,
            })
            .collect();
        // Neighbours with the same shape are drawn together.
        self.batches.clear();
        self.shadow_batches.clear();
        let mut start = 0;
        let (walls, glass) = order.split_at(solid);
        for looks in [walls, glass] {
            for group in looks.chunk_by(|a, b| a.part.shape == b.part.shape && small(a) == small(b))
            {
                let end = start + group.len() as u32;
                let shape = group[0].part.shape;
                if let Some(model) = self.models.iter().find(|m| m.shape == shape) {
                    let triangles = if small(group[0]) {
                        &model.coarse
                    } else {
                        &model.triangles
                    };
                    self.batches.push((triangles.clone(), start..end));
                    if (start as usize) < solid {
                        let casters = group.partition_point(|l| casts(l)) as u32;
                        self.shadow_batches
                            .push((triangles.clone(), start..start + casters));
                    }
                }
                start = end;
            }
        }
        fill(
            &self.device,
            &self.queue,
            &mut self.parts,
            bytemuck::cast_slice(&raw),
        );
    }

    /// Replaces what's drawn flat on top, the first at the back.
    pub fn set_hud(&mut self, rects: &[Rect]) {
        fill(
            &self.device,
            &self.queue,
            &mut self.rects,
            bytemuck::cast_slice(rects),
        );
        self.rect_count = rects.len() as u32;
    }

    pub fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        (self.color, self.depth) = targets(&self.device, self.format, size);
    }

    /// Draws one frame into `target`, which must match the current size.
    pub fn draw(&self, target: &wgpu::TextureView, camera: &Camera) {
        let matrix = camera
            .matrix(self.size.0 as f32 / self.size.1 as f32)
            .to_cols_array();
        let mut scene = [0.0; SCENE];
        scene[..16].copy_from_slice(&matrix);
        scene[16] = self.daylight;
        (scene[18], scene[19]) = (self.size.0 as f32, self.size.1 as f32);
        scene[20..].copy_from_slice(&sunlight(camera).to_cols_array());
        self.queue
            .write_buffer(&self.scene, 0, bytemuck::cast_slice(&scene));
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadows"),
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.shadows,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.shadow_bindings, &[]);
            pass.set_pipeline(&self.shadow_pipeline);
            pass.set_vertex_buffer(0, self.parts.slice(..));
            pass.set_vertex_buffer(1, self.shapes.slice(..));
            for (triangles, parts) in &self.shadow_batches {
                pass.draw(triangles.clone(), parts.clone());
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("parts"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.color,
                    depth_slice: None,
                    resolve_target: Some(target),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(sky(self.daylight)),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_bind_group(0, &self.bindings, &[]);
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.parts.slice(..));
            pass.set_vertex_buffer(1, self.shapes.slice(..));
            for (triangles, parts) in &self.batches {
                pass.draw(triangles.clone(), parts.clone());
            }
            if self.rect_count > 0 {
                pass.set_pipeline(&self.flat_pipeline);
                pass.set_vertex_buffer(0, self.rects.slice(..));
                pass.draw(0..4, 0..self.rect_count);
            }
        }
        self.queue.submit([encoder.finish()]);
    }
}

/// From the world to what the sun sees around the camera: across and up from
/// -1 to 1, and 0 to 1 going away from the sun.
fn sunlight(camera: &Camera) -> Mat4 {
    let sun = SUN.normalize();
    let right = Vec3::Y.cross(sun).normalize();
    let up = sun.cross(right);
    // Most of what's visible is ahead.
    let middle = camera.position + camera.forward() * SHADOW_REACH * 0.6;
    // Moving in whole dots keeps the edges of shadows from crawling.
    let dot = SHADOW_REACH * 2.0 / SHADOW_MAP as f32;
    let snap = |way: Vec3| (middle.dot(way) / dot).round() * dot;
    let (x, y, z) = (snap(right), snap(up), middle.dot(sun));
    let (across, away) = (1.0 / SHADOW_REACH, 0.5 / SHADOW_DEPTH);
    Mat4::from_cols(
        Vec4::new(right.x * across, up.x * across, -sun.x * away, 0.0),
        Vec4::new(right.y * across, up.y * across, -sun.y * away, 0.0),
        Vec4::new(right.z * across, up.z * across, -sun.z * away, 0.0),
        Vec4::new(-x * across, -y * across, 0.5 + z * away, 1.0),
    )
}

/// The font's picture, ready to draw from.
fn letters(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let size = extent((font::SHEET, font::SHEET));
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("letters"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue.write_texture(
        texture.as_image_copy(),
        &font::SHEET_IMAGE.pixels,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(font::SHEET),
            rows_per_image: None,
        },
        size,
    );
    texture.create_view(&Default::default())
}

fn sky(daylight: f32) -> wgpu::Color {
    let mix = |night: f64, day: f64| night + (day - night) * f64::from(daylight);
    wgpu::Color {
        r: mix(0.02, 0.53),
        g: mix(0.03, 0.74),
        b: mix(0.09, 0.92),
        a: 1.0,
    }
}

fn instance_buffer(device: &wgpu::Device, bytes: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.max(4096).next_multiple_of(4) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes to a buffer, replacing it with a bigger one if needed.
fn fill(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &mut wgpu::Buffer, bytes: &[u8]) {
    if bytes.len() as u64 > buffer.size() {
        // Leave room to grow, so adding things one by one stays cheap.
        *buffer = instance_buffer(device, bytes.len() * 2);
    }
    queue.write_buffer(buffer, 0, bytes);
}

/// The multisampled colour buffer and the depth buffer.
fn targets(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    size: (u32, u32),
) -> (wgpu::TextureView, wgpu::TextureView) {
    let make = |format| {
        device
            .create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: extent(size),
                mip_level_count: 1,
                sample_count: SAMPLES,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default())
    };
    (make(format), make(DEPTH_FORMAT))
}

fn extent((width, height): (u32, u32)) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

/// The size of a screenshot, in pixels.
pub const SCREENSHOT: Vec2 = Vec2::new(1280.0, 720.0);

/// Renders the parts to a PNG without opening a window.
pub fn screenshot(
    parts: &[Look],
    hud: &[Rect],
    daylight: f32,
    camera: &Camera,
    path: &Path,
) -> Result<(), Box<dyn Error>> {
    // Rows in the copy must be a multiple of 256 bytes, which 1280 * 4 is.
    let size = (SCREENSHOT.x as u32, SCREENSHOT.y as u32);
    let row = size.0 * 4;
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = pollster::block_on(instance.request_adapter(&Default::default()))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let mut renderer = Renderer::new(&adapter, format, size, parts, camera.position)?;
    renderer.daylight = daylight;
    renderer.set_hud(hud);
    let texture = renderer.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screenshot"),
        size: extent(size),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    renderer.draw(&texture.create_view(&Default::default()), camera);

    let buffer = renderer.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("screenshot"),
        size: u64::from(row * size.1),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = renderer.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        extent(size),
    );
    renderer.queue.submit([encoder.finish()]);
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer.map_async(wgpu::MapMode::Read, .., move |result| {
        let _ = sender.send(result);
    });
    renderer.device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    })?;
    receiver.recv()??;
    let pixels = buffer.get_mapped_range(..)?;

    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}
