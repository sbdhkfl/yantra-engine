//! Neon Arena: a small top-down arena survival game built only on Yantra.
//!
//! Windowed:  `cargo run --release`
//! Headless:  `cargo run -- --script playtests/smoke.json --out out/smoke`
//!
//! It is a complete, editable starting point for agents: static arena in
//! [`build_scene`], gameplay in [`Arena::step`], frame assembly (camera,
//! dynamic draws, point lights, HUD) in [`Arena::build_frame`], and machine
//! readable state in [`Arena::telemetry`].

use anyhow::Result;
use std::path::{Path, PathBuf};
use yantra::prelude::*;

const ARENA: f32 = 21.0;
const MAX_ENEMIES: usize = 32;
const MAX_PARTICLES: usize = 240;
const PLAYER_R: f32 = 0.6;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Title,
    Playing,
    Paused,
    GameOver,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Title => "title",
            Mode::Playing => "playing",
            Mode::Paused => "paused",
            Mode::GameOver => "game_over",
        }
    }
}

/// Small deterministic PRNG so scripted runs and real runs agree.
struct Rng(u64);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    fn f(&mut self) -> f32 {
        (self.next_u32() & 0xFFFF) as f32 / 65535.0
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
}

#[derive(Clone, Copy)]
struct Enemy {
    pos: Vec2,
    hp: f32,
    speed: f32,
    hit_cd: f32,
    flash: f32,
    spin: f32,
    bob: f32,
}

#[derive(Clone, Copy)]
struct Bolt {
    pos: Vec2,
    vel: Vec2,
    life: f32,
}

struct Particle {
    pos: Vec3,
    vel: Vec3,
    life: f32,
    max_life: f32,
    color: [f32; 3],
    size: f32,
}

struct Flash {
    pos: Vec3,
    life: f32,
    max_life: f32,
    color: [f32; 3],
    radius: f32,
    intensity: f32,
}

struct Arena {
    world: CollisionWorld,
    mode: Mode,
    rng: Rng,
    time: f32,
    // player
    player: Vec2,
    vel: Vec2,
    aim: f32,
    hp: f32,
    fire_cd: f32,
    dash_cd: f32,
    dash_t: f32,
    dash_dir: Vec2,
    invuln: f32,
    // entities
    enemies: Vec<Enemy>,
    bolts: Vec<Bolt>,
    particles: Vec<Particle>,
    flashes: Vec<Flash>,
    // progression
    wave: u32,
    spawn_left: u32,
    spawn_t: f32,
    wave_delay: f32,
    banner_t: f32,
    score: u32,
    kills: u32,
    shots: u32,
    fx_spawned: u32,
    // ui state
    viewport: (u32, u32),
    title_time: f32,
    over_t: f32,
    wants_quit: bool,
    glow: Vec<u8>,
}

fn radial_glow(size: u32) -> Vec<u8> {
    let mut data = Vec::with_capacity((size * size * 4) as usize);
    let half = (size as f32 - 1.0) * 0.5;
    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - half) / half;
            let dy = (y as f32 - half) / half;
            let d = (dx * dx + dy * dy).sqrt().min(1.0);
            let a = ((1.0 - d).powf(2.2) * 255.0) as u8;
            data.extend_from_slice(&[255, 255, 255, a]);
        }
    }
    data
}

impl Arena {
    fn new(world: CollisionWorld, seed: u64) -> Self {
        Self {
            world,
            mode: Mode::Title,
            rng: Rng(seed.wrapping_mul(2862933555777941757).wrapping_add(3037000493)),
            time: 0.0,
            player: Vec2::ZERO,
            vel: Vec2::ZERO,
            aim: 0.0,
            hp: 100.0,
            fire_cd: 0.3,
            dash_cd: 0.0,
            dash_t: 0.0,
            dash_dir: Vec2::X,
            invuln: 0.0,
            enemies: Vec::new(),
            bolts: Vec::new(),
            particles: Vec::new(),
            flashes: Vec::new(),
            wave: 0,
            spawn_left: 0,
            spawn_t: 0.0,
            wave_delay: 0.8,
            banner_t: 0.0,
            score: 0,
            kills: 0,
            shots: 0,
            fx_spawned: 0,
            viewport: (1280, 720),
            title_time: 0.0,
            over_t: 0.0,
            wants_quit: false,
            glow: radial_glow(64),
        }
    }

    fn restart(&mut self) {
        self.mode = Mode::Playing;
        self.player = Vec2::ZERO;
        self.vel = Vec2::ZERO;
        self.aim = 0.0;
        self.hp = 100.0;
        self.fire_cd = 0.3;
        self.dash_cd = 0.0;
        self.dash_t = 0.0;
        self.invuln = 1.0;
        self.enemies.clear();
        self.bolts.clear();
        self.particles.clear();
        self.flashes.clear();
        self.wave = 0;
        self.spawn_left = 0;
        self.spawn_t = 0.0;
        self.wave_delay = 0.6;
        self.banner_t = 0.0;
        self.score = 0;
        self.kills = 0;
        self.shots = 0;
        self.over_t = 0.0;
    }

    fn start_wave(&mut self) {
        self.wave += 1;
        self.spawn_left = (4 + self.wave * 2).min(22);
        self.spawn_t = 0.0;
        self.banner_t = 2.0;
    }

