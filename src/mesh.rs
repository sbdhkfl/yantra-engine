//! Procedural mesh primitives and the engine vertex format.
//!
//! Yantra meshes are plain indexed triangle lists with position, normal, UV and
//! an RGBA vertex colour. The alpha channel of the vertex colour is a *tint
//! mask*: `1.0` means the per-entity / per-draw tint (and material base colour)
//! recolours the vertex, `0.0` pins the vertex to its authored colour (useful
//! for car glass, wheels, window panes, etc.). Static geometry is baked at
//! scene load, so the mask is only visible for dynamic draws.

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec2, Vec3};
use serde::{Deserialize, Serialize};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, Serialize, Deserialize)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

impl Vertex {
    pub fn new(pos: Vec3, normal: Vec3, uv: Vec2, color: [f32; 4]) -> Self {
        Self {
            pos: pos.to_array(),
            normal: normal.to_array(),
            uv: uv.to_array(),
            color,
        }
    }

    /// Vertex buffer layout used by every Yantra mesh pipeline.
    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
            0 => Float32x3,
            1 => Float32x3,
            2 => Float32x2,
            3 => Float32x4
        ];
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &ATTRS,
        }
    }
}

/// Indexed triangle mesh.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl MeshData {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty() || self.vertices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Axis-aligned bounds of the mesh in local space.
    pub fn bounds(&self) -> (Vec3, Vec3) {
        if self.vertices.is_empty() {
            return (Vec3::ZERO, Vec3::ZERO);
        }
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for v in &self.vertices {
            let p = Vec3::from_array(v.pos);
            min = min.min(p);
            max = max.max(p);
        }
        (min, max)
    }

    /// Merge `other` into `self` after transforming it by `transform`.
    ///
    /// `tint` is applied through the vertex alpha mask:
    /// `rgb = rgb * mix(1, tint.rgb, mask)`, and the mask itself is multiplied
    /// by `tint.a`, so stacked merges stay associative.
    pub fn merge_transformed(&mut self, other: &MeshData, transform: Mat4, tint: [f32; 4]) {
        let base = self.vertices.len() as u32;
        let nmat = Mat3::from_mat4(transform).inverse().transpose();
        for v in &other.vertices {
            let p = transform.transform_point3(Vec3::from_array(v.pos));
            let n = (nmat * Vec3::from_array(v.normal)).normalize_or_zero();
            let mask = v.color[3];
            let m = [
                1.0 + (tint[0] - 1.0) * mask,
                1.0 + (tint[1] - 1.0) * mask,
                1.0 + (tint[2] - 1.0) * mask,
            ];
            self.vertices.push(Vertex {
                pos: p.to_array(),
                normal: n.to_array(),
                uv: v.uv,
                color: [
                    v.color[0] * m[0],
                    v.color[1] * m[1],
                    v.color[2] * m[2],
                    mask * tint[3],
                ],
            });
        }
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    /// Return a transformed copy of this mesh.
    pub fn transformed(&self, transform: Mat4, tint: [f32; 4]) -> MeshData {
        let mut out = MeshData::new();
        out.merge_transformed(self, transform, tint);
        out
    }

    pub fn append(&mut self, other: &MeshData) {
        self.merge_transformed(other, Mat4::IDENTITY, [1.0; 4]);
    }

    /// Recompute smooth normals from the triangle geometry.
    pub fn recompute_normals(&mut self) {
        for v in &mut self.vertices {
            v.normal = [0.0; 3];
        }
        for tri in self.indices.chunks_exact(3) {
            let a = Vec3::from_array(self.vertices[tri[0] as usize].pos);
            let b = Vec3::from_array(self.vertices[tri[1] as usize].pos);
            let c = Vec3::from_array(self.vertices[tri[2] as usize].pos);
            let n = (b - a).cross(c - a);
            for &i in tri {
                let v = &mut self.vertices[i as usize];
                v.normal[0] += n.x;
                v.normal[1] += n.y;
                v.normal[2] += n.z;
            }
        }
        for v in &mut self.vertices {
            let n = Vec3::from_array(v.normal).normalize_or_zero();
            v.normal = n.to_array();
        }
    }

    /// Scale all UV coordinates (handy for tiling materials onto 0..1 meshes).
    pub fn scale_uv(&mut self, su: f32, sv: f32) {
        for v in &mut self.vertices {
            v.uv[0] *= su;
            v.uv[1] *= sv;
        }
    }
}

