//! Kept's ghost acting out a play, drawn while a message shows.
//!
//! Everything is drawn from shapes, so it is sharp on any screen and takes no memory otherwise.

use kept_core::highlights::Play;
use std::f32::consts::{PI, TAU};
use std::ptr::null_mut;
use windows::Win32::Graphics::Gdi::HDC;
use windows::Win32::Graphics::GdiPlus::*;

/// The size of a scene, in points.
pub const WIDTH: f32 = 130.0;
pub const HEIGHT: f32 = 84.0;
const GROUND: f32 = 74.0;

const INK: u32 = 0xff1b_1830;
const WHITE: u32 = 0xffff_ffff;
const GOLD: u32 = 0xffff_cf5c;
const ORANGE: u32 = 0xffff_9a4d;
const MINT: u32 = 0xff6f_d3b5;
const PINK: u32 = 0xffff_9cc2;
const ACCENT: u32 = 0xff91_82ff;
const PARTY: [u32; 5] = [GOLD, MINT, PINK, ACCENT, 0xff7c_b7ff];

/// The ghost's colors: light, dark and arms.
type Coat = [u32; 3];
const PURPLE: Coat = [0xffb9_b3ff, 0xff6a_60d0, 0xff83_79e4];
const GREEN: Coat = [0xffb5_f2de, 0xff3f_a98a, 0xff58_c2a2];

/// Windows' drawing library, which stays loaded only while this lives.
pub struct Library(usize);

impl Library {
    pub fn load() -> Option<Self> {
        let mut token = 0;
        let input = GdiplusStartupInput { GdiplusVersion: 1, ..Default::default() };
        let s = unsafe { GdiplusStartup(&mut token, &input, null_mut()) };
        (s == Ok).then_some(Self(token))
    }

    /// Draws a play at `t`, which goes from 0 to 1.
    pub fn draw(&self, dc: HDC, dpi: u32, play: Play, t: f32) {
        unsafe {
            let mut g = null_mut();
            if GdipCreateFromHDC(dc, &mut g) != Ok {
                return;
            }
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let c = Canvas(g);
            let scale = dpi as f32 / 96.0;
            GdipSetClipRect(g, 0.0, 0.0, WIDTH * scale, HEIGHT * scale, CombineModeReplace);
            c.at(0.0, 0.0, 0.0, scale, |c| scene(c, play, t.clamp(0.0, 1.0)));
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) };
    }
}

struct Canvas(*mut GpGraphics);

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe { GdipDeleteGraphics(self.0) };
    }
}

struct Shape(*mut GpPath);

impl Drop for Shape {
    fn drop(&mut self) {
        unsafe { GdipDeletePath(self.0) };
    }
}

/// Reads the path language of SVG, as far as it is used here: M L H V C S Q and Z.
fn shape(d: &str) -> Shape {
    let mut path = null_mut();
    unsafe { GdipCreatePath(FillModeAlternate, &mut path) };
    let mut numbers: Vec<f32> = vec![];
    let (mut at, mut start, mut bend) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
    let mut steps: Vec<(char, Vec<f32>)> = vec![];
    for part in d.split_inclusive(|c: char| c.is_ascii_alphabetic()) {
        let (text, next) = part.split_at(part.len() - 1);
        let (text, next) =
            if next.chars().all(|c| c.is_ascii_alphabetic()) { (text, next) } else { (part, "") };
        numbers.extend(text.split([' ', ',']).filter_map(|n| n.parse::<f32>().ok()));
        if let Some(s) = steps.last_mut() {
            s.1 = std::mem::take(&mut numbers);
        }
        next.chars().for_each(|c| steps.push((c, vec![])));
    }
    for (what, n) in steps {
        let size = match what {
            'C' => 6,
            'S' | 'Q' => 4,
            'H' | 'V' | 'Z' => 1,
            _ => 2,
        };
        if what == 'Z' {
            unsafe { GdipClosePathFigure(path) };
            at = start;
        }
        for p in n.chunks_exact(size) {
            let from = at;
            at = match what {
                'H' => (p[0], at.1),
                'V' => (at.0, p[0]),
                _ => (p[size - 2], p[size - 1]),
            };
            let (a, b) = match what {
                'M' => {
                    unsafe { GdipStartPathFigure(path) };
                    (start, bend) = (at, at);
                    continue;
                }
                'C' => ((p[0], p[1]), (p[2], p[3])),
                'S' => ((2.0 * from.0 - bend.0, 2.0 * from.1 - bend.1), (p[0], p[1])),
                'Q' => {
                    let part = |a: f32, q: f32| a + (q - a) * 2.0 / 3.0;
                    ((part(from.0, p[0]), part(from.1, p[1])), (part(at.0, p[0]), part(at.1, p[1])))
                }
                _ => {
                    unsafe { GdipAddPathLine(path, from.0, from.1, at.0, at.1) };
                    bend = at;
                    continue;
                }
            };
            unsafe { GdipAddPathBezier(path, from.0, from.1, a.0, a.1, b.0, b.1, at.0, at.1) };
            bend = b;
        }
    }
    Shape(path)
}

