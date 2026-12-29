//! Immediate-mode 2D HUD batch. The game (or an agent script) pushes coloured
//! rectangles, lines, circles and bitmap text in pixel coordinates (origin
//! top-left); Yantra renders them over the 3D frame with alpha blending.
//!
//! Colours passed to the builder are sRGB `[r, g, b, a]` in 0..1 and are
//! converted to linear when vertices are emitted.

use bytemuck::{Pod, Zeroable};

pub const HUD_TEX_WHITE: u32 = 0;
pub const HUD_TEX_FONT: u32 = 1;
pub const HUD_TEX_USER_BASE: u32 = 2;

/// Font atlas layout: 16 columns x 8 rows of 8x8 glyph cells covering ASCII 32..127.
pub const FONT_ATLAS_COLS: u32 = 16;
pub const FONT_ATLAS_ROWS: u32 = 8;
pub const FONT_ATLAS_W: u32 = FONT_ATLAS_COLS * 8;
pub const FONT_ATLAS_H: u32 = FONT_ATLAS_ROWS * 8;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct HudVertex {
    /// Normalised device coordinates (-1..1, y up).
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    /// Linear RGBA.
    pub color: [f32; 4],
}

impl HudVertex {
    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRS: [wgpu::VertexAttribute; 3] =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<HudVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRS,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HudCommand {
    /// Texture slot: 0 = white, 1 = font atlas, 2+ = user images.
    pub tex: u32,
    pub index_start: u32,
    pub index_count: u32,
}

/// RGBA8 image supplied by the game for HUD use (icons, portraits, ...).
#[derive(Clone, Debug)]
pub struct HudImage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn srgb_to_linear(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn linear_color(c: [f32; 4]) -> [f32; 4] {
    [
        srgb_to_linear(c[0]),
        srgb_to_linear(c[1]),
        srgb_to_linear(c[2]),
        c[3].clamp(0.0, 1.0),
    ]
}

/// Named colours (sRGB) used by built-in helpers and games.
pub mod palette {
    pub const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    pub const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    pub const SHADOW: [f32; 4] = [0.0, 0.0, 0.0, 0.55];
    pub const PANEL: [f32; 4] = [0.05, 0.06, 0.09, 0.78];
    pub const PANEL_LIGHT: [f32; 4] = [0.12, 0.14, 0.19, 0.86];
    pub const CRIMSON: [f32; 4] = [0.86, 0.16, 0.20, 1.0];
    pub const GOLD: [f32; 4] = [1.0, 0.78, 0.24, 1.0];
    pub const HEALTH: [f32; 4] = [0.30, 0.82, 0.38, 1.0];
    pub const DANGER: [f32; 4] = [0.92, 0.26, 0.22, 1.0];
    pub const INFO: [f32; 4] = [0.40, 0.78, 1.0, 1.0];
    pub const MUTED: [f32; 4] = [0.72, 0.75, 0.82, 1.0];
    pub const MISSION: [f32; 4] = [1.0, 0.86, 0.42, 1.0];
}

/// A frame's worth of 2D draw commands in pixel space.
#[derive(Clone, Debug)]
pub struct HudBatch {
    pub width: f32,
    pub height: f32,
    pub vertices: Vec<HudVertex>,
    pub indices: Vec<u32>,
    pub commands: Vec<HudCommand>,
    pub images: Vec<HudImage>,
}

impl Default for HudBatch {
    fn default() -> Self {
        Self::new(1280.0, 720.0)
    }
}

impl HudBatch {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width: width.max(1.0),
            height: height.max(1.0),
            vertices: Vec::new(),
            indices: Vec::new(),
            commands: Vec::new(),
            images: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.commands.clear();
        self.images.clear();
    }

    /// Register a user image (id is chosen by the caller and must be unique).
    pub fn add_image(&mut self, id: u32, width: u32, height: u32, rgba: Vec<u8>) {
        if !self.images.iter().any(|i| i.id == id) {
            self.images.push(HudImage { id, width, height, rgba });
        }
    }

    pub fn image_size(&self, id: u32) -> Option<(u32, u32)> {
        self.images.iter().find(|i| i.id == id).map(|i| (i.width, i.height))
    }

    fn push_index_range(&mut self, tex: u32, start: u32, count: u32) {
        if let Some(last) = self.commands.last_mut() {
            if last.tex == tex && last.index_start + last.index_count == start {
                last.index_count += count;
                return;
            }
        }
        self.commands.push(HudCommand {
            tex,
            index_start: start,
            index_count: count,
        });
    }

    fn push_vertex(&mut self, x: f32, y: f32, u: f32, v: f32, color: [f32; 4]) -> u32 {
        let nx = (x / self.width) * 2.0 - 1.0;
        let ny = 1.0 - (y / self.height) * 2.0;
        let idx = self.vertices.len() as u32;
        self.vertices.push(HudVertex {
            pos: [nx, ny],
            uv: [u, v],
            color,
        });
        idx
    }

    fn quad_raw(&mut self, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color_linear: [f32; 4], tex: u32) {
        let start = self.indices.len() as u32;
        let i0 = self.push_vertex(p[0][0], p[0][1], uv[0][0], uv[0][1], color_linear);
        let i1 = self.push_vertex(p[1][0], p[1][1], uv[1][0], uv[1][1], color_linear);
        let i2 = self.push_vertex(p[2][0], p[2][1], uv[2][0], uv[2][1], color_linear);
        let i3 = self.push_vertex(p[3][0], p[3][1], uv[3][0], uv[3][1], color_linear);
        self.indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
        self.push_index_range(tex, start, 6);
    }

    /// Solid axis-aligned rectangle. `color` is sRGB RGBA.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        let c = linear_color(color);
        let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let uv = [[0.0, 0.0]; 4];
        self.quad_raw(p, uv, c, HUD_TEX_WHITE);
    }

