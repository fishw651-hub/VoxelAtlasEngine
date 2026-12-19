//! Offscreen GPU viewport used by the model workbench.
//!
//! The viewport is rendered into its own colour + depth target and then shown
//! as an egui texture. This gives real depth, alpha and nearest-neighbour pixel
//! art without depending on the depth state of another egui paint pass.

use super::*;
use crate::model::{ModelConfig, ModelScene};
use bytemuck::{Pod, Zeroable};
use eframe::egui::Pos2;
use egui_wgpu::wgpu;
use egui_wgpu::wgpu::util::DeviceExt as _;
use glam::{Mat4, Vec2, Vec3};

pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub orthographic: bool,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            target: Vec3::new(8.0, 8.0, 8.0),
            yaw: 0.72,
            pitch: 0.38,
            distance: 42.0,
            orthographic: false,
        }
    }
}

impl OrbitCamera {
    pub fn eye(&self) -> Vec3 {
        let cos_pitch = self.pitch.cos();
        self.target
            + Vec3::new(
                self.yaw.sin() * cos_pitch,
                self.pitch.sin(),
                self.yaw.cos() * cos_pitch,
            ) * self.distance
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, Vec3::Y)
    }

    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        let aspect = aspect.max(0.01);
        let projection = if self.orthographic {
            let half = self.distance * 0.45;
            Mat4::orthographic_rh(
                -half * aspect,
                half * aspect,
                -half,
                half,
                0.01,
                self.distance * 4.0 + 512.0,
            )
        } else {
            Mat4::perspective_rh(
                42f32.to_radians(),
                aspect,
                0.05,
                self.distance * 4.0 + 512.0,
            )
        };
        projection * self.view()
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.48, 1.48);
    }

    pub fn pan(&mut self, dx: f32, dy: f32, viewport_height: f32) {
        let forward = (self.target - self.eye()).normalize_or_zero();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let units_per_pixel = if self.orthographic {
            self.distance * 0.9 / viewport_height.max(1.0)
        } else {
            2.0 * self.distance * (21f32.to_radians().tan()) / viewport_height.max(1.0)
        };
        self.target += (-right * dx + up * dy) * units_per_pixel;
    }

    pub fn zoom(&mut self, wheel: f32) {
        self.distance = (self.distance * (-wheel * 0.0015).exp()).clamp(2.0, 600.0);
    }

    pub fn frame(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        self.target = (min + max) * 0.5;
        let radius = ((max - min).length() * 0.5).max(4.0);
        self.distance = (radius / (21f32.to_radians().sin()) * 1.25 / aspect.min(1.0).max(0.45))
            .clamp(8.0, 600.0);
    }

    pub fn set_view(&mut self, yaw: f32, pitch: f32) {
        self.yaw = yaw;
        self.pitch = pitch;
    }

    /// Returns a world-space ray for a point in normalized device coordinates
    /// (x right, y up in [-1, 1]).
    pub fn ray(&self, aspect: f32, ndc: Vec2) -> (Vec3, Vec3) {
        let inverse = self.view_projection(aspect).inverse();
        let near = inverse.project_point3(Vec3::new(ndc.x, ndc.y, 0.0));
        let far = inverse.project_point3(Vec3::new(ndc.x, ndc.y, 1.0));
        (near, (far - near).normalize_or_zero())
    }
}

/// Project a world-space point to egui points inside `rect`.
pub fn project_point(view_projection: &Mat4, point: Vec3, rect: Rect) -> Option<Pos2> {
    let clip = *view_projection * point.extend(1.0);
    if clip.w.abs() < 1e-6 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    if ndc.z < -0.2 || ndc.z > 1.2 {
        return None;
    }
    Some(pos2(
        rect.left() + (ndc.x * 0.5 + 0.5) * rect.width(),
        rect.top() + (0.5 - ndc.y * 0.5) * rect.height(),
    ))
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ViewVertex {
    position: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
}

struct Target {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    texture_id: egui::TextureId,
    width: u32,
    height: u32,
}

struct AtlasTarget {
    _texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    revision: u64,
    width: u32,
    height: u32,
}

pub struct ModelGpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    texture_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    target: Option<Target>,
    atlas: Option<AtlasTarget>,
}