fn alpha(color: u32, a: f32) -> u32 {
    (color & 0x00ff_ffff) | ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24
}

impl Canvas {
    /// Draws something moved, turned (in degrees) and enlarged.
    fn at(&self, x: f32, y: f32, turn: f32, scale: f32, draw: impl FnOnce(&Self)) {
        unsafe {
            let mut state = 0;
            GdipSaveGraphics(self.0, &mut state);
            GdipTranslateWorldTransform(self.0, x, y, MatrixOrderPrepend);
            GdipRotateWorldTransform(self.0, turn, MatrixOrderPrepend);
            GdipScaleWorldTransform(self.0, scale, scale, MatrixOrderPrepend);
            draw(self);
            GdipRestoreGraphics(self.0, state);
        }
    }

    fn fill(&self, d: &str, color: u32) {
        let mut b = null_mut();
        unsafe {
            GdipCreateSolidFill(color, &mut b);
            GdipFillPath(self.0, b.cast(), shape(d).0);
            GdipDeleteBrush(b.cast());
        }
    }

    fn shade(&self, d: &str, from: (f32, f32, u32), to: (f32, f32, u32)) {
        let mut b = null_mut();
        let (p, q) = (PointF { X: from.0, Y: from.1 }, PointF { X: to.0, Y: to.1 });
        unsafe {
            GdipCreateLineBrush(&p, &q, from.2, to.2, WrapModeTileFlipXY, &mut b);
            GdipFillPath(self.0, b.cast(), shape(d).0);
            GdipDeleteBrush(b.cast());
        }
    }

    fn line(&self, d: &str, color: u32, width: f32) {
        let mut p = null_mut();
        unsafe {
            GdipCreatePen1(color, width, UnitWorld, &mut p);
            GdipSetPenLineCap197819(p, LineCapRound, LineCapRound, DashCapRound);
            GdipSetPenLineJoin(p, LineJoinRound);
            GdipDrawPath(self.0, p, shape(d).0);
            GdipDeletePen(p);
        }
    }

    fn oval(&self, x: f32, y: f32, rx: f32, ry: f32, color: u32) {
        let mut b = null_mut();
        unsafe {
            GdipCreateSolidFill(color, &mut b);
            GdipFillEllipse(self.0, b.cast(), x - rx, y - ry, rx * 2.0, ry * 2.0);
            GdipDeleteBrush(b.cast());
        }
    }
}

/// How far through a part of the scene, from 0 to 1.
fn part(t: f32, from: f32, to: f32) -> f32 {
    ((t - from) / (to - from)).clamp(0.0, 1.0)
}