    pub fn rect_outline(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, color: [f32; 4]) {
        self.rect(x, y, w, t, color);
        self.rect(x, y + h - t, w, t, color);
        self.rect(x, y + t, t, h - 2.0 * t, color);
        self.rect(x + w - t, y + t, t, h - 2.0 * t, color);
    }

    /// Rectangle with a vertical colour gradient (top / bottom sRGB).
    pub fn rect_gradient(&mut self, x: f32, y: f32, w: f32, h: f32, top: [f32; 4], bottom: [f32; 4]) {
        let ct = linear_color(top);
        let cb = linear_color(bottom);
        let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let uv = [[0.0, 0.0]; 4];
        let start = self.indices.len() as u32;
        let i0 = self.push_vertex(p[0][0], p[0][1], uv[0][0], uv[0][1], ct);
        let i1 = self.push_vertex(p[1][0], p[1][1], uv[1][0], uv[1][1], ct);
        let i2 = self.push_vertex(p[2][0], p[2][1], uv[2][0], uv[2][1], cb);
        let i3 = self.push_vertex(p[3][0], p[3][1], uv[3][0], uv[3][1], cb);
        self.indices.extend_from_slice(&[i0, i1, i2, i0, i2, i3]);
        self.push_index_range(HUD_TEX_WHITE, start, 6);
    }

    /// Line segment with round-ish caps (just overlapping quads), thickness in pixels.
    pub fn line(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: [f32; 4]) {
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-4 {
            return;
        }
        let nx = -dy / len * thickness * 0.5;
        let ny = dx / len * thickness * 0.5;
        let c = linear_color(color);
        let p = [
            [x1 + nx, y1 + ny],
            [x2 + nx, y2 + ny],
            [x2 - nx, y2 - ny],
            [x1 - nx, y1 - ny],
        ];
        let uv = [[0.0, 0.0]; 4];
        self.quad_raw(p, uv, c, HUD_TEX_WHITE);
    }

    pub fn triangle(&mut self, p0: [f32; 2], p1: [f32; 2], p2: [f32; 2], color: [f32; 4]) {
        let c = linear_color(color);
        let start = self.indices.len() as u32;
        let i0 = self.push_vertex(p0[0], p0[1], 0.0, 0.0, c);
        let i1 = self.push_vertex(p1[0], p1[1], 0.0, 0.0, c);
        let i2 = self.push_vertex(p2[0], p2[1], 0.0, 0.0, c);
        self.indices.extend_from_slice(&[i0, i1, i2]);
        self.push_index_range(HUD_TEX_WHITE, start, 3);
    }

