//! The holographic core: a rotating particle sphere with orbit rings,
//! drawn in 3D and projected onto the 2D canvas. Colour and motion follow
//! the assistant's state.

use eframe::egui::{self, Color32, Pos2, Shape, Stroke, Vec2};
use std::f32::consts::TAU;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrbState {
    Idle,
    Listening,
    Thinking,
    Speaking,
    Live,
    Stopped,
}

impl OrbState {
    pub fn color(self) -> Color32 {
        match self {
            OrbState::Idle => Color32::from_rgb(64, 196, 255),
            OrbState::Listening => Color32::from_rgb(80, 255, 190),
            OrbState::Thinking => Color32::from_rgb(170, 120, 255),
            OrbState::Speaking => Color32::from_rgb(255, 190, 70),
            OrbState::Live => Color32::from_rgb(255, 110, 90),
            OrbState::Stopped => Color32::from_rgb(220, 40, 40),
        }
    }
    fn speed(self) -> f32 {
        match self {
            OrbState::Idle => 0.25,
            OrbState::Listening => 0.6,
            OrbState::Thinking => 1.4,
            OrbState::Speaking => 0.9,
            OrbState::Live => 1.1,
            OrbState::Stopped => 0.0,
        }
    }
}

pub struct Orb {
    points: Vec<[f32; 3]>,
    angle: f32,
    color: [f32; 3],
    pub level: f32,
}

impl Orb {
    pub fn new() -> Self {
        // Fibonacci sphere: evenly spread points.
        let n = 900;
        let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
        let points = (0..n)
            .map(|i| {
                let y = 1.0 - (i as f32 / (n - 1) as f32) * 2.0;
                let r = (1.0 - y * y).sqrt();
                let t = golden * i as f32;
                [t.cos() * r, y, t.sin() * r]
            })
            .collect();
        Self { points, angle: 0.0, color: [64.0, 196.0, 255.0], level: 0.0 }
    }

    pub fn paint(&mut self, ui: &mut egui::Ui, state: OrbState, size: f32) -> egui::Response {
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        let time = ui.input(|i| i.time) as f32;
        self.angle += dt * state.speed();
        let target = state.color();
        for (c, t) in self.color.iter_mut().zip([target.r(), target.g(), target.b()]) {
            *c += (t as f32 - *c) * (dt * 4.0).min(1.0);
        }
        let base = Color32::from_rgb(self.color[0] as u8, self.color[1] as u8, self.color[2] as u8);

        let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
        let painter = ui.painter_at(rect);
        let center = rect.center();
        let breathe = 1.0 + 0.025 * (time * 1.6).sin() + 0.12 * self.level;
        let radius = size * 0.32 * breathe;

        // Glow.
        for k in (1..=6).rev() {
            let a = (10 + k * 4) as u8;
            painter.circle_filled(center, radius * (1.0 + k as f32 * 0.09), base.gamma_multiply(a as f32 / 255.0 * 0.5));
        }

        // Particles.
        let (sa, ca) = self.angle.sin_cos();
        let tilt = 0.35f32;
        let (st, ct) = tilt.sin_cos();
        let mut shapes = Vec::with_capacity(self.points.len());
        for (i, p) in self.points.iter().enumerate() {
            let wobble = if state == OrbState::Speaking || state == OrbState::Listening {
                1.0 + 0.06 * self.level.max(0.2) * ((i as f32 * 0.37 + time * 6.0).sin())
            } else {
                1.0 + 0.015 * ((i as f32 * 0.21 + time * 1.3).sin())
            };
            let (x, y, z) = (p[0] * wobble, p[1] * wobble, p[2] * wobble);
            let (x, z) = (x * ca - z * sa, x * sa + z * ca);
            let (y, z) = (y * ct - z * st, y * st + z * ct);
            let depth = (z + 1.6) / 2.6;
            let persp = 1.0 / (1.6 - z * 0.45);
            let pos = Pos2::new(center.x + x * radius * persp, center.y + y * radius * persp);
            let alpha = (0.15 + 0.85 * depth).clamp(0.0, 1.0);
            shapes.push(Shape::circle_filled(pos, 0.6 + 1.4 * depth, base.gamma_multiply(alpha)));
        }
        painter.extend(shapes);

        // Orbit rings.
        for (k, (rx, ry, speed)) in [(1.35f32, 0.32f32, 0.7f32), (1.55, 0.18, -0.45), (1.2, 0.55, 0.3)].iter().enumerate() {
            let rot = self.angle * speed + k as f32;
            let pts: Vec<Pos2> = (0..=96)
                .map(|j| {
                    let t = j as f32 / 96.0 * TAU;
                    let (x, y) = (t.cos() * radius * rx, t.sin() * radius * ry);
                    let (s, c) = rot.sin_cos();
                    Pos2::new(center.x + x * c - y * s, center.y + x * s + y * c)
                })
                .collect();
            painter.add(Shape::line(pts, Stroke::new(1.0, base.gamma_multiply(0.35))));
            let t = time * speed * 2.0 + k as f32 * 2.0;
            let (x, y) = (t.cos() * radius * rx, t.sin() * radius * ry);
            let (s, c) = rot.sin_cos();
            painter.circle_filled(Pos2::new(center.x + x * c - y * s, center.y + x * s + y * c), 3.0, base);
        }
        ui.ctx().request_repaint();
        response
    }
}
