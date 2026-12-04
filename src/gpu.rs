//! Vídeo desenhado direto na GPU.
//!
//! O ffmpeg entrega os quadros em YUV 4:2:0 (1,5 byte por pixel). Os três
//! planos sobem como texturas de um canal e um shader faz a conversão para
//! RGB, aplicando também rotação, espelhamento e o recorte do zoom digital.
//! Comparado ao caminho antigo (RGB24 no pipe → RGBA na CPU → textura de
//! 4 bytes/pixel) isso corta pela metade o tráfego do pipe, elimina a
//! conversão por pixel na CPU e reduz o envio para a GPU em ~2,7×.
//!
//! Se o shader não compilar (driver muito antigo), `available()` passa a
//! devolver `false` e o app volta a converter na CPU.

#![allow(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::{Duration, Instant};

use eframe::egui_glow;
use eframe::glow::{self, HasContext};
use egui::Rect;

use crate::video::{i420_len, Shared};

/// 0 = ainda não testado, 1 = funcionando, 2 = indisponível.
static STATE: AtomicU8 = AtomicU8::new(0);

pub fn available() -> bool {
    STATE.load(Ordering::Relaxed) != 2
}

/// Como desenhar um quadro.
#[derive(Clone, Copy, Debug)]
pub struct DrawOpts {
    /// Região visível em coordenadas *da tela* (já girada), 0..1.
    pub uv: Rect,
    /// Quartos de volta no sentido horário (0..=3).
    pub rotate: u8,
    pub mirror: bool,
    pub alpha: f32,
}

impl Default for DrawOpts {
    fn default() -> Self {
        Self { uv: Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), rotate: 0, mirror: false, alpha: 1.0 }
    }
}

struct Planes {
    tex: [glow::Texture; 3],
    w: usize,
    h: usize,
    seq: u64,
    full: bool,
    bt709: bool,
    src: Weak<Shared>,
    used: Instant,
}

struct Prog {
    program: glow::Program,
    vbo: glow::Buffer,
    vao: Option<glow::VertexArray>,
    a_pos: u32,
    u: HashMap<&'static str, Option<glow::UniformLocation>>,
    /// (formato interno, formato) das texturas de um canal.
    fmt: (i32, u32),
}

#[derive(Default)]
struct Renderer {
    prog: Option<Prog>,
    planes: HashMap<usize, Planes>,
    last_sweep: Option<Instant>,
}

static RENDERER: LazyLock<Mutex<Renderer>> = LazyLock::new(|| Mutex::new(Renderer::default()));

/// Agenda o desenho de `src` em `rect` (respeita o recorte do `painter`).
pub fn paint(painter: &egui::Painter, rect: Rect, src: &Arc<Shared>, opts: DrawOpts) {
    let src = src.clone();
    let cb = egui_glow::CallbackFn::new(move |_info, p| {
        if let Ok(mut r) = RENDERER.lock() {
            // SAFETY: chamado pelo egui_glow com o contexto GL atual; o estado
            // GL é restaurado pelo próprio egui_glow depois do callback.
            unsafe { r.draw(p.gl(), &src, opts) };
        }
    });
    painter.add(egui::PaintCallback { rect, callback: Arc::new(cb) });
}