/// Starts and ends gently.
fn soft(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Goes past the end and comes back.
fn spring(t: f32) -> f32 {
    let u = t - 1.0;
    1.0 + 2.7 * u * u * u + 1.7 * u * u
}

fn between(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Up and down again.
fn hop(t: f32) -> f32 {
    (t * PI).sin()
}

#[derive(Clone, Copy, PartialEq)]
enum Face {
    Ready,
    Happy,
    Effort,
}

const BODY: &str = "M-98 10C-98 -66 -54 -112 0 -112S98 -66 98 10V112C98 138 74 142 62 122C52 106 36 106 26 124C15 143 -13 143 -24 124C-34 106 -50 106 -62 122C-74 142 -98 138 -98 112Z";

/// The same ghost as in Kept's window. `arms` go from 0, resting, to 1, all the way up.
fn ghost(c: &Canvas, (x, y): (f32, f32), turn: f32, size: f32, coat: Coat, face: Face, arms: f32) {
    c.at(x, y, turn, size, |c| {
        let arm = |c: &Canvas, side: f32| {
            c.at(side * 92.0, 52.0, side * between(38.0, -38.0, arms), 1.0, |c| {
                let d = if side > 0.0 {
                    "M-6 -16Q34 -22 52 -6Q58 12 38 16Q14 20 -6 18Z"
                } else {
                    "M6 -16Q-34 -22 -52 -6Q-58 12 -38 16Q-14 20 6 18Z"
                };
                c.fill(d, coat[2]);
            })
        };
        arm(c, -1.0);
        arm(c, 1.0);
        c.shade(BODY, (-60.0, -113.0, coat[0]), (50.0, 145.0, coat[1]));
        c.line("M-62 -52C-50 -80 -28 -93 -8 -95", alpha(WHITE, 0.45), 9.0);
        c.oval(-60.0, 28.0, 13.0, 7.5, alpha(PINK, 0.65));
        c.oval(60.0, 28.0, 13.0, 7.5, alpha(PINK, 0.65));
        c.line("M-98 -6C-104 -150 104 -150 98 -6", 0xff34_3744, 15.0);
        for x in [-100.0, 100.0] {
            c.oval(x, 2.0, 18.0, 33.0, 0xff2a_2d38);
            c.oval(x * 1.1, 2.0, 4.0, 15.0, 0xffa7_9fff);
        }
        match face {
            Face::Happy => {
                c.line("M-50 8Q-38 -12 -26 8M26 8Q38 -12 50 8", INK, 7.0);
                c.fill("M-17 19H17Q15 46 0 46Q-15 46 -17 19Z", 0xff3a_1d45);
                c.oval(0.0, 38.0, 8.0, 5.0, 0xffff_8fb8);
            }
            Face::Ready | Face::Effort => {
                for x in [-34.0, 38.0] {
                    c.oval(x, 4.0, 12.0, 15.0, INK);
                    c.oval(x + 3.0, -1.0, 5.0, 5.0, WHITE);
                }
                if face == Face::Effort {
                    c.line("M-52 -22L-26 -13M56 -22L30 -13", INK, 6.0);
                    c.oval(3.0, 32.0, 8.0, 8.0, 0xff3a_1d45);
                } else {
                    c.line("M-8 27Q3 35 14 27", INK, 6.0);
                }
            }
        }
        c.fill("M-17 63H-9V89H-17ZM14 64V88L-4 76Z", alpha(WHITE, 0.92));
    });
}

fn ball(c: &Canvas, (x, y): (f32, f32), r: f32, turn: f32, color: u32) {
    c.at(x, y, turn, r / 10.0, |c| {
        c.oval(0.0, 0.0, 10.0, 10.0, INK);
        c.oval(0.0, 0.0, 9.0, 9.0, color);
        let point = |n: usize, r: f32| {
            let a = n as f32 / 5.0 * TAU - PI / 2.0;
            (a.cos() * r, a.sin() * r)
        };
        let corners: Vec<String> = (0..5)
            .map(|n| {
                let (x, y) = point(n, 3.6);
                format!("{x:.2} {y:.2}")
            })
            .collect();
        c.fill(&format!("M{}Z", corners.join("L")), 0xff3a_3552);
        for n in 0..5 {
            let ((a, b), (x, y)) = (point(n, 3.6), point(n, 8.4));
            c.line(&format!("M{a:.2} {b:.2}L{x:.2} {y:.2}"), 0xff3a_3552, 1.1);
        }
    });
}

/// A goal with its net. `push` is how far a ball has pushed it back.
fn net(c: &Canvas, (left, right): (f32, f32), top: f32, push: f32) {
    let thread = alpha(WHITE, 0.3);
    for n in 1..6 {
        let y = between(top, GROUND, n as f32 / 6.0);
        let bend = push * hop(n as f32 / 6.0);
        c.line(&format!("M{left} {y}Q{} {y} {right} {y}", (left + right) / 2.0 + bend), thread, 0.8);
        let x = between(left, right, n as f32 / 6.0);
        c.line(&format!("M{x} {top}Q{} {} {x} {GROUND}", x + push, (top + GROUND) / 2.0), thread, 0.8);
    }
    c.line(&format!("M{left} {GROUND}V{top}H{right}V{GROUND}"), WHITE, 2.4);
}

fn field(c: &Canvas) {
    c.shade("M0 0H130V84H0Z", (0.0, 0.0, 0xff2b_2550), (0.0, 84.0, 0xff1d_1a33));
    c.fill(&format!("M0 {GROUND}H130V84H0Z"), 0xff2f_6b57);
    c.line(&format!("M0 {GROUND}H130"), 0xff58_c2a2, 1.2);
}

fn shadow(c: &Canvas, x: f32, wide: f32) {
    c.oval(x, GROUND + 3.0, wide, 2.2, 0x5000_0000);
}

/// Bits of paper that fly out and fall.
fn confetti(c: &Canvas, (x, y): (f32, f32), t: f32, colors: &[u32]) {
    if t <= 0.0 {
        return;
    }
    for n in 0..16 {
        let n = n as f32;
        let (way, speed) = (n * 2.4, 12.0 + (n * 17.3) % 38.0);
        let (px, py) = (x + way.cos() * speed * t, y + way.sin() * speed * t - 12.0 * t + 30.0 * t * t);
        let color = alpha(colors[n as usize % colors.len()], (1.0 - t) * 2.5);
        c.at(px, py, n * 50.0 + t * 400.0, 1.0, |c| c.fill("M-1.8 -1H1.8V1H-1.8Z", color));
    }
}

/// Lines that burst out from a hit.
fn burst(c: &Canvas, (x, y): (f32, f32), t: f32, size: f32, color: u32) {
    if t <= 0.0 || t >= 1.0 {
        return;
    }
    for n in 0..8 {
        let a = n as f32 / 8.0 * TAU + 0.3;
        let (from, to) = (size * (0.4 + 0.5 * t), size * (0.6 + 0.6 * t));
        let d = format!(
            "M{} {}L{} {}",
            x + a.cos() * from,
            y + a.sin() * from,
            x + a.cos() * to,
            y + a.sin() * to
        );
        c.line(&d, alpha(color, 1.0 - t), 2.2);
    }
}

fn star(c: &Canvas, (x, y): (f32, f32), size: f32, color: u32) {
    let d = "M0 -14Q2 -2 14 0Q2 2 0 14Q-2 2 -14 0Q-2 -2 0 -14Z";
    c.at(x, y, 0.0, size / 14.0, |c| c.fill(d, color));
}

/// Stars that come out one after another and twinkle.
fn stars(c: &Canvas, all: &[(f32, f32, f32)], t: f32) {
    for (n, (x, y, size)) in all.iter().enumerate() {
        let out = spring(part(t, n as f32 * 0.12, n as f32 * 0.12 + 0.3));
        let twinkle = 1.0 + 0.15 * (t * 9.0 + n as f32).sin();
        if t > n as f32 * 0.12 {
            star(c, (*x, *y), size * out.max(0.0) * twinkle, GOLD);
        }
    }
}

fn crown(c: &Canvas, (x, y): (f32, f32), turn: f32, size: f32) {
    c.at(x, y, turn, size, |c| {
        c.fill("M-15 4L-18 -14L-8 -5L0 -18L8 -5L18 -14L15 4Z", GOLD);
        c.fill("M-15 2H15V7H-15Z", 0xffe8_ab2e);
        for (x, y, color) in [(-18.0, -15.0, PINK), (0.0, -19.0, MINT), (18.0, -15.0, PINK)] {
            c.oval(x, y, 2.6, 2.6, color);
        }
    });
}

/// A little car, with its front to the right.
fn car(c: &Canvas, x: f32, y: f32, turn: f32, color: u32, spin: f32, driver: bool) {
    c.at(x, y, turn, 1.0, |c| {
        if driver {
            ghost(c, (-1.0, -18.0), 0.0, 0.115, PURPLE, Face::Effort, 0.4);
        }
        c.fill("M-20 -3Q-20 -11 -12 -11H9Q19 -10 21 -3V2H-20Z", color);
        c.fill("M-19 -12H-11V-9H-19Z", INK);
        c.oval(18.0, -4.0, 2.0, 1.8, GOLD);
        for x in [-11.0, 11.0] {
            c.at(x, 2.0, spin, 1.0, |c| {
                c.oval(0.0, 0.0, 5.4, 5.4, INK);
                c.oval(0.0, 0.0, 2.5, 2.5, 0xffc9_c7d6);
                c.line("M0 0L0 -4", 0xffc9_c7d6, 1.0);
            });
        }
    });
}

/// Runs up, kicks, and the ball hits the net.
fn goal(c: &Canvas, t: f32, color: u32, party: &[u32]) {
    let (run, kick, fly) = (soft(part(t, 0.0, 0.22)), part(t, 0.2, 0.34), part(t, 0.28, 0.5));
    let (hit, joy) = (part(t, 0.5, 0.72), part(t, 0.52, 1.0));
    let push = if hit > 0.0 { 9.0 * hop(hit) + 2.5 * hit } else { 0.0 };
    net(c, (90.0, 125.0), 30.0, push);

    let x = between(16.0, 34.0, run);
    let jump = if joy > 0.0 { (joy * PI * 2.0).sin().abs() * 11.0 * (1.0 - joy * 0.5) } else { 0.0 };
    let lean = if joy > 0.0 { (joy * TAU).sin() * 7.0 } else { -14.0 * run + 34.0 * hop(kick) + 14.0 * kick };
    shadow(c, x, 13.0 - jump * 0.3);
    let face = if joy > 0.0 { Face::Happy } else { Face::Effort };
    ghost(c, (x, 45.0 - jump - 3.0 * hop(run)), lean, 0.2, PURPLE, face, soft(part(t, 0.5, 0.6)));

    let fall = part(t, 0.62, 0.8);
    let (bx, by) = if fall > 0.0 {
        (between(111.0, 107.0, fall), between(44.0, GROUND - 6.0, fall * fall))
    } else {
        (between(58.0, 111.0, fly), between(GROUND - 6.0, 44.0, fly) - 13.0 * hop(fly))
    };
    shadow(c, bx, 5.0);
    ball(c, (bx, by), 6.5, fly * 540.0 + fall * 90.0, color);
    burst(c, (58.0, GROUND - 8.0), part(t, 0.28, 0.42), 11.0, WHITE);
    burst(c, (111.0, 44.0), part(t, 0.5, 0.7), 17.0, GOLD);
    confetti(c, (78.0, 34.0), part(t, 0.52, 1.0), party);
}

/// Guards the goal and stops the ball. An epic one is a flying leap.
fn save(c: &Canvas, t: f32, epic: bool) {
    net(c, (6.0, 84.0), 20.0, 0.0);
    let (come, back) = (part(t, 0.05, 0.42), part(t, 0.42, 0.85));
    let leap = soft(part(t, 0.16, 0.42));
    let land = soft(part(t, 0.55, 0.8));
    let air = leap * (1.0 - land);
    let (far, high, lean) = if epic { (30.0, 16.0, 62.0) } else { (20.0, 7.0, 20.0) };
    // Steps from side to side while waiting.
    let wait = (1.0 - leap) * (t * 50.0).sin() * 1.5;
    let (x, y) =
        (34.0 + wait + far * leap - far * 0.4 * land, 46.0 - high * air - 7.0 * hop(part(t, 0.8, 1.05)));
    shadow(c, x, 13.0 - air * 3.0);
    let face = if t < 0.5 { Face::Effort } else { Face::Happy };
    let arms = between(0.35, 0.8, leap) + 0.2 * land;
    ghost(c, (x, y), lean * air, 0.2, PURPLE, face, arms);

    let meet = if epic { (90.0, 24.0) } else { (80.0, 38.0) };
    let (bx, by) = if back > 0.0 {
        (between(meet.0, 138.0, back), between(meet.1, 62.0, back * back) - 16.0 * hop(back))
    } else {
        (between(136.0, meet.0, come), between(56.0, meet.1, come) - 6.0 * hop(come))
    };
    if come < 1.0 {
        for n in 1..4 {
            let n = n as f32;
            c.oval(bx + n * 6.0, by + n * 1.8, 5.0 - n, 5.0 - n, alpha(WHITE, 0.22 / n));
        }
    }
    ball(c, (bx, by), 6.5, t * -700.0, WHITE);
    burst(c, meet, part(t, 0.42, 0.68), if epic { 22.0 } else { 14.0 }, GOLD);
    if epic {
        stars(c, &[(104.0, 18.0, 8.0), (116.0, 38.0, 5.5), (92.0, 52.0, 5.0)], part(t, 0.5, 1.0));
        confetti(c, meet, part(t, 0.44, 0.95), &[GOLD, WHITE]);
    }
}

/// Passes to a friend, who is delighted.
fn assist(c: &Canvas, t: f32) {
    let (kick, fly, joy) = (part(t, 0.08, 0.26), part(t, 0.2, 0.55), part(t, 0.55, 1.0));
    let lean = -10.0 + 30.0 * hop(kick) + 10.0 * kick;
    shadow(c, 28.0, 13.0);
    let face = if joy > 0.0 { Face::Happy } else { Face::Ready };
    ghost(c, (28.0, 46.0 - 4.0 * hop(joy)), lean, 0.19, PURPLE, face, soft(part(t, 0.55, 0.7)));
    let jump = (joy * TAU).sin().abs() * 9.0 * (1.0 - joy * 0.4);
    shadow(c, 102.0, 13.0 - jump * 0.3);
    let friend = if fly > 0.8 { Face::Happy } else { Face::Ready };
    ghost(c, (102.0, 47.0 - jump), 0.0, 0.18, GREEN, friend, between(0.1, 1.0, soft(part(t, 0.4, 0.62))));
    // The way the ball went.
    for n in 0..7 {
        let p = n as f32 / 7.0;
        if p < fly {
            let (x, y) = (between(50.0, 80.0, p), GROUND - 6.0 - 34.0 * hop(p));
            c.oval(x, y, 1.3, 1.3, alpha(WHITE, 0.55 * (1.0 - joy)));
        }
    }
    let (x, y) = (between(50.0, 80.0, fly), GROUND - 6.0 - 34.0 * hop(fly));
    shadow(c, x, 5.0);
    ball(c, (x, y), 6.5, fly * 400.0, WHITE);
    burst(c, (80.0, GROUND - 8.0), part(t, 0.55, 0.75), 12.0, MINT);
    stars(c, &[(64.0, 20.0, 7.0), (78.0, 32.0, 4.5)], part(t, 0.6, 1.0));
}

/// Drives into another car at full speed.
fn demolition(c: &Canvas, t: f32) {
    let (come, boom, after) = (part(t, 0.0, 0.38), part(t, 0.38, 0.95), soft(part(t, 0.38, 0.75)));
    let x = between(-24.0, 54.0, come * come) + 10.0 * after;
    let wheels = GROUND - 7.0;
    if boom <= 0.0 {
        shadow(c, 94.0, 20.0);
        car(c, 94.0, wheels, 0.0, ORANGE, 0.0, false);
    }
    // The flame behind the car.
    if come < 1.0 {
        let long = 14.0 + 5.0 * (t * 90.0).sin();
        c.fill(
            &format!(
                "M{} {}L{} {}L{} {}Z",
                x - 20.0,
                wheels - 9.0,
                x - 20.0 - long,
                wheels - 4.0,
                x - 20.0,
                wheels
            ),
            ORANGE,
        );
        c.fill(
            &format!(
                "M{} {}L{} {}L{} {}Z",
                x - 20.0,
                wheels - 7.0,
                x - 20.0 - long * 0.5,
                wheels - 4.0,
                x - 20.0,
                wheels - 2.0
            ),
            GOLD,
        );
    }
    shadow(c, x, 20.0);
    car(
        c,
        x,
        wheels - 5.0 * hop(part(t, 0.38, 0.6)),
        -12.0 * hop(part(t, 0.38, 0.62)),
        ACCENT,
        x * 9.0,
        true,
    );
    if boom > 0.0 {
        for (n, (dx, dy, r)) in
            [(0.0, 0.0, 17.0), (-11.0, 7.0, 11.0), (12.0, 5.0, 12.0), (5.0, -12.0, 11.0), (-8.0, -9.0, 9.0)]
                .into_iter()
                .enumerate()
        {
            let grow = spring(part(boom, 0.0, 0.3)) * (1.0 + boom * 0.35);
            let (px, py) = (98.0 + dx * grow, 54.0 + dy * grow - 10.0 * boom);
            let color = [ORANGE, 0xffff_7043, GOLD, ORANGE, GOLD][n];
            c.oval(
                px,
                py,
                r * grow * (1.0 - boom * 0.5),
                r * grow * (1.0 - boom * 0.5),
                alpha(color, (1.0 - boom) * 1.8),
            );
        }
        // Parts of the other car.
        for (n, (vx, vy)) in
            [(20.0, -58.0), (-14.0, -66.0), (34.0, -40.0), (4.0, -78.0)].into_iter().enumerate()
        {
            let (px, py) = (96.0 + vx * boom, 62.0 + vy * boom + 74.0 * boom * boom);
            let py = py.min(GROUND - 2.0);
            if n < 2 {
                c.oval(px, py, 5.0, 5.0, INK);
                c.oval(px, py, 2.2, 2.2, 0xffc9_c7d6);
            } else {
                c.at(px, py, boom * 500.0, 1.0, |c| c.fill("M-6 -3L5 -4L7 2L-4 4Z", ORANGE));
            }
        }
        burst(c, (98.0, 54.0), part(t, 0.38, 0.6), 28.0, WHITE);
    }
}

/// The clock has run out, and the golden ball goes in.
fn overtime(c: &Canvas, t: f32) {
    goal(c, t, GOLD, &[GOLD, WHITE, 0xffff_e9a8]);
    let ring = (1.0 - part(t, 0.5, 0.9)) * (t * 60.0).sin() * 7.0 * part(t, 0.4, 0.5);
    c.at(66.0, 15.0, ring, 1.0, |c| {
        c.line("M0 -10V-12M-3 -12.5H3", WHITE, 2.0);
        c.oval(0.0, 0.0, 9.6, 9.6, WHITE);
        c.oval(0.0, 0.0, 7.6, 7.6, 0xff2b_2550);
        let a = between(-2.4, 0.0, soft(part(t, 0.0, 0.5))) - PI / 2.0;
        c.line(&format!("M0 0L{} {}", a.cos() * 5.6, a.sin() * 5.6), GOLD, 1.8);
    });
}

/// Juggles three balls until a crown lands on its head.
fn hat_trick(c: &Canvas, t: f32) {
    c.at(65.0, 46.0, t * 50.0, 1.0, |c| {
        for n in 0..8 {
            c.at(0.0, 0.0, n as f32 * 45.0, 1.0, |c| c.fill("M0 0L-9 -90L9 -90Z", 0x14ff_cf5c));
        }
    });
    c.fill(&format!("M0 {GROUND}H130V84H0Z"), 0xff2f_6b57);
    let land = part(t, 0.3, 0.52);
    let squash = hop(part(t, 0.52, 0.66)) * 2.5;
    let sway = (t * TAU * 1.5).sin() * 4.0;
    shadow(c, 65.0, 14.0);
    let face = if land < 1.0 { Face::Ready } else { Face::Happy };
    ghost(c, (65.0, 48.0 + squash), sway, 0.19, PURPLE, face, 0.75 + 0.25 * (t * 30.0).sin());
    for n in 0..3 {
        let p = (t * 1.6 + n as f32 / 3.0) % 1.0;
        let out = soft(part(t, 0.0, 0.15));
        let (x, y) = (between(106.0, 24.0, p), 56.0 - 44.0 * hop(p));
        // The top of the way is behind the crown, so the balls swing around it.
        ball(c, (65.0 + (x - 65.0) * out, 50.0 + (y - 50.0) * out), 6.0, p * 360.0, WHITE);
    }
    let fall = between(-26.0, 23.5, land * land) + squash;
    crown(c, (65.0 + sway * 0.35, fall), sway + 14.0 * (1.0 - land), 0.85);
    burst(c, (65.0, 24.0), part(t, 0.5, 0.72), 24.0, GOLD);
    confetti(c, (65.0, 30.0), part(t, 0.52, 1.0), &PARTY);
}

fn scene(c: &Canvas, play: Play, t: f32) {
    field(c);
    match play {
        Play::Goal => goal(c, t, WHITE, &PARTY),
        Play::OvertimeGoal => overtime(c, t),
        Play::HatTrick => hat_trick(c, t),
        Play::Save => save(c, t, false),
        Play::EpicSave => save(c, t, true),
        Play::Assist => assist(c, t),
        Play::Demolition => demolition(c, t),
    }
}