/// Convenience builder for procedural geometry.
///
/// UVs are generated in **metres** for boxes, cylinders and spheres; materials
/// tile textures using `uv_scale = 1 / tile_size_in_metres`.
#[derive(Clone, Debug)]
pub struct MeshBuilder {
    pub mesh: MeshData,
    pub color: [f32; 4],
    /// UV density: texture repeats every `1.0 / uv_density` metres.
    pub uv_density: f32,
}

impl Default for MeshBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MeshBuilder {
    pub fn new() -> Self {
        Self {
            mesh: MeshData::new(),
            color: [1.0, 1.0, 1.0, 1.0],
            uv_density: 1.0,
        }
    }

    /// Set the current colour (RGB in linear-ish 0..1) and tint mask (alpha).
    pub fn color(&mut self, rgb: [f32; 3]) -> &mut Self {
        self.color = [rgb[0], rgb[1], rgb[2], 1.0];
        self
    }

    pub fn color_a(&mut self, rgb: [f32; 3], mask: f32) -> &mut Self {
        self.color = [rgb[0], rgb[1], rgb[2], mask];
        self
    }

    pub fn rgba(&mut self, rgba: [f32; 4]) -> &mut Self {
        self.color = rgba;
        self
    }

    pub fn uv_density(&mut self, d: f32) -> &mut Self {
        self.uv_density = d;
        self
    }

    fn push_vertex(&mut self, pos: Vec3, normal: Vec3, uv: Vec2) -> u32 {
        let idx = self.mesh.vertices.len() as u32;
        self.mesh.vertices.push(Vertex::new(pos, normal, uv, self.color));
        idx
    }

    fn tri(&mut self, a: u32, b: u32, c: u32) {
        self.mesh.indices.extend_from_slice(&[a, b, c]);
    }

    /// Add a quad with explicit corner positions, UVs and a face normal.
    /// Corners are expected in counter-clockwise order when seen from the front.
    pub fn quad(&mut self, p: [Vec3; 4], uv: [Vec2; 4], normal: Vec3) -> &mut Self {
        let n = normal.normalize_or_zero();
        let i0 = self.push_vertex(p[0], n, uv[0]);
        let i1 = self.push_vertex(p[1], n, uv[1]);
        let i2 = self.push_vertex(p[2], n, uv[2]);
        let i3 = self.push_vertex(p[3], n, uv[3]);
        self.tri(i0, i1, i2);
        self.tri(i0, i2, i3);
        self
    }

    /// Add a quad whose UVs are derived from edge lengths in metres.
    pub fn quad_auto(&mut self, p: [Vec3; 4], normal: Vec3) -> &mut Self {
        let d = self.uv_density;
        let u = (p[1] - p[0]).length() * d;
        let v = (p[3] - p[0]).length() * d;
        self.quad(
            p,
            [
                Vec2::new(0.0, 0.0),
                Vec2::new(u, 0.0),
                Vec2::new(u, v),
                Vec2::new(0.0, v),
            ],
            normal,
        )
    }

    /// Add a quad with a per-corner RGBA colour (ignores `self.color`).
    pub fn quad_colored(&mut self, p: [Vec3; 4], uv: [Vec2; 4], normal: Vec3, colors: [[f32; 4]; 4]) -> &mut Self {
        let n = normal.normalize_or_zero();
        let base = self.mesh.vertices.len() as u32;
        for i in 0..4 {
            self.mesh.vertices.push(Vertex::new(p[i], n, uv[i], colors[i]));
        }
        self.mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        self
    }

