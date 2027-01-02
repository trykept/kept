//! The moving pictures beside the questions. Drawn anew for every picture, since nothing else
//! needs the PC while Kept is being installed.

use tiny_skia::*;

/// What the pictures need to know about the answers.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mood {
    /// From 0 to 3, the smallest clips to the largest.
    pub quality: f32,
    /// How much of the noise is gone, from 0 to 1.
    pub clean: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scene {
    Welcome,
    Scan,
    Quality,
    Voice,
    Rain,
}

pub const WIDTH: f32 = 400.0;
pub const HEIGHT: f32 = 660.0;

const ACCENT: u32 = 0x9182ff;
const DARK: u32 = 0x130d2b;

fn paint(color: u32, solid: f32) -> Paint<'static> {
    let [_, r, g, b] = color.to_be_bytes();
    let mut p = Paint { anti_alias: true, ..Default::default() };
    p.set_color_rgba8(r, g, b, (solid.clamp(0.0, 1.0) * 255.0) as u8);
    p
}

struct Canvas<'a> {
    to: &'a mut Pixmap,
    scale: Transform,
}

impl Canvas<'_> {
    fn shape(&mut self, build: impl FnOnce(&mut PathBuilder), color: u32, solid: f32) {
        let mut b = PathBuilder::new();
        build(&mut b);
        if let Some(p) = b.finish() {
            self.to.fill_path(&p, &paint(color, solid), FillRule::Winding, self.scale, None);
        }
    }

    fn bar(&mut self, at: [f32; 4], r: f32, color: u32, solid: f32) {
        self.shape(|b| rounded(b, at, r), color, solid);
    }
}

fn rounded(b: &mut PathBuilder, [x, y, w, h]: [f32; 4], r: f32) {
    let r = r.min(w / 2.0).min(h / 2.0);
    b.move_to(x + r, y);
    b.line_to(x + w - r, y);
    b.quad_to(x + w, y, x + w, y + r);
    b.line_to(x + w, y + h - r);
    b.quad_to(x + w, y + h, x + w - r, y + h);
    b.line_to(x + r, y + h);
    b.quad_to(x, y + h, x, y + h - r);
    b.line_to(x, y + r);
    b.quad_to(x, y, x + r, y);
    b.close();
}

/// The logo's shapes, rising.
fn welcome(c: &mut Canvas, t: f32) {
    for i in 0..7 {
        let y = (i as f32 * 130.0 + t * 38.0) % (HEIGHT + 180.0) - 130.0;
        let x = if i % 2 == 1 { WIDTH * 0.62 } else { -20.0 };
        c.bar([x, y, WIDTH * 0.13, 110.0], 8.0, 0x7f6ff5, 1.0);
        c.shape(
            |b| {
                b.move_to(x + WIDTH * 0.42, y);
                b.line_to(x + WIDTH * 0.42, y + 110.0);
                b.line_to(x + WIDTH * 0.17, y + 55.0);
                b.close();
            },
            0x7f6ff5,
            1.0,
        );
    }
}

/// The parts of a PC, and a light that goes over them.
fn scan(c: &mut Canvas, t: f32) {
    let parts: [[f32; 4]; 7] = [
        [0.0, 0.0, 130.0, 130.0],
        [150.0, 0.0, 130.0, 60.0],
        [150.0, 80.0, 130.0, 50.0],
        [0.0, 150.0, 60.0, 130.0],
        [80.0, 150.0, 200.0, 60.0],
        [80.0, 230.0, 90.0, 50.0],
        [190.0, 230.0, 90.0, 50.0],
    ];
    let light = (0.5 - (t * 1.65).cos() * 0.5) * (HEIGHT + 60.0) - 30.0;
    for [x, y, w, h] in parts {
        let (x, y) = (x + 60.0, y + 190.0);
        let near = 1.0 - ((light - y - h / 2.0).abs() / 120.0).min(1.0);
        c.bar([x, y, w, h], 10.0, DARK, 0.13 + near * 0.3);
    }
    for i in 0..14 {
        c.bar([0.0, light - 70.0 + i as f32 * 5.0, WIDTH, 5.0], 0.0, 0xffffff, i as f32 * 0.018);
    }
    c.bar([0.0, light, WIDTH, 2.0], 0.0, 0xffffff, 1.0);
}

/// A made-up game: hills, a sun and wind.
fn game(c: &mut Canvas, (w, h): (f32, f32), t: f32) {
    c.bar([0.0, 0.0, w, h], 0.0, 0x201a4d, 1.0);
    c.shape(|b| b.push_circle(w * 0.78, h * 0.24, h * 0.1), 0xffcf5c, 1.0);
    for (l, color) in [0x3a2f86, 0x5546b8, 0x7767ec].into_iter().enumerate() {
        let l = l as f32;
        c.shape(
            |b| {
                b.move_to(0.0, h);
                for i in 0..=(w / 3.0) as u32 + 1 {
                    let x = i as f32 * 3.0;
                    let wave = (x / w * (7.0 + l * 3.0) + t * (0.3 + l * 0.35) + l * 2.0).sin();
                    b.line_to(x, h * (0.52 + l * 0.14) + wave * h * 0.07);
                }
                b.line_to(w + 6.0, h);
                b.close();
            },
            color,
            1.0,
        );
    }
    for i in 0..9 {
        let i = i as f32;
        let x = w - (t * 40.0 * (1.0 + i % 3.0) + i * 57.0) % (w + 30.0);
        c.bar([x, h * (0.1 + i * 0.07), 16.0, 1.3], 0.0, 0xffffff, 0.9);
    }
}