    fn spawn_enemy(&mut self, pos: Vec2, hp: f32) {
        let wave = self.wave as f32;
        self.enemies.push(Enemy {
            pos,
            hp,
            speed: (2.3 + wave * 0.28).min(5.6),
            hit_cd: 0.5,
            flash: 0.0,
            spin: self.rng.range(0.0, 6.28),
            bob: self.rng.range(0.0, 6.28),
        });
    }

    fn spawn_enemy_at_edge(&mut self) {
        let mut best = Vec2::new(ARENA - 2.2, 0.0);
        for _ in 0..8 {
            let side = (self.rng.next_u32() % 4) as f32;
            let along = self.rng.range(-ARENA + 2.5, ARENA - 2.5);
            let edge = ARENA - 2.2;
            let p = match side as u32 {
                0 => Vec2::new(-edge, along),
                1 => Vec2::new(edge, along),
                2 => Vec2::new(along, -edge),
                _ => Vec2::new(along, edge),
            };
            best = p;
            if p.distance(self.player) > 7.0 {
                break;
            }
        }
        let hp = 100.0 + self.wave.saturating_sub(3) as f32 * 20.0;
        self.spawn_enemy(best, hp);
    }

    fn spawn_sparks(&mut self, pos: Vec3, color: [f32; 3], count: u32) {
        for _ in 0..count {
            let ang = self.rng.range(0.0, std::f32::consts::TAU);
            let sp = self.rng.range(2.0, 6.5);
            let life = self.rng.range(0.28, 0.6);
            self.particles.push(Particle {
                pos,
                vel: Vec3::new(ang.cos() * sp, self.rng.range(1.0, 5.5), ang.sin() * sp),
                life,
                max_life: life,
                color,
                size: self.rng.range(0.7, 1.3),
            });
            self.fx_spawned += 1;
        }
        if self.particles.len() > MAX_PARTICLES {
            let drop = self.particles.len() - MAX_PARTICLES;
            self.particles.drain(0..drop);
        }
    }

    fn spawn_explosion(&mut self, pos: Vec3, color: [f32; 3]) {
        self.spawn_sparks(pos, [1.0, 0.75, 0.3], 10);
        self.spawn_sparks(pos, color, 12);
        self.flashes.push(Flash {
            pos,
            life: 0.5,
            max_life: 0.5,
            color,
            radius: 7.5,
            intensity: 2.8,
        });
    }

    fn update_fx(&mut self, dt: f32) {
        for p in &mut self.particles {
            p.life -= dt;
            p.pos += p.vel * dt;
            p.vel.y -= 14.0 * dt;
            if p.pos.y < 0.07 {
                p.pos.y = 0.07;
                p.vel.y = -p.vel.y * 0.42;
            }
        }
        self.particles.retain(|p| p.life > 0.0);
        for f in &mut self.flashes {
            f.life -= dt;
        }
        self.flashes.retain(|f| f.life > 0.0);
    }