impl ModelGpu {
    pub fn new(state: &egui_wgpu::RenderState) -> Self {
        let device = &state.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Voxel Atlas model viewport"),
            source: wgpu::ShaderSource::Wgsl(VIEWPORT_SHADER.into()),
        });
        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Model camera layout"),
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
        let texture_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Model atlas layout"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Model pipeline layout"),
            bind_group_layouts: &[&uniform_layout, &texture_group_layout],
            push_constant_ranges: &[],
        });
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x4
        ];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Voxel Atlas textured cuboids"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<ViewVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &attributes,
                }],
            },
            primitive: wgpu::PrimitiveState {
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET_FORMAT,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Model camera matrix"),
            size: 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Model camera group"),
            layout: &uniform_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Model nearest atlas sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        Self {
            pipeline,
            uniform,
            uniform_group,
            texture_group_layout,
            sampler,
            target: None,
            atlas: None,
        }
    }

    fn ensure_target(&mut self, state: &egui_wgpu::RenderState, width: u32, height: u32) {
        if self
            .target
            .as_ref()
            .is_some_and(|target| target.width == width && target.height == height)
        {
            return;
        }
        let device = &state.device;
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Model viewport colour"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Model viewport depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let mut renderer = state.renderer.write();
        let texture_id = match self.target.take() {
            Some(old) => {
                renderer.update_egui_texture_from_wgpu_texture(
                    device,
                    &view,
                    wgpu::FilterMode::Linear,
                    old.texture_id,
                );
                old.texture_id
            }
            None => renderer.register_native_texture(device, &view, wgpu::FilterMode::Linear),
        };
        self.target = Some(Target {
            texture,
            view,
            depth_view,
            texture_id,
            width,
            height,
        });
    }

    fn upload_atlas(&mut self, state: &egui_wgpu::RenderState, model: &ModelConfig, revision: u64) {
        let needs_upload = match &self.atlas {
            Some(atlas) => {
                atlas.revision != revision
                    || atlas.width != model.texture_width
                    || atlas.height != model.texture_height
            }
            None => true,
        };
        if !needs_upload || !model.valid_texture() {
            return;
        }
        let device = &state.device;
        let queue = &state.queue;
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("Model editable atlas"),
                size: wgpu::Extent3d {
                    width: model.texture_width,
                    height: model.texture_height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &model.texture.iter().flatten().copied().collect::<Vec<_>>(),
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Model atlas group"),
            layout: &self.texture_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.atlas = Some(AtlasTarget {
            _texture: texture,
            bind_group,
            revision,
            width: model.texture_width,
            height: model.texture_height,
        });
    }

    /// Render the scene to the session texture. Returns the texture id to show
    /// in the egui viewport. The caller must use the same physical size.
    pub fn render(
        &mut self,
        state: &egui_wgpu::RenderState,
        model: &ModelConfig,
        scene: &ModelScene,
        revision: u64,
        view_projection: &Mat4,
        width: u32,
        height: u32,
    ) -> Option<egui::TextureId> {
        if width == 0 || height == 0 {
            return None;
        }
        self.ensure_target(state, width, height);
        self.upload_atlas(state, model, revision);
        let atlas = self.atlas.as_ref()?;
        let target = self.target.as_ref()?;
        let mut vertices = Vec::new();
        for cube in &scene.cubes {
            if !cube.visible {
                continue;
            }
            for face in &cube.faces {
                let shade = face_shade(face.normal);
                let color = [shade, shade, shade, 1.0];
                let v = |index: usize| {
                    let uv = face.uv[index];
                    ViewVertex {
                        position: face.corners[index].to_array(),
                        uv: [
                            uv.x / model.texture_width.max(1) as f32,
                            uv.y / model.texture_height.max(1) as f32,
                        ],
                        color,
                    }
                };
                vertices.extend_from_slice(&[v(0), v(1), v(2), v(0), v(2), v(3)]);
            }
        }
        let device = &state.device;
        let queue = &state.queue;
        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Model preview vertices"),
            size: (vertices.len().max(1) * std::mem::size_of::<ViewVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !vertices.is_empty() {
            queue.write_buffer(&vertex_buffer, 0, bytemuck::cast_slice(&vertices));
        }
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::cast_slice(&view_projection.to_cols_array()),
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Model viewport encode"),
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Model viewport pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.007,
                            g: 0.008,
                            b: 0.011,
                            // Transparent background lets the egui layer draw
                            // the floor grid behind the model, so grid lines
                            // are occluded by real depth instead of showing
                            // through a solid cube.
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &target.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.uniform_group, &[]);
            pass.set_bind_group(1, &atlas.bind_group, &[]);
            pass.set_vertex_buffer(0, vertex_buffer.slice(..));
            pass.draw(0..vertices.len() as u32, 0..1);
        }
        queue.submit(Some(encoder.finish()));
        Some(target.texture_id)
    }
}

fn face_shade(normal: Vec3) -> f32 {
    let light = Vec3::new(0.35, 0.82, 0.45).normalize();
    (0.72 + normal.dot(light).max(0.0) * 0.28).clamp(0.6, 1.0)
}

const VIEWPORT_SHADER: &str = r#"
struct Camera {
    view_proj: mat4x4<f32>,
};
@group(0) @binding(0) var<uniform> camera: Camera;
@group(1) @binding(0) var atlas_tex: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};
struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};
@vertex
fn vs_main(input: VertexIn) -> VertexOut {
    var output: VertexOut;
    output.position = camera.view_proj * vec4<f32>(input.position, 1.0);
    output.uv = input.uv;
    output.color = input.color;
    return output;
}
@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let pixel = textureSample(atlas_tex, atlas_sampler, input.uv);
    if (pixel.a < 0.005) {
        discard;
    }
    return vec4<f32>(pixel.rgb * input.color.rgb, pixel.a);
}
"#;
