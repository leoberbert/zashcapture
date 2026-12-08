//! GPU regression: font-atlas growth must not corrupt existing text or image textures.
//! Run: cargo run --release --example render_regression -- /path/to/font.ttf /tmp/render.png
use macroquad::prelude::*;

fn conf() -> Conf {
    Conf {
        window_title: "ZashCapture: regressão de cores".into(),
        window_width: 640,
        window_height: 240,
        platform: miniquad::conf::Platform {
            swap_interval: Some(0),
            ..Default::default()
        },
        ..Default::default()
    }
}

fn draw_sample(font: &Font, texture: &Texture2D) {
    clear_background(Color::from_rgba(20, 26, 38, 255));
    draw_texture_ex(
        texture,
        12.,
        70.,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(180., 120.)),
            ..Default::default()
        },
    );
    draw_text_ex(
        "Arquivo  Capturar  Editar  Cores  Configurações",
        12.,
        36.,
        TextParams {
            font: Some(font),
            font_size: 18,
            color: WHITE,
            ..Default::default()
        },
    );
}

#[macroquad::main(conf)]
async fn main() {
    let args: Vec<_> = std::env::args().collect();
    let font = load_ttf_font(&args[1]).await.unwrap();
    let texture = Texture2D::from_rgba8(
        2,
        2,
        &[
            230, 40, 60, 255, 20, 190, 90, 255, 30, 100, 230, 255, 245, 180, 30, 255,
        ],
    );
    texture.set_filter(FilterMode::Nearest);
    draw_sample(&font, &texture);
    next_frame().await;
    draw_sample(&font, &texture);
    let before = get_screen_data();
    // Delete a texture while it is bound, as atlas resizing does, then upload another one.
    // Miniquad must not restore the deleted binding from its CPU-side cache.
    unsafe {
        let gl = macroquad::window::get_internal_gl();
        let old = gl.quad_context.new_texture_from_rgba8(1, 1, &[255; 4]);
        let disposable = Texture2D::from_miniquad_texture(old);
        draw_texture(&disposable, 620., 220., WHITE);
        macroquad::window::get_internal_gl().flush();
        while miniquad::gl::glGetError() != 0 {}
        let gl = macroquad::window::get_internal_gl();
        gl.quad_context.delete_texture(old);
        let expected = [230, 40, 60, 255];
        let new = gl.quad_context.new_texture_from_rgba8(1, 1, &expected);
        let mut pixels = [0u8; 4];
        gl.quad_context.texture_read_pixels(new, &mut pixels);
        assert_eq!(
            pixels, expected,
            "new texture lost its colors after deleting a bound texture"
        );
        let error = miniquad::gl::glGetError();
        miniquad::gl::glActiveTexture(miniquad::gl::GL_TEXTURE0);
        let mut binding = 0;
        miniquad::gl::glGetIntegerv(0x8069, &mut binding); // GL_TEXTURE_BINDING_2D
        assert_eq!(
            binding, 0,
            "texture upload restored a deleted texture binding"
        );
        assert_eq!(error, 0, "texture deletion left a stale OpenGL binding");
        gl.quad_context.delete_texture(new);
    }
    for frame in 0..100 {
        draw_sample(&font, &texture);
        for i in 0..6 {
            draw_rectangle(5., 200., 600., 40., DARKGRAY);
            let size = (9. + (frame + 1) as f32 * 0.7 + i as f32).round() as u16;
            let text = "Ação ÁÉÍÓÚ ãõç 0123456789 abcdefghijklmnopqrstuvwxyz";
            measure_text(text, Some(&font), size, 1.0);
            draw_text_ex(
                text,
                10.,
                230.,
                TextParams {
                    font: Some(&font),
                    font_size: size,
                    color: WHITE,
                    ..Default::default()
                },
            );
        }
        let during = get_screen_data();
        let row_bytes = before.width as usize * 4;
        assert!(
            &during.bytes[..row_bytes * 60] == &before.bytes[..row_bytes * 60],
            "existing menu glyphs changed during atlas growth at frame {frame}"
        );
        next_frame().await;
    }
    // Wait past the growth frame: check persistent corruption, not just one stale batch.
    for _ in 0..3 {
        draw_sample(&font, &texture);
        next_frame().await;
    }
    draw_sample(&font, &texture);
    let after = get_screen_data();
    after.export_png(&args[2]);
    let mut text_changed = 0;
    let mut image_changed = 0;
    for y in 0..200 {
        for x in 0..before.width as usize {
            let i = (y * before.width as usize + x) * 4;
            if before.bytes[i..i + 4] != after.bytes[i..i + 4] {
                if y < 60 {
                    text_changed += 1;
                } else {
                    image_changed += 1;
                }
            }
        }
    }
    println!("Changed pixels: text={text_changed}, image={image_changed}");
    assert_eq!(
        (text_changed, image_changed),
        (0, 0),
        "atlas growth corrupted rendering"
    );
}
