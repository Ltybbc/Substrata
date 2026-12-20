//! Safe custom shader compiler (`naga` WGSL + GLSL/Shadertoy/ISF), error-scoped GPU pipeline
//! builder, and live hot-reload registry.

use naga::valid::{Capabilities, ValidationFlags, Validator};
use shared_protocol::custom_shader::{
    is_supported_shader_ext, normalize_shader_slug, parse_custom_shader_metadata,
    shader_kind_from_ext, MAX_CUSTOM_SHADER_BYTES,
};
use shared_protocol::ipc::{
    CustomShaderDiagnostic, CustomShaderKind, CustomShaderMeta, CustomShaderParamKind,
    CustomShaderParamMeta,
};
use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{info, warn};
use wgpu::{
    ColorTargetState, ColorWrites, Device, ErrorFilter, FragmentState, MultisampleState,
    PipelineCompilationOptions, PipelineLayout, PrimitiveState, RenderPipeline,
    RenderPipelineDescriptor, ShaderModule, ShaderModuleDescriptor, ShaderSource, TextureFormat,
    VertexState,
};

/// Minimal fullscreen-triangle vertex shader paired with GLSL fragment modules.
/// Contains zero uniform bindings so GLSL shaders only need `@group(0)` (`ShadertoyUniforms` + `iChannel0`).
pub const FULLSCREEN_VS_WGSL: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -3.0),
        vec2<f32>(-1.0,  1.0),
        vec2<f32>( 3.0,  1.0)
    );
    let p = positions[vid];
    var out: VsOut;
    out.pos = vec4<f32>(p, 0.0, 1.0);
    out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);
    return out;
}
"#;

/// Compiled and `naga`-validated shader module ready for error-scoped `wgpu` pipeline creation.
pub struct CompiledCustomShader {
    pub kind: CustomShaderKind,
    pub module: naga::Module,
    pub vertex_entry: Option<String>,
    pub fragment_entry: String,
}

/// Active GPU pipelines for a custom shader across offscreen Post-FX, direct swapchain fast-path,
/// and PNG snapshots.
pub enum CustomShaderPipelines {
    Wgsl {
        offscreen: RenderPipeline,
        direct: RenderPipeline,
        snapshot: RenderPipeline,
    },
    Glsl {
        offscreen: RenderPipeline,
        direct: RenderPipeline,
        snapshot: RenderPipeline,
    },
}

pub struct CustomShaderLayouts<'a> {
    pub wgsl_pipeline_layout: &'a PipelineLayout,
    pub glsl_pipeline_layout: &'a PipelineLayout,
    pub fullscreen_vs_module: &'a ShaderModule,
    pub offscreen_format: TextureFormat,
    pub surface_format: TextureFormat,
    pub snapshot_format: TextureFormat,
}

struct CustomShaderEntry {
    path: PathBuf,
    pipelines: Option<CustomShaderPipelines>,
    diagnostic: Option<CustomShaderDiagnostic>,
}

/// In-memory registry of discovered custom shaders, their compiled GPU pipelines, and last diagnostics.
pub struct CustomShaderManager {
    shaders_dir: PathBuf,
    entries: HashMap<String, CustomShaderEntry>,
}

impl CustomShaderManager {
    pub fn new(shaders_dir: PathBuf) -> Self {
        Self {
            shaders_dir,
            entries: HashMap::new(),
        }
    }

    pub fn get_pipelines(&self, slug: &str) -> Option<&CustomShaderPipelines> {
        self.entries.get(slug).and_then(|e| e.pipelines.as_ref())
    }

