//! One-shot opening ident. No extra window, video decoder or animation thread.
use eframe::egui::{
    Color32, Context, Event, FontFamily, FontId, Id, LayerId, Mesh, Order, Painter, Pos2,
    TextFormat, Vec2, emath::Rot2, text::LayoutJob, vec2,
};
use std::f32::consts::PI;

const FADE: f32 = 1.22;
const END: f32 = 1.50;

pub(crate) enum Intro {
    Pending,
    Playing(f64),
    Done,
}

impl Default for Intro {
    fn default() -> Self {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut enabled = 0_i32;
        // SAFETY: this read-only query writes one BOOL to our stack variable.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                std::ptr::from_mut(&mut enabled).cast(),
                0,
            )
        };
        Self::with_motion(ok != 0 && enabled != 0)
    }
}

impl Intro {
    fn with_motion(enabled: bool) -> Self {
        if enabled { Self::Pending } else { Self::Done }
    }

    pub(crate) fn finish(&mut self) {
        *self = Self::Done;
    }

    /// True while the intro replaces the interface. During the final dissolve
    /// let the regular panel draw underneath and accept input again.
    pub(crate) fn show(&mut self, ctx: &Context) -> bool {
        if matches!(self, Self::Done) {
            return false;
        }
        let (now, skip) = ctx.input(|i| {
            let skip = i.pointer.any_pressed()
                || i.events
                    .iter()
                    .any(|e| matches!(e, Event::Key { pressed: true, .. }));
            (i.time, skip)
        });
        let elapsed = match *self {
            Self::Pending => {
                *self = Self::Playing(now);
                0.
            }
            Self::Playing(start) => (now - start) as f32,
            Self::Done => return false,
        };
        if elapsed >= END {
            self.finish();
            return false;
        }
        if skip {
            self.finish();
            if elapsed >= FADE {
                return false;
            }
            // Don't dispatch a dismissal press to a control still out of sight.
        }
        paint(ctx, elapsed);
        ctx.request_repaint();
        elapsed < FADE
    }
}