/// The game as it looks in a clip of this quality, and how large the clip is.
fn quality(c: &mut Canvas, t: f32, quality: f32) {
    let (w, h) = (WIDTH - 64.0, (WIDTH - 64.0) * 0.5625);
    let (x, y) = (32.0, 118.0);
    // Dots of the clip for each dot of the window. Shown much worse than it is, to be seen here.
    let dots = [0.16, 0.3, 0.6, 1.0];
    let at = quality.clamp(0.0, 3.0);
    let (low, part) = (at as usize, at.fract());
    let dots = dots[low] + (dots[(low + 1).min(3)] - dots[low]) * part;
    let zoom = (c.scale.sx * dots).max(0.05);
    let Some(mut small) = Pixmap::new((w * zoom) as u32 + 1, (h * zoom) as u32 + 1) else { return };
    game(&mut Canvas { to: &mut small, scale: Transform::from_scale(zoom, zoom) }, (w, h), t);
    let quality = if dots > 0.95 { FilterQuality::Bilinear } else { FilterQuality::Nearest };
    let grow = Transform::from_scale(1.0 / zoom, 1.0 / zoom).post_translate(x, y);
    let p = Paint {
        shader: Pattern::new(small.as_ref(), SpreadMode::Pad, quality, 1.0, grow),
        anti_alias: true,
        ..Default::default()
    };
    let mut b = PathBuilder::new();
    rounded(&mut b, [x, y, w, h], 14.0);
    if let Some(frame) = b.finish() {
        c.to.fill_path(&frame, &p, FillRule::Winding, c.scale, None);
    }
    let size = [20.0, 30.0, 40.0, 55.0];
    let size = size[low] + (size[(low + 1).min(3)] - size[low]) * part;
    c.bar([x, y + h + 16.0, w, 8.0], 4.0, 0, 0.14);
    c.bar([x, y + h + 16.0, w * size / 55.0, 8.0], 4.0, DARK, 1.0);
}

/// A voice, the noise over it, and the keyboard that makes the noise.
fn voice(c: &mut Canvas, t: f32, clean: f32) {
    let (middle, noisy) = (HEIGHT * 0.24, 1.0 - clean);
    for i in 0..40 {
        let i = i as f32;
        let x = 14.0 + i * (WIDTH - 28.0) / 39.0;
        let voice = (t * 2.1 + i * 0.28).sin().max(0.0) * (t * 6.0 + i * 0.9).sin().abs() * 62.0;
        c.bar([x - 2.5, middle - voice / 2.0 - 5.0, 5.0, voice + 10.0], 2.5, DARK, 1.0);
        let noise = (12.0 + 26.0 * (i * 12.9 + (t * 14.0).floor() * 7.7).sin().abs()) * noisy;
        if noise > 1.0 {
            c.bar([x + 1.5, middle - noise, 5.0, noise * 2.0], 2.5, 0xffb3c8, 1.0);
        }
    }
    for i in 0..6 {
        let down = noisy > 0.5 && (t * 9.0 + i as f32 * 1.9).sin() > 0.3;
        let y = HEIGHT - 92.0 + if down { 5.0 } else { 0.0 };
        c.bar([WIDTH / 2.0 - 150.0 + i as f32 * 51.0, y, 45.0, 42.0], 9.0, DARK, 0.25 + 0.75 * noisy);
    }
}

fn rain(c: &mut Canvas, t: f32) {
    for i in 0..46 {
        let i = i as f32;
        let fast = 190.0 + (i * 37.0) % 170.0;
        let y = (i * 97.0 + t * fast) % (HEIGHT + 40.0) - 30.0;
        let x = (i * 71.3) % WIDTH;
        c.bar([x, y, 2.5, 20.0], 1.2, 0xffffff, 0.1 + (i % 4.0) * 0.04);
    }
    for i in 0..5 {
        let i = i as f32;
        let age = (t * 0.9 + i * 0.37).fract();
        let x = 60.0 + (i * 83.0 + (t * 0.9 + i * 0.37).floor() * 41.0) % (WIDTH - 120.0);
        c.bar([x - age * 20.0, HEIGHT - 34.0, 4.0 + age * 40.0, 2.5], 1.2, 0xffffff, 0.3 * (1.0 - age));
    }
}

/// Draws a scene at `t` seconds, `zoom` screen pixels for each of the window's.
pub fn draw(scene: Scene, mood: Mood, t: f32, zoom: f32) -> Option<Pixmap> {
    let mut to = Pixmap::new((WIDTH * zoom).round() as u32, (HEIGHT * zoom).round() as u32)?;
    let back = if scene == Scene::Rain { 0x453b8f } else { ACCENT };
    let [_, r, g, b] = back.to_be_bytes();
    to.fill(Color::from_rgba8(r, g, b, 255));
    let mut c = Canvas { to: &mut to, scale: Transform::from_scale(zoom, zoom) };
    match scene {
        Scene::Welcome => welcome(&mut c, t),
        Scene::Scan => scan(&mut c, t),
        Scene::Quality => quality(&mut c, t, mood.quality),
        Scene::Voice => voice(&mut c, t, mood.clean),
        Scene::Rain => rain(&mut c, t),
    }
    Some(to)
}