    pub fn diagnostics(&self) -> Vec<CustomShaderDiagnostic> {
        let mut out: Vec<CustomShaderDiagnostic> = self
            .entries
            .values()
            .filter_map(|e| e.diagnostic.clone())
            .collect();
        out.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.file_name.cmp(&b.file_name)));
        out
    }

    /// Scans the entire `shaders/` directory and reloads every supported custom shader file.
    pub fn reload_all(&mut self, device: &Device, layouts: &CustomShaderLayouts<'_>) {
        let Ok(read_dir) = fs::read_dir(&self.shaders_dir) else {
            self.entries.clear();
            return;
        };

        let mut seen_slugs = Vec::new();
        for entry in read_dir.filter_map(|e| e.ok()) {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !is_supported_shader_ext(ext) {
                continue;
            }
            if let Some(slug) = path.file_stem().and_then(|s| s.to_str()).map(normalize_shader_slug)
            {
                seen_slugs.push(slug);
            }
            self.reload_file(&path, device, layouts);
        }

        self.entries.retain(|slug, _| seen_slugs.contains(slug));
    }

    /// Compiles and hot-swaps a single shader file.
    /// On failure, preserves any previously compiled working pipeline and records the diagnostic.
    pub fn reload_file(&mut self, path: &Path, device: &Device, layouts: &CustomShaderLayouts<'_>) {
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return;
        };
        let Some(kind) = shader_kind_from_ext(ext) else {
            return;
        };
        let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        let Some(stem) = path.file_stem().and_then(|n| n.to_str()) else {
            return;
        };
        let slug = normalize_shader_slug(stem);

        let file_len = match fs::metadata(path) {
            Ok(m) => m.len() as usize,
            Err(err) => {
                let diag = CustomShaderDiagnostic {
                    slug: slug.clone(),
                    file_name: file_name.to_string(),
                    line: None,
                    column: None,
                    message: format!("Failed to inspect shader file: {err}"),
                };
                self.record_error(&slug, path, diag);
                return;
            }
        };

        if file_len > MAX_CUSTOM_SHADER_BYTES {
            let diag = CustomShaderDiagnostic {
                slug: slug.clone(),
                file_name: file_name.to_string(),
                line: None,
                column: None,
                message: format!(
                    "Shader exceeds 256 KB limit ({file_len} > {MAX_CUSTOM_SHADER_BYTES} bytes)"
                ),
            };
            self.record_error(&slug, path, diag);
            return;
        }

        let source = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(err) => {
                let diag = CustomShaderDiagnostic {
                    slug: slug.clone(),
                    file_name: file_name.to_string(),
                    line: None,
                    column: None,
                    message: format!("Failed to read shader file: {err}"),
                };
                self.record_error(&slug, path, diag);
                return;
            }
        };

        let meta = parse_custom_shader_metadata(&slug, file_name, path, kind, &source);
        let compiled = match kind {
            CustomShaderKind::Wgsl => compile_wgsl_source(&meta, &source),
            CustomShaderKind::Glsl => compile_glsl_source(&meta, &source),
        };

        let compiled = match compiled {
            Ok(c) => c,
            Err(diag) => {
                warn!(
                    slug = %slug,
                    file = %file_name,
                    line = ?diag.line,
                    "Custom shader failed validation: {}",
                    diag.message
                );
                self.record_error(&slug, path, diag);
                return;
            }
        };

        match build_custom_shader_pipelines(device, layouts, &meta, compiled) {
            Ok(pipelines) => {
                info!(slug = %slug, file = %file_name, ?kind, "Compiled custom shader pipeline");
                self.entries.insert(
                    slug,
                    CustomShaderEntry {
                        path: path.to_path_buf(),
                        pipelines: Some(pipelines),
                        diagnostic: None,
                    },
                );
            }
            Err(diag) => {
                warn!(
                    slug = %slug,
                    file = %file_name,
                    "Custom shader GPU pipeline creation failed: {}",
                    diag.message
                );
                self.record_error(&slug, path, diag);
            }
        }
    }

    pub fn remove_by_path(&mut self, path: &Path) -> bool {
        let mut removed_slug = None;
        for (slug, entry) in &self.entries {
            if entry.path == path {
                removed_slug = Some(slug.clone());
                break;
            }
        }
        if let Some(slug) = removed_slug {
            self.entries.remove(&slug);
            info!(%slug, "Removed deleted custom shader");
            return true;
        }
        false
    }

    fn record_error(
        &mut self,
        slug: &str,
        path: &Path,
        diag: CustomShaderDiagnostic,
    ) {
        if let Some(existing) = self.entries.get_mut(slug) {
            // Preserve the previous working pipeline on hot-reload error.
            existing.diagnostic = Some(diag);
        } else {
            self.entries.insert(
                slug.to_string(),
                CustomShaderEntry {
                    path: path.to_path_buf(),
                    pipelines: None,
                    diagnostic: Some(diag),
                },
            );
        }
    }
}