    /// Add a triangle (CCW order, explicit normal and colours).
    pub fn triangle(&mut self, p: [Vec3; 3], uv: [Vec2; 3], normal: Vec3) -> &mut Self {
        let n = normal.normalize_or_zero();
        let i0 = self.push_vertex(p[0], n, uv[0]);
        let i1 = self.push_vertex(p[1], n, uv[1]);
        let i2 = self.push_vertex(p[2], n, uv[2]);
        self.tri(i0, i1, i2);
        self
    }

    /// Axis-aligned box centred at `center` with full extents `size`.
    pub fn add_box(&mut self, center: Vec3, size: Vec3) -> &mut Self {
        self.add_box_rot(center, size, Mat3::IDENTITY)
    }

    /// Oriented box: `rot` is a pure rotation matrix applied around `center`.
    pub fn add_box_rot(&mut self, center: Vec3, size: Vec3, rot: Mat3) -> &mut Self {
        let h = size * 0.5;
        let c = |x: f32, y: f32, z: f32| center + rot * Vec3::new(x * h.x, y * h.y, z * h.z);
        let axes = [rot * Vec3::X, rot * Vec3::Y, rot * Vec3::Z];
        let d = self.uv_density;
        let (sx, sy, sz) = ((size.x * d).max(0.001), (size.y * d).max(0.001), (size.z * d).max(0.001));

        // +X
        self.quad(
            [c(1.0, -1.0, 1.0), c(1.0, 1.0, 1.0), c(1.0, 1.0, -1.0), c(1.0, -1.0, -1.0)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, sy), Vec2::new(sz, sy), Vec2::new(sz, 0.0)],
            axes[0],
        );
        // -X
        self.quad(
            [c(-1.0, -1.0, -1.0), c(-1.0, 1.0, -1.0), c(-1.0, 1.0, 1.0), c(-1.0, -1.0, 1.0)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, sy), Vec2::new(sz, sy), Vec2::new(sz, 0.0)],
            -axes[0],
        );
        // +Y
        self.quad(
            [c(-1.0, 1.0, 1.0), c(1.0, 1.0, 1.0), c(1.0, 1.0, -1.0), c(-1.0, 1.0, -1.0)],
            [Vec2::new(0.0, 0.0), Vec2::new(sx, 0.0), Vec2::new(sx, sz), Vec2::new(0.0, sz)],
            axes[1],
        );
        // -Y
        self.quad(
            [c(-1.0, -1.0, -1.0), c(1.0, -1.0, -1.0), c(1.0, -1.0, 1.0), c(-1.0, -1.0, 1.0)],
            [Vec2::new(0.0, 0.0), Vec2::new(sx, 0.0), Vec2::new(sx, sz), Vec2::new(0.0, sz)],
            -axes[1],
        );
        // +Z
        self.quad(
            [c(1.0, -1.0, 1.0), c(1.0, 1.0, 1.0), c(-1.0, 1.0, 1.0), c(-1.0, -1.0, 1.0)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, sy), Vec2::new(sx, sy), Vec2::new(sx, 0.0)],
            axes[2],
        );
        // -Z
        self.quad(
            [c(-1.0, -1.0, -1.0), c(-1.0, 1.0, -1.0), c(1.0, 1.0, -1.0), c(1.0, -1.0, -1.0)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, sy), Vec2::new(sx, sy), Vec2::new(sx, 0.0)],
            -axes[2],
        );
        self
    }

    /// Box specified by min / max corners (axis aligned).
    pub fn add_box_minmax(&mut self, min: Vec3, max: Vec3) -> &mut Self {
        self.add_box((min + max) * 0.5, max - min)
    }

    /// Add a flat horizontal rectangle at height `y` (normal +Y).
    pub fn add_plane(&mut self, center_x: f32, y: f32, center_z: f32, size_x: f32, size_z: f32) -> &mut Self {
        let hx = size_x * 0.5;
        let hz = size_z * 0.5;
        let d = self.uv_density;
        let ux = size_x * d;
        let vz = size_z * d;
        self.quad(
            [
                Vec3::new(center_x - hx, y, center_z + hz),
                Vec3::new(center_x + hx, y, center_z + hz),
                Vec3::new(center_x + hx, y, center_z - hz),
                Vec3::new(center_x - hx, y, center_z - hz),
            ],
            [
                Vec2::new(0.0, 0.0),
                Vec2::new(ux, 0.0),
                Vec2::new(ux, vz),
                Vec2::new(0.0, vz),
            ],
            Vec3::Y,
        );
        self
    }

    /// Vertical frustum / cylinder. `base` is the centre of the bottom cap.
    /// Smooth side normals when `smooth` is true, faceted otherwise.
    pub fn add_cylinder(&mut self, base: Vec3, r_bottom: f32, r_top: f32, height: f32, segments: u32, smooth: bool) -> &mut Self {
        let seg = segments.max(3);
        let d = self.uv_density;
        let r_avg = (r_bottom + r_top) * 0.5;
        let circumference = std::f32::consts::TAU * r_avg * d.max(0.0001);
        let vheight = height * d;
        let slope = (r_bottom - r_top) / height.max(0.0001);

        for i in 0..seg {
            let a0 = i as f32 / seg as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / seg as f32 * std::f32::consts::TAU;
            let (s0, c0) = a0.sin_cos();
            let (s1, c1) = a1.sin_cos();
            let p0b = base + Vec3::new(c0 * r_bottom, 0.0, s0 * r_bottom);
            let p1b = base + Vec3::new(c1 * r_bottom, 0.0, s1 * r_bottom);
            let p0t = base + Vec3::new(c0 * r_top, height, s0 * r_top);
            let p1t = base + Vec3::new(c1 * r_top, height, s1 * r_top);
            let u0 = i as f32 / seg as f32 * circumference;
            let u1 = (i + 1) as f32 / seg as f32 * circumference;

            if smooth {
                let n0 = Vec3::new(c0, slope, s0).normalize();
                let n1 = Vec3::new(c1, slope, s1).normalize();
                let idx = self.mesh.vertices.len() as u32;
                if r_top > 0.0001 {
                    self.mesh.vertices.push(Vertex::new(p0b, n0, Vec2::new(u0, 0.0), self.color));
                    self.mesh.vertices.push(Vertex::new(p0t, n0, Vec2::new(u0, vheight), self.color));
                    self.mesh.vertices.push(Vertex::new(p1t, n1, Vec2::new(u1, vheight), self.color));
                    self.mesh.vertices.push(Vertex::new(p1b, n1, Vec2::new(u1, 0.0), self.color));
                    self.mesh.indices.extend_from_slice(&[idx, idx + 1, idx + 2, idx, idx + 2, idx + 3]);
                } else {
                    // Cone apex: single top vertex
                    self.mesh.vertices.push(Vertex::new(p0b, n0, Vec2::new(u0, 0.0), self.color));
                    self.mesh.vertices.push(Vertex::new(p0t, n0, Vec2::new(u0, vheight), self.color));
                    self.mesh.vertices.push(Vertex::new(p1b, n1, Vec2::new(u1, 0.0), self.color));
                    self.mesh.indices.extend_from_slice(&[idx, idx + 1, idx + 2]);
                }
            } else {
                let mid = (a0 + a1) * 0.5;
                let n = Vec3::new(mid.cos(), slope, mid.sin()).normalize();
                let uvs = [
                    Vec2::new(u0, 0.0),
                    Vec2::new(u0, vheight),
                    Vec2::new(u1, vheight),
                    Vec2::new(u1, 0.0),
                ];
                if r_top > 0.0001 {
                    self.quad([p0b, p0t, p1t, p1b], uvs, n);
                } else {
                    self.triangle([p0b, p0t, p1b], [uvs[0], uvs[1], uvs[3]], n);
                }
            }
        }

        // Caps
        if r_top > 0.0001 {
            self.add_disc(base + Vec3::new(0.0, height, 0.0), r_top, seg, true);
        }
        if r_bottom > 0.0001 {
            self.add_disc(base, r_bottom, seg, false);
        }
        self
    }

    /// Flat disc facing up (`normal_up = true`) or down.
    pub fn add_disc(&mut self, center: Vec3, radius: f32, segments: u32, normal_up: bool) -> &mut Self {
        let seg = segments.max(3);
        let n = if normal_up { Vec3::Y } else { -Vec3::Y };
        let d = self.uv_density;
        let idx = self.mesh.vertices.len() as u32;
        self.mesh.vertices.push(Vertex::new(center, n, Vec2::new(0.5, 0.5), self.color));
        for i in 0..=seg {
            let a = i as f32 / seg as f32 * std::f32::consts::TAU;
            let (s, c) = a.sin_cos();
            let p = center + Vec3::new(c * radius, 0.0, s * radius);
            self.mesh.vertices.push(Vertex::new(p, n, Vec2::new(c * radius * d, s * radius * d), self.color));
        }
        for i in 0..seg {
            let a = idx + 1 + i;
            let b = idx + 2 + i;
            if normal_up {
                self.tri(idx, b, a);
            } else {
                self.tri(idx, a, b);
            }
        }
        self
    }

    /// UV sphere (smooth normals).
    pub fn add_sphere(&mut self, center: Vec3, radius: f32, segments: u32, rings: u32) -> &mut Self {
        let seg = segments.max(3);
        let rng = rings.max(2);
        let d = self.uv_density;
        let circ = std::f32::consts::TAU * radius * d;
        let idx = self.mesh.vertices.len() as u32;
        for r in 0..=rng {
            let v = r as f32 / rng as f32;
            let phi = v * std::f32::consts::PI;
            let (sp, cp) = phi.sin_cos();
            for s in 0..=seg {
                let u = s as f32 / seg as f32;
                let theta = u * std::f32::consts::TAU;
                let (st, ct) = theta.sin_cos();
                let n = Vec3::new(sp * ct, cp, sp * st);
                let p = center + n * radius;
                self.mesh.vertices.push(Vertex::new(p, n, Vec2::new(u * circ, v * std::f32::consts::PI * radius * d), self.color));
            }
        }
        let row = seg + 1;
        for r in 0..rng {
            for s in 0..seg {
                let a = idx + r * row + s;
                let b = a + row;
                // Outward-facing winding
                self.mesh.indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
            }
        }
        self
    }

    /// Square pyramid / frustum roof. Base centre at `base_center`, top face at
    /// `height` with half-extent `top_half` (use 0.0 for a pointed pyramid).
    pub fn add_pyramid(&mut self, base_center: Vec3, half: f32, height: f32, top_half: f32) -> &mut Self {
        let b = base_center;
        let t = base_center + Vec3::new(0.0, height, 0.0);
        let h = half;
        let th = top_half;
        let d = self.uv_density;
        let slant = (height * height + (h - th).abs().powi(2)).sqrt() * d;
        let w = 2.0 * h * d;
        // +Z
        self.quad(
            [b + Vec3::new(-h, 0.0, h), b + Vec3::new(-th, height, th), b + Vec3::new(th, height, th), b + Vec3::new(h, 0.0, h)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, slant), Vec2::new(w, slant), Vec2::new(w, 0.0)],
            Vec3::new(0.0, h - th, height).normalize(),
        );
        // -Z
        self.quad(
            [b + Vec3::new(h, 0.0, -h), b + Vec3::new(th, height, -th), b + Vec3::new(-th, height, -th), b + Vec3::new(-h, 0.0, -h)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, slant), Vec2::new(w, slant), Vec2::new(w, 0.0)],
            Vec3::new(0.0, h - th, -height).normalize(),
        );
        // +X
        self.quad(
            [b + Vec3::new(h, 0.0, h), b + Vec3::new(th, height, th), b + Vec3::new(th, height, -th), b + Vec3::new(h, 0.0, -h)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, slant), Vec2::new(w, slant), Vec2::new(w, 0.0)],
            Vec3::new(height, h - th, 0.0).normalize(),
        );
        // -X
        self.quad(
            [b + Vec3::new(-h, 0.0, -h), b + Vec3::new(-th, height, -th), b + Vec3::new(-th, height, th), b + Vec3::new(-h, 0.0, h)],
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, slant), Vec2::new(w, slant), Vec2::new(w, 0.0)],
            Vec3::new(-height, h - th, 0.0).normalize(),
        );
        if th > 0.0001 {
            let _ = t;
            self.quad(
                [
                    b + Vec3::new(-th, height, th),
                    b + Vec3::new(th, height, th),
                    b + Vec3::new(th, height, -th),
                    b + Vec3::new(-th, height, -th),
                ],
                [Vec2::new(0.0, 0.0), Vec2::new(w * 0.5, 0.0), Vec2::new(w * 0.5, w * 0.5), Vec2::new(0.0, w * 0.5)],
                Vec3::Y,
            );
        }
        self
    }

    /// Merge another mesh into this builder with a transform and colour tint.
    pub fn add_mesh(&mut self, mesh: &MeshData, transform: Mat4, tint: [f32; 4]) -> &mut Self {
        self.mesh.merge_transformed(mesh, transform, tint);
        self
    }

    pub fn build(self) -> MeshData {
        self.mesh
    }
}