fn shader_src(gl: &glow::Context) -> (String, String, bool) {
    let ver = egui_glow::ShaderVersion::get(gl);
    let new = ver.is_new_shader_interface();
    let head = format!(
        "{}{}",
        ver.version_declaration(),
        if ver.is_embedded() { "precision mediump float;\n" } else { "" }
    );
    let (vin, vout, fin) = if new { ("in", "out", "in") } else { ("attribute", "varying", "varying") };
    let vs = format!(
        r#"{head}
{vin} vec2 a_pos;
{vout} vec2 v_tc;
uniform vec4 u_uv;
uniform float u_rot;
uniform float u_mirror;
void main() {{
    vec2 d = vec2(mix(u_uv.x, u_uv.z, a_pos.x), mix(u_uv.y, u_uv.w, a_pos.y));
    if (u_mirror > 0.5) {{ d.x = 1.0 - d.x; }}
    vec2 s = d;
    if (u_rot > 2.5) {{ s = vec2(1.0 - d.y, d.x); }}
    else if (u_rot > 1.5) {{ s = vec2(1.0 - d.x, 1.0 - d.y); }}
    else if (u_rot > 0.5) {{ s = vec2(d.y, 1.0 - d.x); }}
    v_tc = s;
    gl_Position = vec4(a_pos.x * 2.0 - 1.0, 1.0 - a_pos.y * 2.0, 0.0, 1.0);
}}
"#
    );
    let (tex, out_decl, out) = if new { ("texture", "out vec4 o_color;\n", "o_color") } else { ("texture2D", "", "gl_FragColor") };
    let fs = format!(
        r#"{head}
{fin} vec2 v_tc;
{out_decl}uniform sampler2D u_y;
uniform sampler2D u_u;
uniform sampler2D u_v;
uniform float u_full;
uniform float u_709;
uniform float u_alpha;
void main() {{
    float y = {tex}(u_y, v_tc).r;
    float u = {tex}(u_u, v_tc).r - 0.5;
    float v = {tex}(u_v, v_tc).r - 0.5;
    if (u_full < 0.5) {{
        y = (y - 0.0627451) * 1.1643836;
        u = u * 1.1383929;
        v = v * 1.1383929;
    }}
    vec3 rgb;
    if (u_709 > 0.5) {{
        rgb = vec3(y + 1.5748 * v, y - 0.1873 * u - 0.4681 * v, y + 1.8556 * u);
    }} else {{
        rgb = vec3(y + 1.402 * v, y - 0.344136 * u - 0.714136 * v, y + 1.772 * u);
    }}
    {out} = vec4(clamp(rgb, 0.0, 1.0) * u_alpha, u_alpha);
}}
"#
    );
    (vs, fs, new)
}

unsafe fn compile(gl: &glow::Context) -> Result<Prog, String> {
    let (vs, fs, new) = shader_src(gl);
    let program = gl.create_program()?;
    let mut shaders = Vec::new();
    for (kind, src) in [(glow::VERTEX_SHADER, &vs), (glow::FRAGMENT_SHADER, &fs)] {
        let sh = gl.create_shader(kind)?;
        gl.shader_source(sh, src);
        gl.compile_shader(sh);
        if !gl.get_shader_compile_status(sh) {
            return Err(gl.get_shader_info_log(sh));
        }
        gl.attach_shader(program, sh);
        shaders.push(sh);
    }
    gl.link_program(program);
    if !gl.get_program_link_status(program) {
        return Err(gl.get_program_info_log(program));
    }
    for sh in shaders {
        gl.detach_shader(program, sh);
        gl.delete_shader(sh);
    }
    let a_pos = gl.get_attrib_location(program, "a_pos").ok_or("a_pos ausente")?;
    let mut u = HashMap::new();
    for name in ["u_uv", "u_rot", "u_mirror", "u_y", "u_u", "u_v", "u_full", "u_709", "u_alpha"] {
        u.insert(name, gl.get_uniform_location(program, name));
    }
    let vbo = gl.create_buffer()?;
    gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
    let quad: [f32; 8] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let bytes: Vec<u8> = quad.iter().flat_map(|f| f.to_le_bytes()).collect();
    gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
    gl.bind_buffer(glow::ARRAY_BUFFER, None);
    let vao = if new { gl.create_vertex_array().ok() } else { None };
    let fmt = if new { (glow::R8 as i32, glow::RED) } else { (glow::LUMINANCE as i32, glow::LUMINANCE) };
    Ok(Prog { program, vbo, vao, a_pos, u, fmt })
}