/// Compiles and validates a native WGSL shader, automatically prepending Substrata uniforms,
/// `obstacle_tex`, `iChannel0`, param helpers, and the fullscreen vertex shader if `@vertex` is absent.
pub fn compile_wgsl_source(
    meta: &CustomShaderMeta,
    source: &str,
) -> Result<CompiledCustomShader, CustomShaderDiagnostic> {
    if source.len() > MAX_CUSTOM_SHADER_BYTES {
        return Err(CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line: None,
            column: None,
            message: format!(
                "Shader exceeds 256 KB limit ({} > {MAX_CUSTOM_SHADER_BYTES} bytes)",
                source.len()
            ),
        });
    }

    let needs_prelude = !source.contains("@vertex");
    let (wrapped, prelude_lines) = if needs_prelude {
        let prelude = build_wgsl_prelude(&meta.params);
        let lines = count_newlines(&prelude);
        let mut combined = String::with_capacity(prelude.len() + source.len() + 1);
        combined.push_str(&prelude);
        combined.push_str(source);
        (combined, lines)
    } else {
        (source.to_string(), 0)
    };

    let user_line_count = count_lines(source);
    let module = naga::front::wgsl::parse_str(&wrapped).map_err(|err| {
        let (line, column) = err
            .location(&wrapped)
            .map(|loc| {
                (
                    adjust_line(loc.line_number, prelude_lines, user_line_count),
                    Some(loc.line_position),
                )
            })
            .unwrap_or((None, None));
        CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line,
            column,
            message: err.message().to_string(),
        }
    })?;

    validate_naga_module(&module, &wrapped, prelude_lines, user_line_count, meta)?;

    let vertex_entry = module
        .entry_points
        .iter()
        .find(|ep| ep.stage == naga::ShaderStage::Vertex)
        .map(|ep| ep.name.clone());
    let fragment_entry = module
        .entry_points
        .iter()
        .find(|ep| ep.stage == naga::ShaderStage::Fragment)
        .map(|ep| ep.name.clone())
        .ok_or_else(|| CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line: None,
            column: None,
            message: "WGSL shader is missing a @fragment entry point".to_string(),
        })?;

    if vertex_entry.is_none() {
        return Err(CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line: None,
            column: None,
            message: "WGSL shader is missing a @vertex entry point".to_string(),
        });
    }

    Ok(CompiledCustomShader {
        kind: CustomShaderKind::Wgsl,
        module,
        vertex_entry,
        fragment_entry,
    })
}

