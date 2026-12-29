//! Lightweight deterministic collision world: axis-aligned solids indexed by a
//! uniform XZ grid. Used by Yantra's simulation helpers and games.
//!
//! Characters are circles in the XZ plane; vehicles use several circles along
//! their length. All queries are pure functions of the input, which keeps
//! headless playtests reproducible.

use crate::scene::Scene;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Solid {
    pub id: u32,
    pub min: Vec3,
    pub max: Vec3,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub entity_id: String,
}

#[derive(Clone, Debug)]
pub struct CollisionWorld {
    solids: Vec<Solid>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    cell: f32,
    min_y_filter: f32,
}

impl Default for CollisionWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl CollisionWorld {
    pub fn new() -> Self {
        Self {
            solids: Vec::new(),
            grid: HashMap::new(),
            cell: 16.0,
            min_y_filter: 0.35,
        }
    }

    /// Build from all entities that carry a collider. Colliders entirely below
    /// `min_y_filter` (flat rugs, road paint) are ignored for movement so the
    /// player does not trip over decorative low boxes.
    pub fn from_scene(scene: &Scene) -> Self {
        let mut world = Self::new();
        for e in &scene.entities {
            if let Some(c) = &e.collider {
                let (mn, mx) = c.world_aabb(&e.transform);
                if mx.y <= world.min_y_filter {
                    continue;
                }
                world.insert_aabb(mn, mx, &e.tag, &e.id);
            }
        }
        world
    }

    pub fn insert_aabb(&mut self, min: Vec3, max: Vec3, tag: &str, entity_id: &str) -> u32 {
        let id = self.solids.len() as u32;
        let solid = Solid {
            id,
            min,
            max,
            tag: tag.to_string(),
            entity_id: entity_id.to_string(),
        };
        let c = self.cell;
        let x0 = (min.x / c).floor() as i32;
        let x1 = (max.x / c).floor() as i32;
        let z0 = (min.z / c).floor() as i32;
        let z1 = (max.z / c).floor() as i32;
        for gx in x0..=x1 {
            for gz in z0..=z1 {
                self.grid.entry((gx, gz)).or_default().push(id);
            }
        }
        self.solids.push(solid);
        id
    }

    pub fn solids(&self) -> &[Solid] {
        &self.solids
    }

    pub fn len(&self) -> usize {
        self.solids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.solids.is_empty()
    }

    fn candidates(&self, min_x: f32, max_x: f32, min_z: f32, max_z: f32) -> Vec<u32> {
        let c = self.cell;
        let x0 = (min_x / c).floor() as i32;
        let x1 = (max_x / c).floor() as i32;
        let z0 = (min_z / c).floor() as i32;
        let z1 = (max_z / c).floor() as i32;
        let mut out = Vec::new();
        for gx in x0..=x1 {
            for gz in z0..=z1 {
                if let Some(list) = self.grid.get(&(gx, gz)) {
                    out.extend_from_slice(list);
                }
            }
        }
        out
    }

    /// Resolve a vertical cylinder (circle in XZ, spanning `pos.y .. pos.y + height`)
    /// against all solids. Returns the corrected position, whether anything was
    /// hit, and the accumulated push normal (XZ) if hit.
    pub fn resolve_circle(&self, pos: Vec3, radius: f32, height: f32) -> (Vec3, bool, Vec2) {
        let mut p = pos;
        let mut hit = false;
        let mut normal = Vec2::ZERO;
        // Two passes handle corners where two solids push the circle.
        for _ in 0..3 {
            let mut moved = false;
            let cands = self.candidates(p.x - radius, p.x + radius, p.z - radius, p.z + radius);
            let mut seen = std::collections::HashSet::new();
            for id in cands {
                if !seen.insert(id) {
                    continue;
                }
                let s = &self.solids[id as usize];
                if s.max.y <= self.min_y_filter
                    || p.y + height <= s.min.y + 0.05
                    || p.y >= s.max.y - 0.05
                {
                    continue;
                }
                let closest_x = p.x.clamp(s.min.x, s.max.x);
                let closest_z = p.z.clamp(s.min.z, s.max.z);
                let dx = p.x - closest_x;
                let dz = p.z - closest_z;
                let d2 = dx * dx + dz * dz;
                if d2 >= radius * radius {
                    continue;
                }
                let push;
                let n;
                if d2 > 1e-8 {
                    let d = d2.sqrt();
                    n = Vec2::new(dx / d, dz / d);
                    push = radius - d;
                } else {
                    // Centre is inside the box: exit through the nearest face.
                    let left = p.x - s.min.x;
                    let right = s.max.x - p.x;
                    let back = p.z - s.min.z;
                    let front = s.max.z - p.z;
                    let m = left.min(right).min(back).min(front);
                    if m == left {
                        n = Vec2::new(-1.0, 0.0);
                        push = left + radius;
                    } else if m == right {
                        n = Vec2::new(1.0, 0.0);
                        push = right + radius;
                    } else if m == back {
                        n = Vec2::new(0.0, -1.0);
                        push = back + radius;
                    } else {
                        n = Vec2::new(0.0, 1.0);
                        push = front + radius;
                    }
                }
                p.x += n.x * push;
                p.z += n.y * push;
                normal += n;
                hit = true;
                moved = true;
            }
            if !moved {
                break;
            }
        }
        (p, hit, normal.normalize_or_zero())
    }

