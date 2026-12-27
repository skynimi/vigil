//! OpenGL resources are used only from the eframe paint callback.
use crate::{H, W, media::Pixels};
use eframe::{
    egui::*,
    egui_glow,
    glow::{self, HasContext},
};
use std::sync::{Arc, Mutex};
use std::time::Instant;
pub type Surface = Arc<Mutex<Renderer>>;
pub struct Renderer {
    program: glow::Program,
    vao: glow::VertexArray,
    texture: glow::Texture,
    last: Option<Instant>,
    pub upload: f32,
    pub draws: u64,
}
impl Renderer {
    pub fn create(gl: &glow::Context) -> Result<Surface, String> {
        // SAFETY: current eframe OpenGL context, on its render thread.
        unsafe {
            let program = gl.create_program()?;
            for (kind,source) in [(glow::VERTEX_SHADER,"#version 150
out vec2 uv;
void main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);uv=vec2(p.x,1.-p.y);gl_Position=vec4(p*2.-1.,0.,1.);}"
            ),(glow::FRAGMENT_SHADER,include_str!("glass.frag"))]{
                let shader=gl.create_shader(kind)?;
                gl.shader_source(shader,source);gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader){return Err(gl.get_shader_info_log(shader));}
                gl.attach_shader(program,shader);gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            let vao = gl.create_vertex_array()?;
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (p, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
            }
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGB8 as i32,
                W as i32,
                H as i32,
                0,
                glow::RGB,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            Ok(Arc::new(Mutex::new(Self {
                program,
                vao,
                texture,
                last: None,
                upload: 0.,
                draws: 0,
            })))
        }
    }
    pub fn destroy(&self, gl: &glow::Context) {
        // SAFETY: invoked from on_exit with the owning context still alive.
        unsafe {
            gl.delete_texture(self.texture);
            gl.delete_program(self.program);
            gl.delete_vertex_array(self.vao);
        }
    }
}
pub struct Backdrop<'a> {
    pub surface: &'a Surface,
    pub pixels: &'a Arc<Pixels>,
    pub image: Rect,
    pub dark: bool,
}
impl Backdrop<'_> {
    pub fn draw(&self, p: &Painter, rect: Rect, radius: f32) {
        let shared = self.surface.clone();
        let frame = self.pixels.clone();
        let img = self.image;
        let dark = self.dark;
        let callback = egui_glow::CallbackFn::new(move |_, painter| {
            let gl = painter.gl();
            let mut r = shared.lock().unwrap();
            // SAFETY: eframe has set the viewport/scissor for this callback.
            // RGB rows are 3840 bytes and have default four-byte alignment.
            unsafe {
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(r.texture));
                if r.last != Some(frame.time) {
                    let t = Instant::now();
                    gl.tex_sub_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        0,
                        0,
                        W as i32,
                        H as i32,
                        glow::RGB,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(&frame.rgb)),
                    );
                    r.upload = t.elapsed().as_secs_f32() * 1000.;
                    r.last = Some(frame.time);
                }
                if radius == 0. {
                    r.draws += 1;
                }
                gl.use_program(Some(r.program));
                gl.bind_vertex_array(Some(r.vao));
                let loc = |s| gl.get_uniform_location(r.program, s);
                gl.uniform_4_f32(
                    loc("params").as_ref(),
                    rect.width(),
                    rect.height(),
                    radius,
                    if dark { 1. } else { 0. },
                );
                gl.uniform_4_f32(
                    loc("crop").as_ref(),
                    (rect.left() - img.left()) / img.width(),
                    (rect.top() - img.top()) / img.height(),
                    rect.width() / img.width(),
                    rect.height() / img.height(),
                );
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.bind_vertex_array(None);
                gl.use_program(None);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
        });
        p.add(PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }
}