    /// Filled circle (fan) with `segments` slices.
    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, color: [f32; 4]) {
        self.ring_sector(cx, cy, 0.0, r, 0.0, std::f32::consts::TAU, color, 28);
    }

    /// Filled annulus between `r_inner` and `r_outer`.
    pub fn ring(&mut self, cx: f32, cy: f32, r_inner: f32, r_outer: f32, color: [f32; 4]) {
        self.ring_sector(cx, cy, r_inner, r_outer, 0.0, std::f32::consts::TAU, color, 32);
    }

    /// Filled circular sector (angles in radians, 0 = +x screen axis, clockwise).
    #[allow(clippy::too_many_arguments)]
    pub fn ring_sector(
        &mut self,
        cx: f32,
        cy: f32,
        r_inner: f32,
        r_outer: f32,
        a0: f32,
        a1: f32,
        color: [f32; 4],
        segments: u32,
    ) {
        let seg = segments.max(1);
        let c = linear_color(color);
        let start = self.indices.len() as u32;
        let base = self.vertices.len() as u32;
        // Centre vertex for pie slices when r_inner == 0; for rings we build quads.
        if r_inner <= 0.001 {
            self.push_vertex(cx, cy, 0.0, 0.0, c);
            for i in 0..=seg {
                let a = a0 + (a1 - a0) * i as f32 / seg as f32;
                self.push_vertex(cx + a.cos() * r_outer, cy + a.sin() * r_outer, 0.0, 0.0, c);
            }
            for i in 0..seg {
                self.indices.extend_from_slice(&[base, base + 1 + i, base + 2 + i]);
            }
            self.push_index_range(HUD_TEX_WHITE, start, seg * 3);
        } else {
            for i in 0..=seg {
                let a = a0 + (a1 - a0) * i as f32 / seg as f32;
                let (s, co) = a.sin_cos();
                self.push_vertex(cx + co * r_outer, cy + s * r_outer, 0.0, 0.0, c);
                self.push_vertex(cx + co * r_inner, cy + s * r_inner, 0.0, 0.0, c);
            }
            for i in 0..seg {
                let a = base + i * 2;
                self.indices.extend_from_slice(&[a, a + 1, a + 3, a, a + 3, a + 2]);
            }
            self.push_index_range(HUD_TEX_WHITE, start, seg * 6);
        }
    }

    /// Width in pixels of a single-line string at `scale`.
    pub fn text_width(text: &str, scale: f32) -> f32 {
        text.chars().count() as f32 * 8.0 * scale
    }

    /// Draw single-line bitmap text with top-left anchor `(x, y)`. Supports '\n'.
    pub fn text(&mut self, x: f32, y: f32, text: &str, scale: f32, color: [f32; 4]) {
        let c = linear_color(color);
        let mut cx = x;
        let mut cy = y;
        let adv = 8.0 * scale;
        let line_h = 10.0 * scale;
        for ch in text.chars() {
            if ch == '\n' {
                cx = x;
                cy += line_h;
                continue;
            }
            if ch == ' ' {
                cx += adv;
                continue;
            }
            let code = ch as u32;
            let idx = if (32..128).contains(&code) { code - 32 } else { ('?' as u32) - 32 };
            let col = idx % FONT_ATLAS_COLS;
            let row = idx / FONT_ATLAS_COLS;
            let u0 = (col * 8) as f32 / FONT_ATLAS_W as f32;
            let v0 = (row * 8) as f32 / FONT_ATLAS_H as f32;
            let u1 = ((col + 1) * 8) as f32 / FONT_ATLAS_W as f32;
            let v1 = ((row + 1) * 8) as f32 / FONT_ATLAS_H as f32;
            let p = [
                [cx, cy],
                [cx + adv, cy],
                [cx + adv, cy + adv],
                [cx, cy + adv],
            ];
            let uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
            self.quad_raw(p, uv, c, HUD_TEX_FONT);
            cx += adv;
        }
    }

    /// Text with a 1px-ish dark drop shadow (scale-compensated).
    pub fn text_shadow(&mut self, x: f32, y: f32, text: &str, scale: f32, color: [f32; 4]) {
        let o = (scale * 0.75).clamp(1.0, 4.0);
        self.text(x + o, y + o, text, scale, [0.0, 0.0, 0.0, 0.72 * color[3]]);
        self.text(x, y, text, scale, color);
    }

    /// Centred single-line text (top-left computed from `cx`).
    pub fn text_centered(&mut self, cx: f32, y: f32, text: &str, scale: f32, color: [f32; 4]) {
        let w = Self::text_width(text, scale);
        self.text(cx - w * 0.5, y, text, scale, color);
    }

    pub fn text_centered_shadow(&mut self, cx: f32, y: f32, text: &str, scale: f32, color: [f32; 4]) {
        let w = Self::text_width(text, scale);
        self.text_shadow(cx - w * 0.5, y, text, scale, color);
    }

    /// Draw a registered HUD image. `uv` = [u0, v0, u1, v1]; `color` multiplies.
    pub fn image(&mut self, id: u32, x: f32, y: f32, w: f32, h: f32, uv: [f32; 4], color: [f32; 4]) {
        let c = linear_color(color);
        let p = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let u = [[uv[0], uv[1]], [uv[2], uv[1]], [uv[2], uv[3]], [uv[0], uv[3]]];
        self.quad_raw(p, u, c, HUD_TEX_USER_BASE + id);
    }

    /// Draw a registered HUD image centred on `(cx, cy)` and rotated by `rotation`
    /// radians (clockwise on screen). This is the sprite primitive for 2D games:
    /// register your art once with [`HudBatch::add_image`], then call `sprite` for
    /// every instance (use the `uv` rect to pick an atlas frame). `color` multiplies
    /// (alpha fades).
    pub fn sprite(&mut self, id: u32, cx: f32, cy: f32, w: f32, h: f32, rotation: f32, uv: [f32; 4], color: [f32; 4]) {
        let c = linear_color(color);
        let (s, co) = rotation.sin_cos();
        let hw = w * 0.5;
        let hh = h * 0.5;
        let corner = |dx: f32, dy: f32| [cx + dx * co - dy * s, cy + dx * s + dy * co];
        let p = [corner(-hw, -hh), corner(hw, -hh), corner(hw, hh), corner(-hw, hh)];
        let u = [[uv[0], uv[1]], [uv[2], uv[1]], [uv[2], uv[3]], [uv[0], uv[3]]];
        self.quad_raw(p, u, c, HUD_TEX_USER_BASE + id);
    }

    /// Axis-aligned filled bar (health / progress / speed).
    pub fn bar(&mut self, x: f32, y: f32, w: f32, h: f32, frac: f32, bg: [f32; 4], fg: [f32; 4], border: [f32; 4]) {
        self.rect(x - 2.0, y - 2.0, w + 4.0, h + 4.0, bg);
        let fw = (w * frac.clamp(0.0, 1.0)).max(0.0);
        if fw > 0.0 {
            self.rect(x, y, fw, h, fg);
        }
        self.rect_outline(x - 2.0, y - 2.0, w + 4.0, h + 4.0, 1.0, border);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_emit_vertices_and_batch_commands() {
        let mut h = HudBatch::new(1280.0, 720.0);
        h.rect(10.0, 10.0, 100.0, 20.0, palette::WHITE);
        h.rect(10.0, 40.0, 100.0, 20.0, palette::BLACK);
        h.text(10.0, 80.0, "KTM", 2.0, palette::GOLD);
        assert_eq!(h.commands.len(), 2);
        assert_eq!(h.commands[0].tex, HUD_TEX_WHITE);
        assert_eq!(h.commands[0].index_count, 12);
        assert_eq!(h.commands[1].tex, HUD_TEX_FONT);
        assert_eq!(h.commands[1].index_count, 18);
        assert_eq!(h.vertices[0].pos, [10.0 / 1280.0 * 2.0 - 1.0, 1.0 - 10.0 / 720.0 * 2.0]);
    }

    #[test]
    fn srgb_conversion_is_sane() {
        assert!((srgb_to_linear(0.0) - 0.0).abs() < 1e-6);
        assert!((srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
        assert!((srgb_to_linear(0.5) - 0.214).abs() < 0.01);
    }
}