    fn step_playing(&mut self, dt: f32, input: &InputState) {
        // ---- movement -----------------------------------------------------
        let mut dir = Vec2::ZERO;
        if input.down("W") || input.down("Up") {
            dir.y -= 1.0;
        }
        if input.down("S") || input.down("Down") {
            dir.y += 1.0;
        }
        if input.down("A") || input.down("Left") {
            dir.x -= 1.0;
        }
        if input.down("D") || input.down("Right") {
            dir.x += 1.0;
        }
        if dir.length_squared() > 0.0 {
            dir = dir.normalize();
        }
        self.dash_cd = (self.dash_cd - dt).max(0.0);
        self.invuln = (self.invuln - dt).max(0.0);
        if input.pressed("Space") && self.dash_cd <= 0.0 {
            self.dash_dir = if dir.length_squared() > 0.0 {
                dir
            } else {
                Vec2::new(self.aim.cos(), self.aim.sin())
            };
            self.dash_t = 0.18;
            self.dash_cd = 1.1;
            self.invuln = self.invuln.max(0.32);
            let p = Vec3::new(self.player.x, 0.8, self.player.y);
            self.spawn_sparks(p, [0.25, 0.9, 1.0], 8);
        }
        let base_speed = 8.6;
        let target = if self.dash_t > 0.0 {
            self.dash_dir * base_speed * 3.4
        } else {
            dir * base_speed
        };
        self.dash_t = (self.dash_t - dt).max(0.0);
        let k = 1.0 - (-dt * 16.0).exp();
        self.vel = self.vel.lerp(target, k);
        let next = self.player + self.vel * dt;
        let (res, _, _) = self
            .world
            .resolve_circle(Vec3::new(next.x, 0.0, next.y), PLAYER_R, 1.7);
        self.player = Vec2::new(
            res.x.clamp(-ARENA + 0.75, ARENA - 0.75),
            res.z.clamp(-ARENA + 0.75, ARENA - 0.75),
        );

        // ---- aiming and auto-fire ----------------------------------------
        let mut nearest: Option<(usize, f32)> = None;
        for (i, e) in self.enemies.iter().enumerate() {
            let d = e.pos.distance(self.player);
            if d < 16.0 && nearest.map(|(_, bd)| d < bd).unwrap_or(true) {
                nearest = Some((i, d));
            }
        }
        if let Some((i, _)) = nearest {
            let to = self.enemies[i].pos - self.player;
            if to.length_squared() > 1e-4 {
                self.aim = to.y.atan2(to.x);
            }
        } else if dir.length_squared() > 0.0 {
            self.aim = dir.y.atan2(dir.x);
        }
        self.fire_cd -= dt;
        if self.fire_cd <= 0.0 {
            if let Some((i, _)) = nearest {
                let to = (self.enemies[i].pos - self.player).normalize_or_zero();
                if to.length_squared() > 0.0 {
                    self.bolts.push(Bolt {
                        pos: self.player + to * 0.85,
                        vel: to * 27.0,
                        life: 0.9,
                    });
                    self.fire_cd = 0.24;
                    self.shots += 1;
                }
            }
        }

        // ---- bolts ---------------------------------------------------------
        let mut i = 0;
        while i < self.bolts.len() {
            let mut b = self.bolts[i];
            b.pos += b.vel * dt;
            b.life -= dt;
            let mut dead = b.life <= 0.0;
            if !dead {
                let (res, hit, _) =
                    self.world
                        .resolve_circle(Vec3::new(b.pos.x, 0.0, b.pos.y), 0.2, 0.6);
                if hit {
                    dead = true;
                    self.spawn_sparks(Vec3::new(res.x, 0.8, res.z), [1.0, 0.85, 0.45], 5);
                } else if b.pos.x.abs() > ARENA || b.pos.y.abs() > ARENA {
                    dead = true;
                    self.spawn_sparks(Vec3::new(b.pos.x, 0.8, b.pos.y), [1.0, 0.85, 0.45], 4);
                }
            }
            let mut hit_enemy: Option<usize> = None;
            if !dead {
                for (ei, e) in self.enemies.iter().enumerate() {
                    if e.pos.distance(b.pos) < 0.9 {
                        hit_enemy = Some(ei);
                        break;
                    }
                }
            }
            if let Some(ei) = hit_enemy {
                dead = true;
                let ep = self.enemies[ei].pos;
                self.enemies[ei].hp -= 34.0;
                self.enemies[ei].flash = 0.14;
                self.spawn_sparks(Vec3::new(ep.x, 0.8, ep.y), [1.0, 0.55, 0.25], 6);
                if self.enemies[ei].hp <= 0.0 {
                    self.enemies.remove(ei);
                    self.score += 100;
                    self.kills += 1;
                    self.spawn_explosion(Vec3::new(ep.x, 0.8, ep.y), [1.0, 0.35, 0.12]);
                }
            }
            if dead {
                self.bolts.swap_remove(i);
            } else {
                self.bolts[i] = b;
                i += 1;
            }
        }

        // ---- enemies -------------------------------------------------------
        let count = self.enemies.len();
        for ei in 0..count {
            let mut e = self.enemies[ei];
            e.hit_cd = (e.hit_cd - dt).max(0.0);
            e.flash = (e.flash - dt).max(0.0);
            e.spin += dt * e.speed * 0.8;
            let to = self.player - e.pos;
            let dist = to.length().max(1e-4);
            e.pos += (to / dist) * e.speed * dt;
            for oj in 0..count {
                if oj != ei {
                    let d = e.pos - self.enemies[oj].pos;
                    let l = d.length();
                    if l > 1e-4 && l < 1.05 {
                        e.pos += (d / l) * (1.05 - l) * 0.5;
                    }
                }
            }
            let (res, _, _) =
                self.world
                    .resolve_circle(Vec3::new(e.pos.x, 0.0, e.pos.y), 0.55, 1.5);
            e.pos = Vec2::new(res.x, res.z);
            self.enemies[ei] = e;
        }
        // contact damage
        let mut hit_points = 0u32;
        for e in &mut self.enemies {
            let to = e.pos - self.player;
            let dist = to.length();
            if dist < 0.55 + PLAYER_R + 0.08 && e.hit_cd <= 0.0 {
                e.hit_cd = 0.85;
                let dir = if dist > 1e-4 { to / dist } else { Vec2::X };
                e.pos += dir * 0.95;
                if self.invuln <= 0.0 && self.dash_t <= 0.0 {
                    hit_points += 1;
                }
            }
        }
        if hit_points > 0 {
            self.hp -= 14.0 * hit_points as f32;
            self.invuln = 0.45;
            let p = Vec3::new(self.player.x, 1.0, self.player.y);
            self.spawn_sparks(p, [1.0, 0.3, 0.25], 10);
            self.flashes.push(Flash {
                pos: p,
                life: 0.35,
                max_life: 0.35,
                color: [1.0, 0.25, 0.2],
                radius: 5.0,
                intensity: 1.9,
            });
            if self.hp <= 0.0 {
                self.hp = 0.0;
                self.mode = Mode::GameOver;
                self.over_t = 0.0;
                self.spawn_explosion(p, [0.2, 0.85, 1.0]);
            }
        }

        // ---- waves ---------------------------------------------------------
        self.banner_t = (self.banner_t - dt).max(0.0);
        if self.mode == Mode::Playing {
            if self.enemies.is_empty() && self.spawn_left == 0 {
                self.wave_delay -= dt;
                if self.wave_delay <= 0.0 {
                    self.start_wave();
                }
            }
            if self.spawn_left > 0 {
                self.spawn_t -= dt;
                if self.spawn_t <= 0.0 && self.enemies.len() < MAX_ENEMIES {
                    self.spawn_enemy_at_edge();
                    self.spawn_left -= 1;
                    self.spawn_t = (0.42 - self.wave as f32 * 0.015).max(0.16);
                    if self.spawn_left == 0 {
                        self.wave_delay = 1.5;
                    }
                }
            }
            self.update_fx(dt);
        }
    }