    /// True if a vertical cylinder at `pos` overlaps any solid.
    pub fn overlaps_circle(&self, pos: Vec3, radius: f32, height: f32) -> bool {
        let cands = self.candidates(pos.x - radius, pos.x + radius, pos.z - radius, pos.z + radius);
        let mut seen = std::collections::HashSet::new();
        for id in cands {
            if !seen.insert(id) {
                continue;
            }
            let s = &self.solids[id as usize];
            if s.max.y <= self.min_y_filter
                || pos.y + height <= s.min.y + 0.05
                || pos.y >= s.max.y - 0.05
            {
                continue;
            }
            let cx = pos.x.clamp(s.min.x, s.max.x);
            let cz = pos.z.clamp(s.min.z, s.max.z);
            let dx = pos.x - cx;
            let dz = pos.z - cz;
            if dx * dx + dz * dz < radius * radius {
                return true;
            }
        }
        false
    }

    /// Circle-vs-circle resolution helper used for vehicles / characters.
    pub fn raycast_2d(&self, origin: Vec2, dir: Vec2, max_dist: f32) -> Option<(u32, f32)> {
        let dir = dir.normalize_or_zero();
        if dir == Vec2::ZERO {
            return None;
        }
        let end = origin + dir * max_dist;
        let cands = self.candidates(origin.x.min(end.x), origin.x.max(end.x), origin.y.min(end.y), origin.y.max(end.y));
        let mut best: Option<(u32, f32)> = None;
        for id in cands {
            let s = &self.solids[id as usize];
            if let Some(t) = ray_aabb_2d(origin, dir, max_dist, Vec2::new(s.min.x, s.min.z), Vec2::new(s.max.x, s.max.z)) {
                if best.map(|(_, bt)| t < bt).unwrap_or(true) {
                    best = Some((id, t));
                }
            }
        }
        best
    }

    /// First solid hit by a 3D ray (slab test), within `max_dist`.
    pub fn raycast_3d(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<(u32, f32)> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO {
            return None;
        }
        let end = origin + dir * max_dist;
        let cands = self.candidates(
            origin.x.min(end.x),
            origin.x.max(end.x),
            origin.z.min(end.z),
            origin.z.max(end.z),
        );
        let mut best: Option<(u32, f32)> = None;
        for id in cands {
            let s = &self.solids[id as usize];
            if let Some(t) = ray_aabb_3d(origin, dir, max_dist, s.min, s.max) {
                if best.map(|(_, bt)| t < bt).unwrap_or(true) {
                    best = Some((id, t));
                }
            }
        }
        best
    }

    pub fn solid(&self, id: u32) -> &Solid {
        &self.solids[id as usize]
    }
}

/// 2D ray vs AABB (slab method). Returns entry distance.
pub fn ray_aabb_2d(origin: Vec2, dir: Vec2, max_dist: f32, min: Vec2, max: Vec2) -> Option<f32> {
    let mut tmin = 0.0f32;
    let mut tmax = max_dist;
    for axis in 0..2 {
        let o = origin[axis];
        let d = dir[axis];
        let lo = min[axis];
        let hi = max[axis];
        if d.abs() < 1e-8 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let mut t1 = (lo - o) / d;
            let mut t2 = (hi - o) / d;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

/// 3D ray vs AABB. Returns entry distance along the ray.
pub fn ray_aabb_3d(origin: Vec3, dir: Vec3, max_dist: f32, min: Vec3, max: Vec3) -> Option<f32> {
    let mut tmin = 0.0f32;
    let mut tmax = max_dist;
    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let lo = min[axis];
        let hi = max[axis];
        if d.abs() < 1e-8 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let mut t1 = (lo - o) / d;
            let mut t2 = (hi - o) / d;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(tmin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circle_is_pushed_out_of_box() {
        let mut w = CollisionWorld::new();
        w.insert_aabb(Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 4.0, 2.0), "wall", "w1");
        let (p, hit, n) = w.resolve_circle(Vec3::new(2.4, 0.0, 1.0), 0.5, 1.7);
        assert!(hit);
        assert!((p.x - 2.5).abs() < 1e-4);
        assert!((n.x - 1.0).abs() < 1e-4);
    }

    #[test]
    fn raycast_hits_and_misses() {
        let mut w = CollisionWorld::new();
        w.insert_aabb(Vec3::new(5.0, 0.0, -1.0), Vec3::new(6.0, 3.0, 1.0), "wall", "w1");
        let hit = w.raycast_2d(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), 20.0);
        assert!(hit.is_some());
        assert!((hit.unwrap().1 - 5.0).abs() < 1e-4);
        assert!(w.raycast_2d(Vec2::new(0.0, 5.0), Vec2::new(1.0, 0.0), 20.0).is_none());
    }

    #[test]
    fn circle_can_walk_over_low_solids() {
        let mut w = CollisionWorld::new();
        w.insert_aabb(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.2, 1.0), "rug", "r");
        let (p, hit, _) = w.resolve_circle(Vec3::new(0.0, 0.0, 0.0), 0.4, 1.7);
        assert!(!hit);
        assert_eq!(p, Vec3::new(0.0, 0.0, 0.0));
    }
}