impl Renderer {
    unsafe fn draw(&mut self, gl: &glow::Context, src: &Arc<Shared>, o: DrawOpts) {
        if STATE.load(Ordering::Relaxed) == 2 {
            return;
        }
        if self.prog.is_none() {
            match compile(gl) {
                Ok(p) => {
                    self.prog = Some(p);
                    STATE.store(1, Ordering::Relaxed);
                }
                Err(e) => {
                    eprintln!("vídeo na GPU indisponível: {e}");
                    STATE.store(2, Ordering::Relaxed);
                    return;
                }
            }
        }
        self.sweep(gl);
        let fmt = self.prog.as_ref().map(|p| p.fmt).unwrap();
        let key = Arc::as_ptr(src) as usize;

        // envia o quadro novo (uma vez por quadro, mesmo se desenhado 2×)
        {
            let Ok(inner) = src.inner.lock() else { return };
            let (w, h) = (inner.w, inner.h);
            if inner.seq == 0 || w == 0 || h == 0 || inner.buf.len() < i420_len(w, h) {
                return;
            }
            let stale = self
                .planes
                .get(&key)
                .map(|p| p.w != w || p.h != h || !p.src.ptr_eq(&Arc::downgrade(src)))
                .unwrap_or(true);
            if stale {
                if let Some(old) = self.planes.remove(&key) {
                    for t in old.tex {
                        gl.delete_texture(t);
                    }
                }
                let mut tex = Vec::with_capacity(3);
                for (pw, ph) in [(w, h), (w.div_ceil(2), h.div_ceil(2)), (w.div_ceil(2), h.div_ceil(2))] {
                    let Ok(t) = gl.create_texture() else { return };
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    for (k, v) in [
                        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                    ] {
                        gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
                    }
                    gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        fmt.0,
                        pw as i32,
                        ph as i32,
                        0,
                        fmt.1,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(None),
                    );
                    tex.push(t);
                }
                self.planes.insert(
                    key,
                    Planes {
                        tex: [tex[0], tex[1], tex[2]],
                        w,
                        h,
                        seq: 0,
                        full: false,
                        bt709: true,
                        src: Arc::downgrade(src),
                        used: Instant::now(),
                    },
                );
            }
            let p = self.planes.get_mut(&key).unwrap();
            p.used = Instant::now();
            p.full = inner.full_range;
            p.bt709 = inner.bt709;
            if p.seq != inner.seq {
                p.seq = inner.seq;
                let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
                let (yp, rest) = inner.buf.split_at(w * h);
                let (up, vp) = rest.split_at(cw * ch);
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                for (t, data, pw, ph) in [(p.tex[0], yp, w, h), (p.tex[1], up, cw, ch), (p.tex[2], &vp[..cw * ch], cw, ch)] {
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    gl.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        pw as i32,
                        ph as i32,
                        fmt.1,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(data)),
                    );
                }
            }
        }

        let (Some(prog), Some(p)) = (self.prog.as_ref(), self.planes.get(&key)) else { return };
        gl.use_program(Some(prog.program));
        if let Some(vao) = prog.vao {
            gl.bind_vertex_array(Some(vao));
        }
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(prog.vbo));
        gl.enable_vertex_attrib_array(prog.a_pos);
        gl.vertex_attrib_pointer_f32(prog.a_pos, 2, glow::FLOAT, false, 8, 0);
        let u = |n: &str| prog.u.get(n).and_then(|x| x.as_ref());
        gl.uniform_4_f32(u("u_uv"), o.uv.min.x, o.uv.min.y, o.uv.max.x, o.uv.max.y);
        gl.uniform_1_f32(u("u_rot"), (o.rotate % 4) as f32);
        gl.uniform_1_f32(u("u_mirror"), if o.mirror { 1.0 } else { 0.0 });
        gl.uniform_1_f32(u("u_full"), if p.full { 1.0 } else { 0.0 });
        gl.uniform_1_f32(u("u_709"), if p.bt709 { 1.0 } else { 0.0 });
        gl.uniform_1_f32(u("u_alpha"), o.alpha.clamp(0.0, 1.0));
        for (k, name) in ["u_y", "u_u", "u_v"].iter().enumerate() {
            gl.active_texture(glow::TEXTURE0 + k as u32);
            gl.bind_texture(glow::TEXTURE_2D, Some(p.tex[k]));
            gl.uniform_1_i32(u(name), k as i32);
        }
        gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        gl.disable_vertex_attrib_array(prog.a_pos);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        if prog.vao.is_some() {
            gl.bind_vertex_array(None);
        }
    }

    /// Libera texturas de fluxos fechados ou sem uso.
    unsafe fn sweep(&mut self, gl: &glow::Context) {
        if self.last_sweep.map(|t| t.elapsed() < Duration::from_secs(1)).unwrap_or(false) {
            return;
        }
        self.last_sweep = Some(Instant::now());
        let dead: Vec<usize> = self
            .planes
            .iter()
            .filter(|(_, p)| p.src.strong_count() == 0 || p.used.elapsed() > Duration::from_secs(5))
            .map(|(k, _)| *k)
            .collect();
        for k in dead {
            if let Some(p) = self.planes.remove(&k) {
                for t in p.tex {
                    gl.delete_texture(t);
                }
            }
        }
    }
}