    /// Camera, dynamic draws, lights and HUD for the current state.
    fn build_frame(&self) -> RenderRequest {
        let (vw, vh) = self.viewport;
        let (wf, hf) = (vw as f32, vh as f32);
        let s = (vh as f32 / 720.0).max(0.5);
        let cx = wf * 0.5;

        // ---- camera ----------------------------------------------------------
        let camera = if self.mode == Mode::Title {
            let a = self.title_time * 0.16;
            Camera::new(
                Vec3::new(a.sin() * 16.5, 15.0, a.cos() * 16.5),
                Vec3::new(0.0, 0.8, 0.0),
            )
            .with_fov(48.0)
            .with_range(0.5, 300.0)
        } else {
            let focus = Vec3::new(self.player.x, 0.0, self.player.y);
            Camera::new(
                focus + Vec3::new(0.0, 23.0, 12.0),
                focus + Vec3::new(0.0, 0.6, 0.8),
            )
            .with_fov(50.0)
            .with_range(0.5, 300.0)
        };

        let mut settings = SceneSettings::night();
        settings.sun_intensity = 0.32;
        settings.ambient_sky = [0.10, 0.12, 0.24];
        settings.ambient_ground = [0.05, 0.05, 0.09];
        settings.fog_density = 0.0042;
        settings.exposure = 1.22;
        settings.ambient_intensity = 0.62;

        // ---- dynamic draws ---------------------------------------------------
        let mut draws: Vec<DrawCall> = Vec::new();

        // player crystal (mesh nose points +X; rotate +X onto the aim vector)
        let bob = (self.time * 3.4).sin() * 0.07;
        let blink = if self.invuln > 0.0 && (self.time * 20.0).sin() > 0.25 {
            0.5
        } else {
            1.0
        };
        let stretch = if self.dash_t > 0.0 { 1.4 } else { 1.0 };
        let player_tr = Mat4::from_translation(Vec3::new(self.player.x, 0.02 + bob, self.player.y))
            * Mat4::from_rotation_y(-self.aim)
            * Mat4::from_scale(Vec3::new(
                stretch,
                2.0 / stretch.sqrt(),
                1.0 / stretch.sqrt(),
            ));
        draws.push(
            DrawCall::new("player_mesh", "m_player", player_tr)
                .tint([0.35 * blink, 0.95 * blink, 1.0])
                .emissive([0.04 * blink, 0.5 * blink, 0.68 * blink])
                .no_shadow(),
        );
        if self.dash_t > 0.0 {
            for k in 1..6 {
                let back = Vec3::new(
                    self.player.x - self.dash_dir.x * (k as f32 * 0.38),
                    0.5,
                    self.player.y - self.dash_dir.y * (k as f32 * 0.38),
                );
                let sc = 1.0 - k as f32 * 0.11;
                draws.push(
                    DrawCall::new(
                        "particle_mesh",
                        "m_particle",
                        Mat4::from_translation(back) * Mat4::from_scale(Vec3::splat(sc)),
                    )
                    .tint([0.2, 0.85, 1.0])
                    .emissive([0.1, 0.5, 0.7])
                    .alpha(0.3 * (1.0 - k as f32 / 6.0)),
                );
            }
        }

        // enemies
        for e in &self.enemies {
            let fl = (e.flash / 0.14).clamp(0.0, 1.0);
            let base = [1.0, 0.2, 0.1];
            let white = [1.0, 0.96, 0.9];
            let tint = [
                base[0] + (white[0] - base[0]) * fl,
                base[1] + (white[1] - base[1]) * fl,
                base[2] + (white[2] - base[2]) * fl,
            ];
            let hover = ((self.time * 2.6 + e.bob).sin() * 0.5 + 0.5) * 0.14;
            let sc = 1.0 + fl * 0.28;
            let tr = Mat4::from_translation(Vec3::new(e.pos.x, 0.28 + hover, e.pos.y))
                * Mat4::from_rotation_y(e.spin)
                * Mat4::from_scale(Vec3::splat(sc));
            draws.push(
                DrawCall::new("enemy_mesh", "m_enemy", tr)
                    .tint(tint)
                    .emissive([0.62 * tint[0], 0.16 * tint[1], 0.07 * tint[2]])
                    .no_shadow(),
            );
        }

        // bolts
        for b in &self.bolts {
            let tr = Mat4::from_translation(Vec3::new(b.pos.x, 0.78, b.pos.y))
                * Mat4::from_rotation_y(self.time * 11.0)
                * Mat4::from_scale(Vec3::new(1.5, 1.0, 1.0));
            draws.push(
                DrawCall::new("bolt_mesh", "m_bolt", tr)
                    .tint([1.0, 0.92, 0.6])
                    .emissive([0.9, 0.68, 0.22])
                    .no_shadow(),
            );
        }

        // particles (alpha blended, fading with life)
        for p in &self.particles {
            let frac = (p.life / p.max_life).clamp(0.0, 1.0);
            let sc = 0.2 * p.size * (0.4 + 0.6 * frac);
            let tr = Mat4::from_translation(p.pos)
                * Mat4::from_rotation_y(self.time * 5.0 + p.pos.x)
                * Mat4::from_scale(Vec3::splat(sc));
            draws.push(
                DrawCall::new("particle_mesh", "m_particle", tr)
                    .tint(p.color)
                    .emissive([p.color[0] * 0.8, p.color[1] * 0.8, p.color[2] * 0.8])
                    .alpha(frac),
            );
        }

        // ---- dynamic point lights -------------------------------------------
        let mut lights: Vec<PointLight> = Vec::new();
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            lights.push(PointLight::new(
                [sx * 20.6, 3.4, sz * 20.6],
                [1.0, 0.55, 0.3],
                13.5,
                0.75,
            ));
        }
        let pulse = 1.0 + (self.time * 4.0).sin() * 0.12;
        lights.push(PointLight::new(
            [self.player.x, 1.9, self.player.y],
            [0.25, 0.85, 1.0],
            11.5,
            2.1 * pulse * blink,
        ));
        for b in self.bolts.iter().take(5) {
            lights.push(PointLight::new(
                [b.pos.x, 0.9, b.pos.y],
                [1.0, 0.78, 0.4],
                6.0,
                1.9,
            ));
        }
        for f in self.flashes.iter().take(6) {
            let k = (f.life / f.max_life).clamp(0.0, 1.0);
            lights.push(PointLight::new(
                [f.pos.x, f.pos.y + 0.5, f.pos.z],
                f.color,
                f.radius,
                f.intensity * k * k,
            ));
        }
        lights.truncate(MAX_POINT_LIGHTS);