/// Rotate a vector around the Y axis by `yaw` radians.
pub fn yaw_vec(v: Vec3, yaw: f32) -> Vec3 {
    let (s, c) = yaw.sin_cos();
    Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_has_expected_counts_and_bounds() {
        let mut b = MeshBuilder::new();
        b.add_box(Vec3::new(0.0, 1.0, 0.0), Vec3::new(2.0, 2.0, 2.0));
        let m = b.build();
        assert_eq!(m.vertices.len(), 24);
        assert_eq!(m.triangle_count(), 12);
        let (min, max) = m.bounds();
        assert!((min - Vec3::new(-1.0, 0.0, -1.0)).length() < 1e-5);
        assert!((max - Vec3::new(1.0, 2.0, 1.0)).length() < 1e-5);
    }

    #[test]
    fn cylinder_sphere_pyramid_build() {
        let mut b = MeshBuilder::new();
        b.add_cylinder(Vec3::ZERO, 1.0, 0.8, 3.0, 12, true);
        b.add_cylinder(Vec3::new(5.0, 0.0, 0.0), 1.0, 0.0, 3.0, 8, false);
        b.add_sphere(Vec3::new(0.0, 5.0, 0.0), 1.0, 12, 8);
        b.add_pyramid(Vec3::new(0.0, 8.0, 0.0), 2.0, 1.5, 0.2);
        let m = b.build();
        assert!(m.triangle_count() > 100);
        assert!(m.vertices.iter().all(|v| v.pos.iter().all(|f| f.is_finite())));
    }

    #[test]
    fn tint_mask_is_respected_when_merging() {
        let mut src = MeshBuilder::new();
        src.rgba([1.0, 1.0, 1.0, 1.0]).add_box(Vec3::ZERO, Vec3::ONE);
        src.rgba([0.2, 0.2, 0.2, 0.0]).add_box(Vec3::X, Vec3::ONE);
        let out = src.build().transformed(Mat4::IDENTITY, [1.0, 0.0, 0.0, 1.0]);
        // First 24 verts tinted red, next 24 remain grey.
        assert!((out.vertices[0].color[1] - 0.0).abs() < 1e-6);
        assert!((out.vertices[24].color[0] - 0.2).abs() < 1e-6);
    }
}