fn ease(start: f32, end: f32, t: f32) -> f32 {
    let x = ((t - start) / (end - start)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

pub(crate) fn paint(ctx: &Context, elapsed: f32) {
    let viewport = ctx.screen_rect();
    if elapsed >= END || !viewport.is_positive() {
        return;
    }
    let mut painter = ctx.layer_painter(LayerId::new(Order::Foreground, Id::new("rustflix-intro")));
    let unit = viewport.height().min(viewport.width() * 0.79) / 810.;
    let center = viewport.center();
    let reveal = ease(0.27, 0.75, elapsed);
    let origin = center - vec2(0., 48. * reveal * unit);
    let turn = 1. - ease(-0.09, 0.91, elapsed);
    let opacity = 1. - ease(FADE, END, elapsed);
    painter.set_opacity(opacity);
    painter.rect_filled(viewport, 0, Color32::from_rgb(6, 8, 13));
    let light = ease(0., 0.52, elapsed);
    glow(
        &painter,
        origin,
        vec2(620., 430.) * unit,
        [28., 3., 9.],
        light,
    );
    glow(
        &painter,
        origin,
        vec2(243., 196.) * unit,
        [50., 5., 8.],
        light,
    );
    glow(
        &painter,
        origin + vec2(0., 125.) * unit,
        vec2(192., 19.) * unit,
        [52., 3., 6.],
        light,
    );

    let pose = Pose {
        yaw: Rot2::from_angle(-0.28 - 1.09 * turn + 0.08 * ease(0.52, END, elapsed)),
        pitch: Rot2::from_angle(0.07 + 0.29 * turn),
        roll: Rot2::from_angle(-0.19 * turn),
        scale: (3.82 + 0.51 * turn) * unit,
        center: origin + vec2(14., -11. * turn) * unit,
        sweep: -50. + 106. * ease(0.13, 1.17, elapsed),
    };
    painter.set_opacity(opacity * ease(-0.05, 0.17, elapsed));
    painter.add(pose.emblem(ctx.pixels_per_point().recip()));

    // The softbox reflection crosses the top bevel at the intersection of
    // y = 0.548x - 16.7 (edge) and x + 0.34y = sweep (light).
    let x = (pose.sweep + 5.68) / 1.186;
    if x.abs() < 21. {
        let at = pose.project(vec2(x, 0.548 * x - 16.7), 4.8);
        let energy = 1. - ease(12., 21., x.abs());
        glow(
            &painter,
            at,
            Vec2::splat(35. * unit),
            [78., 39., 27.],
            energy,
        );
        glow(
            &painter,
            at,
            vec2(101., 3.8) * unit,
            [109., 82., 57.],
            energy,
        );
    }

    if reveal > 0. {
        painter.set_opacity(opacity * reveal);
        let mut job = LayoutJob::default();
        job.append(
            "RUSTFLIX",
            0.,
            TextFormat {
                font_id: FontId::new(61. * unit, FontFamily::Name("brand".into())),
                extra_letter_spacing: 4.5 * unit,
                color: Color32::from_rgb(252, 245, 244),
                ..Default::default()
            },
        );
        let galley = painter.layout_job(job);
        let at = center + vec2(0., 152. - 18. * reveal) * unit - galley.size() * 0.5;
        painter.galley(at, galley, Color32::WHITE);
    }
}

/// Additive elliptical falloff, independent of screen pixel count.
fn glow(p: &Painter, at: Pos2, radii: Vec2, rgb: [f32; 3], strength: f32) {
    const SIDES: u32 = 48;
    let mut mesh = Mesh::default();
    for (ring, intensity) in [1., 0.91, 0.68, 0.42, 0.22, 0.09, 0.03, 0.]
        .into_iter()
        .enumerate()
    {
        let [r, g, b] = rgb.map(|c| (c * intensity * strength) as u8);
        let color = Color32::from_rgb_additive(r, g, b);
        for i in 0..SIDES {
            let dir = Vec2::angled(2. * PI * i as f32 / SIDES as f32);
            mesh.colored_vertex(at + dir * radii * (ring as f32 / 7.), color);
            if ring > 0 {
                let prev = (ring as u32 - 1) * SIDES;
                let a = prev + i;
                let b = prev + (i + 1) % SIDES;
                mesh.add_triangle(a, b, b + SIDES);
                mesh.add_triangle(a, b + SIDES, a + SIDES);
            }
        }
    }
    p.add(mesh);
}

struct Pose {
    yaw: Rot2,
    pitch: Rot2,
    roll: Rot2,
    scale: f32,
    center: Pos2,
    sweep: f32,
}

impl Pose {
    fn project(&self, point: Vec2, depth: f32) -> Pos2 {
        let xz = self.yaw * vec2(point.x, -depth);
        let yz = self.pitch * vec2(point.y, -xz.y);
        self.center + self.roll * vec2(xz.x, yz.x) * (self.scale * 160. / (160. - yz.y))
    }

    fn emblem(&self, pixel: f32) -> Mesh {
        // Dimensions in the 64-unit coordinate system of assets/rustflix.svg.
        // Sweep a closed, bevelled profile around the outside and the aperture.
        let outer = [vec2(-21., -23.), vec2(21., 0.), vec2(-21., 23.)];
        let inner = [vec2(-12.2, -9.5), vec2(5.15, 0.), vec2(-12.2, 9.5)];
        let angles = [PI, 1.66 * PI, 2.34 * PI, 3. * PI];
        const ARC: usize = 14;
        const EDGE: usize = 38;
        const SAMPLES: usize = 3 * (ARC + EDGE);
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(SAMPLES * 21);
        mesh.reserve_triangles(SAMPLES * 36);
        for i in 0..3 {
            let next = (i + 1) % 3;
            for sample in 0..(ARC + EDGE) {
                let arc = (sample as f32 / ARC as f32).min(1.);
                let along = sample.saturating_sub(ARC) as f32 / EDGE as f32;
                let normal = Vec2::angled(angles[i] + (angles[i + 1] - angles[i]) * arc);
                let start = outer[i] + (outer[next] - outer[i]) * along + normal * 4.6;
                let end = inner[i] + (inner[next] - inner[i]) * along + normal * 0.45;
                self.section(&mut mesh, start, end, normal);
            }
        }
        // The back never faces the camera. Lay down the sides before the
        // polished face, which can partially hide the inner wall at an angle.
        let stride = mesh.vertices.len() as u32 / SAMPLES as u32;
        for j in (12..stride - 1).rev().chain(0..12) {
            for i in 0..SAMPLES as u32 {
                let u = i * stride + j;
                let v = ((i + 1) % SAMPLES as u32) * stride + j;
                if front(&mesh, u, v, v + 1) {
                    if j <= 6 && (j == 0 || !front(&mesh, u - 1, v, u)) {
                        fringe(&mut mesh, u, v, pixel);
                    }
                    mesh.add_triangle(u, v, v + 1);
                }
                if front(&mesh, u, v + 1, u + 1) {
                    if j >= 11 && (j + 2 == stride || !front(&mesh, u + 1, v + 1, v + 2)) {
                        fringe(&mut mesh, v + 1, u + 1, pixel);
                    }
                    mesh.add_triangle(u, v + 1, u + 1);
                }
            }
        }
        mesh
    }

    fn section(&self, mesh: &mut Mesh, outer: Vec2, inner: Vec2, normal: Vec2) {
        let bevel = normal * 1.18;
        let mut vertex = |point: Vec2, z: f32, color| {
            mesh.colored_vertex(self.project(point, z), color);
        };
        let rim = |normal: Vec2, point: Vec2| {
            let incidence = (normal.dot(vec2(-0.42, -0.91)) + 1.) * 0.5;
            let spot = ((point.x + point.y * 0.34 - self.sweep) / 6.).powi(2);
            let specular = (incidence.powi(3) + (-spot).exp()).min(1.);
            Color32::from_rgb(
                (180. + 90. * incidence + 120. * specular) as u8,
                (18. + 176. * specular) as u8,
                (40. + 134. * specular) as u8,
            )
        };
        let ruby = Color32::from_rgb(125, 3, 26);
        let wine = Color32::from_rgb(63, 2, 18);
        vertex(outer - bevel, -5., ruby);
        vertex(outer, -4., rim(normal, outer));
        vertex(outer, -3.4, ruby);
        vertex(outer, 3.65, wine);
        vertex(outer, 4.1, rim(normal, outer));
        vertex(outer - bevel * 0.63, 4.91, rim(normal, outer));
        for i in 0..=6 {
            let p = outer - bevel + (inner - outer + 2. * bevel) * (i as f32 / 6.);
            let value = (0.54 - (p.y + 0.28 * p.x) / 60.).clamp(0., 1.);
            let glint = (-((p.x + p.y * 0.34 - self.sweep) / 4.5).powi(2)).exp();
            vertex(
                p,
                5.,
                Color32::from_rgb(
                    (202. + 105. * value + 110. * glint) as u8,
                    (6. + 111. * value.powi(3) + 60. * glint) as u8,
                    (46. + 46. * value.powi(2) + 52. * glint) as u8,
                ),
            );
        }
        vertex(inner + bevel * 0.63, 4.91, rim(-normal, inner));
        vertex(inner, 4., ruby);
        vertex(inner, -3.9, wine);
        vertex(inner + bevel, -5., rim(-normal, inner));
    }
}

fn front(mesh: &Mesh, i: u32, j: u32, k: u32) -> bool {
    let [p, q, r] = [i, j, k].map(|idx| mesh.vertices[idx as usize].pos);
    (q.x - p.x) * (r.y - p.y) > (q.y - p.y) * (r.x - p.x)
}

/// Manual one-pixel silhouette antialiasing for the custom triangle mesh.
fn fringe(mesh: &mut Mesh, a: u32, b: u32, pixel: f32) {
    let [p, q] = [a, b].map(|idx| mesh.vertices[idx as usize].pos);
    let offset = (q - p).rot90().normalized() * pixel;
    let end = mesh.vertices.len() as u32;
    mesh.colored_vertex(p + offset, Color32::TRANSPARENT);
    mesh.colored_vertex(q + offset, Color32::TRANSPARENT);
    mesh.add_triangle(a, b, end + 1);
    mesh.add_triangle(a, end + 1, end);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{RawInput, Rect};

    fn frame(ctx: &Context, intro: &mut Intro, seconds: f64, size: Vec2) -> (bool, usize) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            time: Some(seconds),
            ..Default::default()
        };
        let mut covering = false;
        let output = ctx.run(input, |ctx| covering = intro.show(ctx));
        let mut vertices = 0;
        for primitive in ctx.tessellate(output.shapes, output.pixels_per_point) {
            let eframe::egui::epaint::Primitive::Mesh(mesh) = primitive.primitive else {
                panic!("Unexpected native callback");
            };
            assert!(mesh.is_valid());
            assert!(mesh.vertices.iter().all(|v| v.pos.is_finite()));
            vertices += mesh.vertices.len();
        }
        (covering, vertices)
    }

    #[test]
    fn intro_runs_once_and_reveals_the_panel_during_the_dissolve() {
        for size in [vec2(820., 566.), vec2(3840., 2160.)] {
            let ctx = Context::default();
            crate::style::install(&ctx);
            let mut intro = Intro::with_motion(true);
            for tick in 0..90 {
                let elapsed = tick as f64 / 60.;
                let (covering, vertices) = frame(&ctx, &mut intro, 12. + elapsed, size);
                assert_eq!(covering, (elapsed as f32) < FADE);
                if (0.2..1.3).contains(&elapsed) {
                    assert!((2000..10_000).contains(&vertices));
                }
            }
            assert_eq!(frame(&ctx, &mut intro, 13.5, size), (false, 0));
            assert_eq!(frame(&ctx, &mut intro, 40., size), (false, 0));
        }
    }

    #[test]
    fn reduced_motion_and_early_finish_leave_no_overlay() {
        let ctx = Context::default();
        let size = vec2(1280., 810.);
        let mut intro = Intro::with_motion(false);
        assert_eq!(frame(&ctx, &mut intro, 0., size), (false, 0));
        let mut intro = Intro::with_motion(true);
        assert!(frame(&ctx, &mut intro, 1., size).0);
        intro.finish();
        assert_eq!(frame(&ctx, &mut intro, 1.1, size), (false, 0));
    }
}
