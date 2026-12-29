# Scripted playtests

A playtest is a JSON file executed by `yantra::script::run_headless` at a fixed
timestep. It drives the same `Simulation` as the window and writes PNG shots,
`report.json` and assertion results.

```json
{
  "fps": 30,
  "duration": 10.0,
  "width": 1280,
  "height": 720,
  "inputs": [
    {"from": 0.10, "to": 0.18, "keys": ["Enter"]},
    {"from": 1.0, "to": 2.5, "keys": ["W", "Shift"]},
    {"from": 2.0, "to": 2.1, "keys": ["Space"]},
    {"from": 3.0, "to": 3.8, "keys": ["D"], "mouse_dx": 12.0, "mouse_left": true}
  ],
  "events": [
    {"time": 4.0, "name": "teleport", "data": {"x": 12, "z": -40}}
  ],
  "shots": [
    {"time": 0.5, "path": "01_title.png"},
    {"time": 5.0, "path": "02_gameplay.png"}
  ],
  "expect": [
    {"time": 0.4, "path": "mode", "equals": "title"},
    {"time": 1.0, "path": "mode", "equals": "playing"},
    {"time": 8.0, "path": "score", "gte": 300},
    {"time": 8.0, "path": "hp", "gte": 1},
    {"time": 8.0, "path": "mission.phase", "equals": "passed"},
    {"time": 8.0, "path": "inventory", "contains": "key"},
    {"time": 8.0, "path": "checkpoint", "exists": true}
  ]
}
```

## Fields
- `fps` (default 30), `duration` (seconds), `width`, `height` (shot size and
  the viewport passed to `on_resize`).
- `inputs`: while `from <= t < to` all `keys` are held. `mouse_dx`/`mouse_dy`
  are added per frame; `mouse_left`/`mouse_right` hold buttons. A short span
  (`to = from + 0.05`) produces a clean `pressed` edge.
- `events`: delivered to `Simulation::step` once when the clock crosses `time`;
  `data` is arbitrary JSON for your game to interpret.
- `shots`: PNG rendered at the first frame with `t >= time`, path relative to
  the output folder.
- `expect`: assertions evaluated on `sim.telemetry()` at the frame where the
  clock reaches `time`. `path` is a dotted path (`a.b.0.c`). Conditions:
  `equals` (numbers compared with 1e-6 tolerance), `gte`, `lte`, `contains`
  (substring or array element), `exists`. All given conditions must hold. An
  expectation with no condition checks that the path exists. Expectations with
  a time after the run end are checked against the final telemetry.

## Results
`run_headless` returns `HeadlessReport { frames, duration, fps, viewport,
shots, telemetry, checks }`:
- `report.passed()` — all checks passed.
- `report.checks_summary()` — e.g. `"7/8 checks passed, 1 failed"`.
- `yantra::script::format_checks(&report.checks)` — one line per check:
  `  [FAIL] t=8.90 score >= 300 (actual: 200)`.
- `out_dir/report.json` holds the full report.

Make the game binary exit with code 2 when `!report.passed()` so CI and agents
notice failures without parsing output.

## Tips
- Test menu transitions first (`mode title -> playing`), then the core loop,
  then failure states (game over, restart) with `events` that force the
  situation (spawn enemies next to the player, teleport, set hp).
- Assert on numbers rather than screenshots; use screenshots to *see* the
  result and judge visuals.
- Keep runs short (5–15 s) so the loop stays fast.