/// Compiles and validates a GLSL / Shadertoy (`mainImage`) / ISF fragment shader into a `naga::Module`,
/// preserving exact user line numbers via `prelude_lines` offset tracking.
pub fn compile_glsl_source(
    meta: &CustomShaderMeta,
    source: &str,
) -> Result<CompiledCustomShader, CustomShaderDiagnostic> {
    if source.len() > MAX_CUSTOM_SHADER_BYTES {
        return Err(CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line: None,
            column: None,
            message: format!(
                "Shader exceeds 256 KB limit ({} > {MAX_CUSTOM_SHADER_BYTES} bytes)",
                source.len()
            ),
        });
    }

    let sanitized_user = strip_glsl_version_preserving_lines(source);
    let has_main_image = contains_main_image_signature(&sanitized_user);
    let prelude = build_glsl_prelude(&meta.params, &sanitized_user, has_main_image);
    let prelude_lines = count_newlines(&prelude);

    let mut wrapped = String::with_capacity(prelude.len() + sanitized_user.len() + 320);
    wrapped.push_str(&prelude);
    wrapped.push_str(&sanitized_user);
    if has_main_image {
        wrapped.push_str(
            "\nvoid main() {\n\
                 vec2 _fc = vec2(gl_FragCoord.x, _u._iResolution.y - gl_FragCoord.y);\n\
                 vec4 _col = vec4(0.0, 0.0, 0.0, 1.0);\n\
                 mainImage(_col, _fc);\n\
                 _substrata_frag_color = vec4(_col.rgb, 1.0);\n\
             }\n",
        );
    }

    let user_line_count = count_lines(source);
    let options = naga::front::glsl::Options::from(naga::ShaderStage::Fragment);
    let mut frontend = naga::front::glsl::Frontend::default();
    let module = frontend.parse(&options, &wrapped).map_err(|errs| {
        let (line, column, message) = if let Some(first) = errs.errors.first() {
            let loc = if first.meta.is_defined() {
                first.location(&wrapped)
            } else {
                None
            };
            let (l, c) = loc
                .map(|loc| {
                    (
                        adjust_line(loc.line_number, prelude_lines, user_line_count),
                        Some(loc.line_position),
                    )
                })
                .unwrap_or((None, None));
            (l, c, format!("{}", first.kind))
        } else {
            (None, None, "GLSL parse error".to_string())
        };
        CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line,
            column,
            message,
        }
    })?;

    validate_naga_module(&module, &wrapped, prelude_lines, user_line_count, meta)?;

    let fragment_entry = module
        .entry_points
        .iter()
        .find(|ep| ep.stage == naga::ShaderStage::Fragment)
        .map(|ep| ep.name.clone())
        .ok_or_else(|| CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line: None,
            column: None,
            message: "GLSL shader is missing a fragment main() entry point".to_string(),
        })?;

    Ok(CompiledCustomShader {
        kind: CustomShaderKind::Glsl,
        module,
        vertex_entry: None,
        fragment_entry,
    })
}

fn validate_naga_module(
    module: &naga::Module,
    wrapped: &str,
    prelude_lines: u32,
    user_line_count: u32,
    meta: &CustomShaderMeta,
) -> Result<(), CustomShaderDiagnostic> {
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    validator.validate(module).map_err(|val_err| {
        let (line, column) = val_err
            .location(wrapped)
            .map(|loc| {
                (
                    adjust_line(loc.line_number, prelude_lines, user_line_count),
                    Some(loc.line_position),
                )
            })
            .unwrap_or((None, None));
        CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line,
            column,
            message: val_err.as_inner().to_string(),
        }
    })?;
    Ok(())
}