        // ---- HUD -------------------------------------------------------------
        let mut hud = HudBatch::new(wf, hf);
        hud.add_image(1, 64, 64, self.glow.clone());

        match self.mode {
            Mode::Title => {
                let pulse = 0.36 + 0.08 * (self.title_time * 3.0).sin();
                hud.sprite(
                    1,
                    cx,
                    hf * 0.33,
                    780.0 * s,
                    300.0 * s,
                    0.0,
                    [0.0, 0.0, 1.0, 1.0],
                    [0.15, 0.75, 1.0, pulse],
                );
                hud.text_centered_shadow(cx, hf * 0.22, "NEON ARENA", 7.0 * s, [0.86, 0.98, 1.0, 1.0]);
                hud.text_centered(
                    cx,
                    hf * 0.22 + 58.0 * s,
                    "A YANTRA ENGINE STARTER",
                    1.9 * s,
                    [0.35, 0.9, 1.0, 0.95],
                );
                let pw = 520.0 * s;
                let ph = 178.0 * s;
                let px = cx - pw * 0.5;
                let py = hf * 0.49;
                hud.rect(px, py, pw, ph, [0.02, 0.04, 0.09, 0.72]);
                hud.rect_outline(px, py, pw, ph, 2.0 * s, [0.2, 0.8, 1.0, 0.55]);
                let rows = [
                    ("WASD / ARROWS", "MOVE"),
                    ("SPACE", "DASH"),
                    ("AUTOMATIC", "FIRE AT NEAREST ENEMY"),
                    ("ESC", "PAUSE OR QUIT"),
                ];
                for (i, (k, v)) in rows.iter().enumerate() {
                    let y = py + (20.0 + i as f32 * 36.0) * s;
                    hud.text(px + 26.0 * s, y, k, 1.7 * s, [0.95, 0.82, 0.35, 1.0]);
                    hud.text(px + 236.0 * s, y, v, 1.7 * s, [0.78, 0.9, 1.0, 0.95]);
                }
                let blink = if (self.title_time * 2.4).sin() > -0.35 { 1.0 } else { 0.25 };
                hud.text_centered_shadow(
                    cx,
                    hf * 0.78,
                    "PRESS ENTER TO START",
                    2.4 * s,
                    [0.4, 0.95, 1.0, blink],
                );
                hud.text_centered(
                    cx,
                    hf - 30.0 * s,
                    "survive the waves - auto-fire kills the nearest enemy",
                    1.2 * s,
                    [0.55, 0.65, 0.8, 0.8],
                );
            }
            Mode::Playing | Mode::Paused => {
                // score panel
                hud.rect(24.0 * s, 22.0 * s, 318.0 * s, 92.0 * s, [0.02, 0.04, 0.09, 0.66]);
                hud.rect_outline(24.0 * s, 22.0 * s, 318.0 * s, 92.0 * s, 2.0 * s, [0.2, 0.8, 1.0, 0.5]);
                hud.text_shadow(
                    40.0 * s,
                    34.0 * s,
                    &format!("SCORE {:06}", self.score),
                    3.0 * s,
                    [0.92, 0.98, 1.0, 1.0],
                );
                hud.text(
                    40.0 * s,
                    72.0 * s,
                    &format!("WAVE {}   KILLS {}   HOSTILES {}", self.wave, self.kills, self.enemies.len()),
                    1.5 * s,
                    [0.45, 0.9, 1.0, 0.95],
                );
                // hull + dash bars (top-right)
                let bw = 250.0 * s;
                let bx = wf - bw - 36.0 * s;
                let frac = (self.hp / 100.0).clamp(0.0, 1.0);
                let col = if frac > 0.5 {
                    [0.3, 0.95, 0.55, 1.0]
                } else if frac > 0.25 {
                    [1.0, 0.75, 0.2, 1.0]
                } else {
                    [1.0, 0.3, 0.3, 1.0]
                };
                hud.text_shadow(bx, 28.0 * s, &format!("HULL {:03}", self.hp.ceil() as u32), 1.8 * s, [0.9, 0.96, 1.0, 1.0]);
                hud.bar(bx, 56.0 * s, bw, 16.0 * s, frac, [0.02, 0.03, 0.06, 0.75], col, [0.35, 0.5, 0.65, 0.85]);
                let dash_frac = (1.0 - self.dash_cd / 1.1).clamp(0.0, 1.0);
                hud.text(bx, 84.0 * s, "DASH", 1.3 * s, [0.6, 0.85, 1.0, 0.9]);
                hud.bar(bx + 56.0 * s, 88.0 * s, bw - 56.0 * s, 9.0 * s, dash_frac, [0.02, 0.03, 0.06, 0.75], [0.3, 0.85, 1.0, 1.0], [0.3, 0.42, 0.55, 0.7]);

                // wave banner
                if self.banner_t > 0.0 && self.mode == Mode::Playing {
                    let a = (self.banner_t.min(1.0)) * (self.banner_t.min(1.0));
                    hud.sprite(1, cx, hf * 0.24, 520.0 * s, 160.0 * s, 0.0, [0.0, 0.0, 1.0, 1.0], [1.0, 0.5, 0.2, 0.25 * a]);
                    hud.text_centered_shadow(cx, hf * 0.19, &format!("WAVE {}", self.wave), 5.2 * s, [1.0, 0.86, 0.35, a]);
                }
                if self.dash_cd <= 0.0 && self.mode == Mode::Playing {
                    hud.text_centered(cx, hf - 62.0 * s, "SPACE: DASH READY", 1.3 * s, [0.35, 0.85, 1.0, 0.55 + 0.35 * (self.time * 6.0).sin().abs()]);
                }
                hud.text_centered(cx, hf - 32.0 * s, "WASD / ARROWS move   SPACE dash   ESC pause", 1.25 * s, [0.6, 0.7, 0.82, 0.8]);

                if self.mode == Mode::Paused {
                    hud.rect(0.0, 0.0, wf, hf, [0.0, 0.01, 0.03, 0.62]);
                    hud.sprite(1, cx, hf * 0.4, 620.0 * s, 220.0 * s, 0.0, [0.0, 0.0, 1.0, 1.0], [0.15, 0.7, 1.0, 0.3]);
                    hud.text_centered_shadow(cx, hf * 0.36, "PAUSED", 5.4 * s, [0.9, 0.98, 1.0, 1.0]);
                    hud.text_centered(cx, hf * 0.55, "ESC or ENTER to resume", 1.9 * s, [0.5, 0.9, 1.0, 0.95]);
                }
            }
            Mode::GameOver => {
                hud.rect(0.0, 0.0, wf, hf, [0.02, 0.0, 0.0, 0.66]);
                hud.sprite(1, cx, hf * 0.36, 820.0 * s, 320.0 * s, 0.0, [0.0, 0.0, 1.0, 1.0], [1.0, 0.25, 0.2, 0.32]);
                hud.text_centered_shadow(cx, hf * 0.27, "GAME OVER", 6.2 * s, [1.0, 0.38, 0.32, 1.0]);
                hud.text_centered(
                    cx,
                    hf * 0.47,
                    &format!("SCORE {:06}   |   WAVE {}   |   KILLS {}", self.score, self.wave, self.kills),
                    2.3 * s,
                    [0.95, 0.96, 1.0, 1.0],
                );
                let blink = if (self.over_t * 2.6).sin() > -0.4 { 1.0 } else { 0.3 };
                hud.text_centered_shadow(cx, hf * 0.6, "ENTER: RETRY     ESC: TITLE", 2.0 * s, [0.45, 0.9, 1.0, blink]);
            }
        }