/// Builds GPU `RenderPipeline`s inside `ErrorFilter::Internal` + `ErrorFilter::Validation`
/// scopes so malformed driver lowered code cannot panic or crash the renderer process.
pub fn build_custom_shader_pipelines(
    device: &Device,
    layouts: &CustomShaderLayouts<'_>,
    meta: &CustomShaderMeta,
    compiled: CompiledCustomShader,
) -> Result<CustomShaderPipelines, CustomShaderDiagnostic> {
    let int_guard = device.push_error_scope(ErrorFilter::Internal);
    let val_guard = device.push_error_scope(ErrorFilter::Validation);

    let module = device.create_shader_module(ShaderModuleDescriptor {
        label: Some(&format!("custom:{}", meta.slug)),
        source: ShaderSource::Naga(Cow::Owned(compiled.module)),
    });

    let pipelines = match compiled.kind {
        CustomShaderKind::Wgsl => {
            let vs_entry = compiled.vertex_entry.as_deref().unwrap_or("vs_main");
            let fs_entry = compiled.fragment_entry.as_str();
            let make = |format: TextureFormat, suffix: &str| {
                device.create_render_pipeline(&RenderPipelineDescriptor {
                    label: Some(&format!("Custom WGSL {} {suffix}", meta.slug)),
                    layout: Some(layouts.wgsl_pipeline_layout),
                    vertex: VertexState {
                        module: &module,
                        entry_point: Some(vs_entry),
                        compilation_options: PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(FragmentState {
                        module: &module,
                        entry_point: Some(fs_entry),
                        compilation_options: PipelineCompilationOptions::default(),
                        targets: &[Some(ColorTargetState {
                            format,
                            blend: None,
                            write_mask: ColorWrites::ALL,
                        })],
                    }),
                    primitive: PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            CustomShaderPipelines::Wgsl {
                offscreen: make(layouts.offscreen_format, "Offscreen"),
                direct: make(layouts.surface_format, "Direct"),
                snapshot: make(layouts.snapshot_format, "Snapshot"),
            }
        }
        CustomShaderKind::Glsl => {
            let fs_entry = compiled.fragment_entry.as_str();
            let make = |format: TextureFormat, suffix: &str| {
                device.create_render_pipeline(&RenderPipelineDescriptor {
                    label: Some(&format!("Custom GLSL {} {suffix}", meta.slug)),
                    layout: Some(layouts.glsl_pipeline_layout),
                    vertex: VertexState {
                        module: layouts.fullscreen_vs_module,
                        entry_point: Some("vs_main"),
                        compilation_options: PipelineCompilationOptions::default(),
                        buffers: &[],
                    },
                    fragment: Some(FragmentState {
                        module: &module,
                        entry_point: Some(fs_entry),
                        compilation_options: PipelineCompilationOptions::default(),
                        targets: &[Some(ColorTargetState {
                            format,
                            blend: None,
                            write_mask: ColorWrites::ALL,
                        })],
                    }),
                    primitive: PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
            CustomShaderPipelines::Glsl {
                offscreen: make(layouts.offscreen_format, "Offscreen"),
                direct: make(layouts.surface_format, "Direct"),
                snapshot: make(layouts.snapshot_format, "Snapshot"),
            }
        }
    };

    // Pop error scopes strictly in LIFO order.
    let val_err = pollster::block_on(val_guard.pop());
    let int_err = pollster::block_on(int_guard.pop());

    if let Some(err) = val_err.or(int_err) {
        return Err(CustomShaderDiagnostic {
            slug: meta.slug.clone(),
            file_name: meta.file_name.clone(),
            line: None,
            column: None,
            message: err.to_string(),
        });
    }

    Ok(pipelines)
}

fn build_wgsl_prelude(params: &[CustomShaderParamMeta]) -> String {
    let mut s = String::from(
        "struct ShaderUniforms {\n\
             palette: array<vec4<f32>, 4>,\n\
             uv_offset: vec2<f32>,\n\
             uv_scale: vec2<f32>,\n\
             cursor_uv: vec2<f32>,\n\
             resolution: vec2<f32>,\n\
             time: f32,\n\
             aspect: f32,\n\
             speed: f32,\n\
             intensity: f32,\n\
             cursor_reactivity: f32,\n\
             audio_reactivity: f32,\n\
             audio_bass: f32,\n\
             audio_mid: f32,\n\
             audio_high: f32,\n\
             audio_overall: f32,\n\
             monitor_index: u32,\n\
             _pad: f32,\n\
             spectrum: array<vec4<f32>, 16>,\n\
             custom_params: array<vec4<f32>, 4>,\n\
         };\n\
         @group(0) @binding(0) var<uniform> u: ShaderUniforms;\n\
         struct InteractionUniforms {\n\
             brush_uv: vec2<f32>,\n\
             prev_brush_uv: vec2<f32>,\n\
             brush_mode: u32,\n\
             paint_flags: u32,\n\
             brush_size: f32,\n\
             sim_density: f32,\n\
             dt_sec: f32,\n\
             time: f32,\n\
             sim_width: u32,\n\
             sim_height: u32,\n\
             active_count: u32,\n\
             overlay_opacity: f32,\n\
             vortex_force: f32,\n\
             _pad2: u32,\n\
         };\n\
         @group(1) @binding(0) var<uniform> interact: InteractionUniforms;\n\
         @group(1) @binding(1) var interact_sampler: sampler;\n\
         @group(1) @binding(2) var obstacle_tex: texture_2d<f32>;\n\
         @group(2) @binding(1) var ichannel0_tex: texture_2d<f32>;\n\
         @group(2) @binding(2) var ichannel0_sampler: sampler;\n\
         struct VsOut {\n\
             @builtin(position) pos: vec4<f32>,\n\
             @location(0) uv: vec2<f32>,\n\
         };\n\
         @vertex fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {\n\
             var positions = array<vec2<f32>, 3>(vec2<f32>(-1.0, -3.0), vec2<f32>(-1.0, 1.0), vec2<f32>(3.0, 1.0));\n\
             let p = positions[vid];\n\
             var out: VsOut;\n\
             out.pos = vec4<f32>(p, 0.0, 1.0);\n\
             out.uv = vec2<f32>((p.x + 1.0) * 0.5, (1.0 - p.y) * 0.5);\n\
             return out;\n\
         }\n\
         fn sample_spectrum(x: f32) -> f32 {\n\
             let idx = clamp(i32(x * 63.0), 0, 63);\n\
             let v = u.spectrum[idx / 4];\n\
             let comp = idx % 4;\n\
             if (comp == 0) { return v.x; }\n\
             if (comp == 1) { return v.y; }\n\
             if (comp == 2) { return v.z; }\n\
             return v.w;\n\
         }\n\
         fn substrata_param(idx: u32) -> f32 {\n\
             let v = u.custom_params[min(idx / 4u, 3u)];\n\
             let c = idx % 4u;\n\
             if (c == 0u) { return v.x; }\n\
             if (c == 1u) { return v.y; }\n\
             if (c == 2u) { return v.z; }\n\
             return v.w;\n\
         }\n\
         fn substrata_param_vec4(row: u32) -> vec4<f32> {\n\
             return u.custom_params[min(row, 3u)];\n\
         }\n",
    );

    for p in params {
        let row = p.slot / 4;
        let comp = match p.slot % 4 {
            0 => 'x',
            1 => 'y',
            2 => 'z',
            _ => 'w',
        };
        match p.kind {
            CustomShaderParamKind::Float { .. } => {
                s.push_str(&format!(
                    "fn param_{}() -> f32 {{ return u.custom_params[{row}].{comp}; }}\n",
                    p.name
                ));
            }
            CustomShaderParamKind::Bool { .. } => {
                s.push_str(&format!(
                    "fn param_{}() -> bool {{ return u.custom_params[{row}].{comp} > 0.5; }}\n",
                    p.name
                ));
            }
            CustomShaderParamKind::Color { .. } => {
                s.push_str(&format!(
                    "fn param_{}() -> vec4<f32> {{ return u.custom_params[{row}]; }}\n",
                    p.name
                ));
            }
        }
    }
    s
}

fn build_glsl_prelude(
    params: &[CustomShaderParamMeta],
    sanitized_user: &str,
    has_main_image: bool,
) -> String {
    let mut s = String::from(
        "#version 450\n\
         layout(location = 0) in vec2 v_uv;\n\
         layout(location = 0) out vec4 _substrata_frag_color;\n\
         layout(set = 0, binding = 0, std140) uniform _SubstrataShadertoyUbo {\n\
             vec4 _iResolution;\n\
             float _iTime;\n\
             float _iTimeDelta;\n\
             int _iFrame;\n\
             float _iFrameRate;\n\
             vec4 _iMouse;\n\
             vec4 _iDate;\n\
             vec4 _custom_params[4];\n\
             vec4 _palette[4];\n\
             vec4 _audio_bands;\n\
         } _u;\n\
         layout(set = 0, binding = 1) uniform texture2D _substrata_ich0_tex;\n\
         layout(set = 0, binding = 2) uniform sampler _substrata_ich0_samp;\n\
         #define iResolution (_u._iResolution.xyz)\n\
         #define iTime (_u._iTime)\n\
         #define iTimeDelta (_u._iTimeDelta)\n\
         #define iFrame (_u._iFrame)\n\
         #define iFrameRate (_u._iFrameRate)\n\
         #define iMouse (_u._iMouse)\n\
         #define iDate (_u._iDate)\n\
         #define iChannel0 sampler2D(_substrata_ich0_tex, _substrata_ich0_samp)\n\
         #define TIME (_u._iTime)\n\
         #define RENDERSIZE (_u._iResolution.xy)\n\
         #define isf_FragNormCoord vec2(v_uv.x, 1.0 - v_uv.y)\n\
         #define IMG_NORM_PIXEL(img, coord) texture(img, (coord))\n\
         #define IMG_PIXEL(img, coord) texture(img, (coord) / max(_u._iResolution.xy, vec2(1.0)))\n",
    );
    if !has_main_image {
        s.push_str("#define gl_FragColor _substrata_frag_color\n");
    }

    for p in params {
        if has_explicit_glsl_uniform(sanitized_user, &p.name) {
            continue;
        }
        let row = p.slot / 4;
        let comp = match p.slot % 4 {
            0 => 'x',
            1 => 'y',
            2 => 'z',
            _ => 'w',
        };
        match p.kind {
            CustomShaderParamKind::Float { .. } => {
                s.push_str(&format!(
                    "#define {} (_u._custom_params[{row}].{comp})\n",
                    p.name
                ));
            }
            CustomShaderParamKind::Bool { .. } => {
                s.push_str(&format!(
                    "#define {} (_u._custom_params[{row}].{comp} > 0.5)\n",
                    p.name
                ));
            }
            CustomShaderParamKind::Color { .. } => {
                s.push_str(&format!("#define {} (_u._custom_params[{row}])\n", p.name));
            }
        }
    }
    s
}

fn strip_glsl_version_preserving_lines(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + 16);
    for (idx, line) in source.split('\n').enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let trimmed = line.trim_start();
        if trimmed.starts_with("#version") {
            out.push_str("// stripped #version");
        } else {
            out.push_str(line);
        }
    }
    out
}

fn has_explicit_glsl_uniform(source: &str, name: &str) -> bool {
    for line in source.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("uniform ") {
            if rest.contains(name) && rest.contains(';') {
                return true;
            }
        }
    }
    false
}

/// Regex-free detection of Shadertoy's `void mainImage(` signature outside comments.
fn contains_main_image_signature(source: &str) -> bool {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut in_line_comment = false;
    let mut in_block_comment = false;

    while i < len {
        if in_line_comment {
            if bytes[i] == b'\n' {
                in_line_comment = false;
            }
            i += 1;
            continue;
        }
        if in_block_comment {
            if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                in_block_comment = false;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            in_line_comment = true;
            i += 2;
            continue;
        }
        if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            in_block_comment = true;
            i += 2;
            continue;
        }

        if source[i..].starts_with("mainImage") {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let after_idx = i + "mainImage".len();
            let after_ok = after_idx >= len || !is_ident_byte(bytes[after_idx]);
            if before_ok && after_ok {
                let mut j = after_idx;
                while j < len && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < len && bytes[j] == b'(' {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn count_newlines(s: &str) -> u32 {
    s.bytes().filter(|&b| b == b'\n').count() as u32
}

fn count_lines(s: &str) -> u32 {
    if s.is_empty() {
        1
    } else {
        count_newlines(s) + 1
    }
}

fn adjust_line(raw_line: u32, prelude_lines: u32, user_line_count: u32) -> Option<u32> {
    if raw_line > prelude_lines {
        let user_line = raw_line - prelude_lines;
        Some(user_line.clamp(1, user_line_count.max(1)))
    } else {
        Some(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_protocol::custom_shader::EXAMPLE_CUSTOM_SHADERS;

    #[test]
    fn compiles_and_validates_all_starter_custom_shaders_with_naga() {
        for (file_name, src) in EXAMPLE_CUSTOM_SHADERS {
            let ext = Path::new(file_name).extension().unwrap().to_str().unwrap();
            let kind = shader_kind_from_ext(ext).unwrap();
            let slug = normalize_shader_slug(
                Path::new(file_name).file_stem().unwrap().to_str().unwrap(),
            );
            let meta = parse_custom_shader_metadata(&slug, file_name, Path::new(file_name), kind, src);
            let res = match kind {
                CustomShaderKind::Wgsl => compile_wgsl_source(&meta, src),
                CustomShaderKind::Glsl => compile_glsl_source(&meta, src),
            };
            assert!(
                res.is_ok(),
                "Starter shader {file_name} failed to compile/validate: {:?}",
                res.err()
            );
        }
    }

    #[test]
    fn broken_wgsl_returns_diagnostic_with_exact_user_line_number() {
        let broken = "// @name Broken WGSL\n\
                      // line 2 ok\n\
                      @fragment\n\
                      fn fs_main(in: VsOut) -> @location(0) vec4<f32> {\n\
                          let x: f32 = unknown_symbol;\n\
                          return vec4<f32>(x, 0.0, 0.0, 1.0);\n\
                      }\n";
        let meta = parse_custom_shader_metadata(
            "broken_wgsl",
            "broken_wgsl.wgsl",
            Path::new("broken_wgsl.wgsl"),
            CustomShaderKind::Wgsl,
            broken,
        );
        let diag = compile_wgsl_source(&meta, broken)
            .err()
            .expect("broken WGSL must fail validation");
        assert_eq!(diag.slug, "broken_wgsl");
        assert_eq!(diag.file_name, "broken_wgsl.wgsl");
        assert_eq!(diag.line, Some(5), "expected error on user line 5, got {diag:?}");
        assert!(!diag.message.is_empty());
    }

    #[test]
    fn broken_glsl_returns_diagnostic_with_exact_user_line_number() {
        let broken = "// line 1 comment\n\
                      // line 2 comment\n\
                      void mainImage(out vec4 fragColor, in vec2 fragCoord) {\n\
                          float x = missing_var + 1.0;\n\
                          fragColor = vec4(x, 0.0, 0.0, 1.0);\n\
                      }\n";
        let meta = parse_custom_shader_metadata(
            "broken_glsl",
            "broken_glsl.glsl",
            Path::new("broken_glsl.glsl"),
            CustomShaderKind::Glsl,
            broken,
        );
        let diag = compile_glsl_source(&meta, broken)
            .err()
            .expect("broken GLSL must fail compilation");
        assert_eq!(diag.slug, "broken_glsl");
        assert_eq!(diag.file_name, "broken_glsl.glsl");
        assert_eq!(diag.line, Some(4), "expected error on user line 4, got {diag:?}");
        assert!(!diag.message.is_empty());
    }

    #[test]
    fn oversized_shader_is_rejected_without_panic() {
        let huge = " ".repeat(MAX_CUSTOM_SHADER_BYTES + 128);
        let meta = CustomShaderMeta {
            slug: "huge".to_string(),
            name: "Huge".to_string(),
            file_name: "huge.wgsl".to_string(),
            path: "huge.wgsl".to_string(),
            kind: CustomShaderKind::Wgsl,
            params: Vec::new(),
            default_custom_params: [[0.0; 4]; 4],
            diagnostic: None,
        };
        let diag = compile_wgsl_source(&meta, &huge)
            .err()
            .expect("oversized shader must be rejected");
        assert!(diag.message.contains("256 KB"));
    }

    #[test]
    fn fullscreen_vs_wgsl_parses_and_validates() {
        let module = naga::front::wgsl::parse_str(FULLSCREEN_VS_WGSL).expect("parse VS");
        let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
        validator.validate(&module).expect("validate VS");
    }
}