        RenderRequest {
            camera,
            viewport: (vw, vh),
            draws,
            hud,
            shadow_focus: Vec3::new(self.player.x, 0.0, self.player.y),
            settings: Some(settings),
            time: self.time,
            no_dynamic_shadows: false,
            lights,
        }
    }
}

impl Simulation for Arena {
    fn on_resize(&mut self, width: u32, height: u32) {
        self.viewport = (width, height);
    }

    fn step(&mut self, dt: f32, time: f32, input: &InputState, events: &[ScriptEvent]) -> RenderRequest {
        self.time = time;
        for ev in events {
            match ev.name.as_str() {
                "start" => {
                    if self.mode == Mode::Title || self.mode == Mode::GameOver {
                        self.restart();
                    }
                }
                "spawn_enemy" => {
                    let x = ev.data.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    let z = ev.data.get("z").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                    let hp = ev.data.get("hp").and_then(|v| v.as_f64()).unwrap_or(100.0) as f32;
                    if self.mode == Mode::Playing {
                        self.spawn_enemy(Vec2::new(x, z), hp);
                    }
                }
                _ => {}
            }
        }
        match self.mode {
            Mode::Title => {
                self.title_time += dt;
                if input.any_pressed(&["Enter", "Space", "NumpadEnter"]) {
                    self.restart();
                } else if input.pressed("Escape") {
                    self.wants_quit = true;
                }
            }
            Mode::Playing => {
                if input.pressed("Escape") {
                    self.mode = Mode::Paused;
                } else {
                    self.step_playing(dt, input);
                }
            }
            Mode::Paused => {
                if input.any_pressed(&["Escape", "Enter"]) {
                    self.mode = Mode::Playing;
                }
            }
            Mode::GameOver => {
                self.over_t += dt;
                self.update_fx(dt);
                if input.any_pressed(&["Enter", "Space"]) {
                    self.restart();
                } else if input.pressed("Escape") {
                    self.mode = Mode::Title;
                }
            }
        }
        self.build_frame()
    }

    fn telemetry(&self) -> serde_json::Value {
        serde_json::json!({
            "mode": self.mode.as_str(),
            "score": self.score,
            "wave": self.wave,
            "kills": self.kills,
            "hp": self.hp,
            "enemies": self.enemies.len(),
            "bolts": self.bolts.len(),
            "particles": self.particles.len(),
            "shots": self.shots,
            "fx_spawned": self.fx_spawned,
            "player": [self.player.x, self.player.y],
            "time": self.time,
        })
    }

    fn is_finished(&self) -> bool {
        self.wants_quit
    }
}

/// Build the static arena: floor, neon grid, walls, pillars, beacons, and the
/// meshes reused by dynamic draws.
fn build_scene() -> Scene {
    let mut scene = Scene::new("neon_arena");

    // --- materials -----------------------------------------------------------
    let mut floor = Material::color([0.075, 0.095, 0.155]);
    floor.roughness = 0.72;
    floor.metallic = 0.12;
    scene.add_material("floor", floor);

    let mut wall = Material::color([0.09, 0.115, 0.19]);
    wall.roughness = 0.55;
    wall.metallic = 0.25;
    scene.add_material("wall", wall);

    let mut pillar = Material::color([0.32, 0.4, 0.62]);
    pillar.roughness = 0.42;
    pillar.metallic = 0.35;
    scene.add_material("pillar", pillar);

    scene.add_material(
        "grid",
        Material::color([0.05, 0.35, 0.5])
            .unlit()
            .emissive([0.04, 0.5, 0.85]),
    );
    // Dynamic meshes carry a white unlit base; DrawCall::tint picks the colour
    // and DrawCall::emissive adds the neon glow.
    scene.add_material("m_player", Material::color([1.0, 1.0, 1.0]).unlit().emissive([0.06, 0.55, 0.72]));
    scene.add_material("m_enemy", Material::color([1.0, 1.0, 1.0]).unlit().emissive([0.6, 0.14, 0.06]));
    scene.add_material("m_bolt", Material::color([1.0, 1.0, 1.0]).unlit().emissive([0.95, 0.72, 0.25]));
    scene.add_material("m_particle", Material::color([1.0, 1.0, 1.0]).unlit());

    // --- meshes ---------------------------------------------------------------
    let white = [1.0f32, 1.0, 1.0];

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, -0.25, 0.0), Vec3::new(96.0, 0.5, 96.0));
    scene.add_mesh("floor_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 0.02, 0.0), Vec3::new(43.2, 0.045, 0.07));
    scene.add_mesh("grid_x", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 0.02, 0.0), Vec3::new(0.07, 0.045, 43.2));
    scene.add_mesh("grid_z", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 0.85, 0.0), Vec3::new(44.8, 1.7, 0.8));
    scene.add_mesh("wall_x", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 0.85, 0.0), Vec3::new(0.8, 1.7, 43.2));
    scene.add_mesh("wall_z", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 1.3, 0.0), Vec3::new(1.5, 2.6, 1.5))
        .add_box(Vec3::new(0.0, 2.68, 0.0), Vec3::new(1.86, 0.22, 1.86))
        .add_box(Vec3::new(0.0, 0.14, 0.0), Vec3::new(1.86, 0.28, 1.86));
    scene.add_mesh("pillar_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 2.86, 0.0), Vec3::new(1.5, 0.12, 1.5));
    scene.add_mesh("strip_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_cylinder(Vec3::new(0.0, 0.0, 0.0), 3.5, 3.3, 0.07, 24, true);
    scene.add_mesh("pad_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    for (c, sx, sz) in [(3.3f32, 6.7f32, 0.14f32), (-3.3, 6.7, 0.14), (3.3, 0.14, 6.7), (-3.3, 0.14, 6.7)] {
        if sx > sz {
            mb.color(white).add_box(Vec3::new(0.0, 0.075, c), Vec3::new(sx, 0.05, sz));
        } else {
            mb.color(white).add_box(Vec3::new(c, 0.075, 0.0), Vec3::new(sx, 0.05, sz));
        }
    }
    scene.add_mesh("ring_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white).add_sphere(Vec3::ZERO, 0.4, 10, 6);
    scene.add_mesh("beacon_mesh", mb.build());

    // dynamic meshes
    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_cylinder(Vec3::new(0.0, 0.0, 0.0), 0.72, 0.64, 0.14, 8, false)
        .add_cylinder(Vec3::new(0.0, 0.14, 0.0), 0.52, 0.04, 1.45, 6, false)
        .add_box(Vec3::new(0.5, 0.62, 0.0), Vec3::new(0.42, 0.2, 0.2));
    scene.add_mesh("player_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.95, 0.55, 0.95))
        .add_box(Vec3::new(0.0, 0.42, 0.0), Vec3::new(0.62, 0.32, 0.62))
        .add_box(Vec3::new(0.0, 0.75, 0.0), Vec3::new(0.26, 0.36, 0.26));
    scene.add_mesh("enemy_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white).add_sphere(Vec3::ZERO, 0.24, 8, 5);
    scene.add_mesh("bolt_mesh", mb.build());

    let mut mb = MeshBuilder::new();
    mb.color(white)
        .add_box(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0));
    scene.add_mesh("particle_mesh", mb.build());

    // --- static entities --------------------------------------------------------
    scene.add_entity(Entity::new("floor", "floor_mesh", "floor"));
    scene.add_entity(Entity::new("center_pad", "pad_mesh", "wall"));
    scene.add_entity(Entity::new("center_ring", "ring_mesh", "grid"));
    for i in -7..=7 {
        let c = i as f32 * 3.0;
        scene.add_entity(Entity::new(format!("grid_x_{i}"), "grid_x", "grid").at(0.0, 0.0, c));
        scene.add_entity(Entity::new(format!("grid_z_{i}"), "grid_z", "grid").at(c, 0.0, 0.0));
    }
    scene.add_entity(
        Entity::new("wall_north", "wall_x", "wall")
            .at(0.0, 0.0, -22.4)
            .collider(Collider::new([0.0, 0.85, 0.0], [22.4, 0.85, 0.4])),
    );
    scene.add_entity(
        Entity::new("wall_south", "wall_x", "wall")
            .at(0.0, 0.0, 22.4)
            .collider(Collider::new([0.0, 0.85, 0.0], [22.4, 0.85, 0.4])),
    );
    scene.add_entity(
        Entity::new("wall_west", "wall_z", "wall")
            .at(-22.4, 0.0, 0.0)
            .collider(Collider::new([0.0, 0.85, 0.0], [0.4, 0.85, 21.6])),
    );
    scene.add_entity(
        Entity::new("wall_east", "wall_z", "wall")
            .at(22.4, 0.0, 0.0)
            .collider(Collider::new([0.0, 0.85, 0.0], [0.4, 0.85, 21.6])),
    );
    for (i, (px, pz)) in [(-11.0f32, -11.0f32), (11.0, -11.0), (-11.0, 11.0), (11.0, 11.0)]
        .iter()
        .enumerate()
    {
        scene.add_entity(
            Entity::new(format!("pillar_{i}"), "pillar_mesh", "pillar")
                .at(*px, 0.0, *pz)
                .collider(Collider::new([0.0, 1.3, 0.0], [0.78, 1.3, 0.78])),
        );
        scene.add_entity(Entity::new(format!("pillar_strip_{i}"), "strip_mesh", "grid").at(*px, 0.0, *pz));
    }
    for (i, (bx, bz)) in [(-21.6f32, -21.6f32), (21.6, -21.6), (-21.6, 21.6), (21.6, 21.6)]
        .iter()
        .enumerate()
    {
        scene.add_entity(Entity::new(format!("beacon_{i}"), "beacon_mesh", "m_bolt").at(*bx, 3.3, *bz));
    }

    scene
}

fn print_help() {
    println!("Neon Arena - Yantra engine starter");
    println!("usage: neon-arena [--width W] [--height H] [--seed N] [--script FILE --out DIR]");
    println!("  (no --script)  play in a window");
    println!("  --script FILE  run a headless scripted playtest, write screenshots + report.json to --out");
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut script: Option<PathBuf> = None;
    let mut out = PathBuf::from("out");
    let mut width = 1280u32;
    let mut height = 720u32;
    let mut seed = 7u64;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--script" => {
                i += 1;
                script = args.get(i).map(PathBuf::from);
            }
            "--out" => {
                i += 1;
                out = args.get(i).map(PathBuf::from).unwrap_or(out);
            }
            "--width" => {
                i += 1;
                width = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(width);
            }
            "--height" => {
                i += 1;
                height = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(height);
            }
            "--seed" => {
                i += 1;
                seed = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(seed);
            }
            "--help" | "-h" => {
                print_help();
                return Ok(());
            }
            other => {
                eprintln!("unknown argument: {other}");
                print_help();
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let scene = build_scene();
    let world = CollisionWorld::from_scene(&scene);
    let mut game = Arena::new(world, seed);

    if let Some(script_path) = script {
        let sc = Script::load(&script_path)?;
        let mut renderer = Renderer::new_headless()?;
        renderer.load_scene(&scene, Path::new("."))?;
        let report = run_headless(&mut game, &mut renderer, &sc, &out)?;
        println!(
            "Neon Arena | {} | {} frames ({:.2}s @ {} fps) | {} shots",
            script_path.display(),
            report.frames,
            report.duration,
            report.fps,
            report.shots.len()
        );
        println!("{}", report.checks_summary());
        print!("{}", format_checks(&report.checks));
        println!("report: {}", out.join("report.json").display());
        if !report.passed() {
            std::process::exit(2);
        }
    } else {
        let config = WindowConfig::new(
            "Neon Arena - Yantra starter (WASD/Arrows move, Space dash)",
            width,
            height,
        )
        .with_cursor_grab(false);
        run_windowed(Box::new(game), &scene, PathBuf::from("."), config)?;
    }
    Ok(())
}
