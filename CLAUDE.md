# CLAUDE.md — Optic Sim

Guidance for agents working on this repository. The README is the user-facing manual (features,
physics table, validation list, limitations, performance numbers); read it too. This file covers how
the code is organised, the conventions that are easy to break, how to verify changes, and where
the project is heading.

## What this is

A physically accurate simulator for optical beamlines (lasers and classical light sources) on an
interactive optical table. It is used in a research lab that runs pulsed Nd:YAG systems and
mostly Thorlabs parts. Air ionisation in Keplerian expanders was one of the original motivations.

**Priority order: physical accuracy > honest warnings > speed > convenience.**
- Prefer validated, cited physics. Data from a paper or datasheet gets a citation in the code
  comment; see `material.rs`, where BBO n₂ cites DeSalvo et al. 1996.
- When a model is approximate, say so in the README limitations and warn at run time. Never return
  a silently wrong number.
- Every new physics feature gets a test against an analytic or hand-calculated value with a stated
  tolerance.
- Do not invent material constants. If no source can be found, leave the value unset and document
  it (example: KDP has no n₂).

## Layout

```
engine/     Rust library: all physics (no I/O). rayon for parallelism.
  src/scene.rs     Serde scene schema: Scene, Settings, ElementKind (all element types), coatings…
  src/build.rs     Scene → World: surfaces, media, meshes, detectors, dumps, tubes, sources
  src/geometry.rs  Surface shapes (conic/asphere/Q-bfs/cylinder), bounds, intersection
  src/trace.rs     Non-sequential polarisation ray tracer, accumulators (Acc), split / MC modes,
                   Russian roulette, gratings (incl. Bessel recurrence)
  src/biref.rs     Uniaxial interfaces: o/e splitting, walk-off
  src/source.rs    Ray emission (Wigner sampling for Gaussian/M² beams, extended sources)
  src/gaussian.rs  Second-moment beam caustics through the real geometry; breakdown check
  src/wave.rs      Physical optics: path enumeration, FFT propagation, coherence, detector maps
  src/convert.rs   χ² frequency conversion in crystals (drives nlo.rs, emits generated sources)
  src/nlo.rs       Uniaxial k-surfaces, phase matching, d_eff, split-step coupled-amplitude solver
  src/thinfilm.rs  Transfer-matrix coatings;  material.rs: dispersion, catalogue, thermal data
  src/safety.rs    LIDT, B-integral, thermal lensing;  thermal.rs: beam-dump heating
  src/ghost.rs     Ghost-focus / bulk-damage analysis over all beam paths above a cutoff
  src/tabcoat.rs   Measured (tabulated) coatings: angle interpolation, blue shift, n_eff fit
  src/tube.rs      Beam tubes: centreline frames, watertight wall mesh, exact wall coordinates
  src/mesh.rs      Triangle mesh + BVH (imported STEP mounts, tube walls) — perfect absorbers
  src/bvh.rs       BVH over element bounding spheres, used by World::nearest (trace.rs)
  src/paraxial.rs  Paraxial focal lengths / focal points per element (shown on the table)
  src/design.rs    Optimisation (bounded Nelder–Mead) and tolerancing (sensitivity + Monte Carlo)
  src/import.rs    Zemax .zmx parsing, glass aliases, transmission-curve → material
  src/results.rs   simulate()/simulate_cancellable(): orchestrates phases, builds SimResult
  tests/           Validation suites (physics, wave, nlo, conversion, safety, design, parts,
                   tube, performance, ghost, coating, literature, robustness).
                   tests/common/mod.rs loads Zemax fixtures.
  examples/bench.rs  Phase-timed benchmark of a scene JSON
  examples/dump_result.rs  Full result JSON without timings, for before/after comparisons
server/src/main.rs   axum: JSON API on :8787 (PORT env), serves ui/dist (UI_DIR env)
server/src/coatings.rs  Thorlabs coating library: manifest + URLs, .xlsx reader, download
ui/src/              React 18 + TypeScript + three.js (Vite)
  App.tsx          Shell: scene state, undo/redo, keys, run/auto-run, export menu, coating download,
                   light/dark theme (CSS variables in styles.css; canvas palettes in TableView)
  SettingsDialog.tsx  Settings pop-up (every setting explained)
  TableView.tsx    2D top-view canvas: pan/zoom/drag/rotate, snap onto beams, rays, caustics,
                   annotation layer (focal points, waists, powers, safety) with collision-aware
                   labels, hover card, measuring tool; ViewPrefs (View ▾ menu)
  View3D.tsx       three.js view (lathed/extruded outlines, aperture plates, tube meshes)
  Inspector.tsx    Per-element editors + physics helpers (lens, waveplate, phase matching, tube)
  Results.tsx      Tabs: power budget, detectors, caustic, wave, thermal, safety, conversion, log
  Design.tsx       Optimise / tolerance panel;  exports.ts: CSV/JSON/PNG/HTML report
  geom.ts          Element outlines, local↔world transforms, tube geometry (mirrors engine)
  types.ts         TS mirror of the engine's serde types
  presets.ts       Palette parts;  examples.ts: example scenes (incl. the stress-test table)
  ImportDialog.tsx / importers.ts   Thorlabs zip/.zmx/STEP/.xlsx import (STEP via occt-import-js)
thorlabs/          Local vendor downloads — gitignored, never commit (coatings/ = coating library)
engine/tests/data/*.zmx   Zemax fixtures — gitignored (README → Test fixtures has download links)
```

## Commands

```bash
cd ui && npm install && npm run build && cd ..     # build UI into ui/dist (needed by the server)
cargo run --release -p server                       # http://127.0.0.1:8787
cd ui && npm run dev                                # UI dev server :5173, proxies /api → :8787
cargo test --release -p engine                      # full validation suite (~10 s)
cargo test --release -p engine --test tube          # one suite
cd ui && npx tsc --noEmit -p .                      # UI type-check
cargo run --release -p engine --example bench -- scene.json [rays] [repeats] [threads]
```

- Always test in `--release`: the Monte Carlo tests are far too slow in debug builds.
- `.claude/launch.json` defines the `optic-sim` preview server (cargo run, port 8787). It serves
  `ui/dist`, so rebuild the UI after UI changes, and rebuild or restart the server after engine
  changes.
- `perf` cannot be used on the main dev machine (`perf_event_paranoid` = 4). Profile with
  `bench` phase timings and controlled experiments instead.
- Missing Zemax fixtures make `parts.rs` / `wave.rs` panic with download instructions. That is
  expected on a fresh clone.
- `cargo test --release -p server` parses every Thorlabs coating file present in
  `thorlabs/coatings/` (absent files are skipped).

## Conventions that are easy to get wrong

**Units and frames**
- Lengths are in mm. Scene wavelengths are in nm; inside the engine they are in µm (`ray.wl`).
- Powers are W and irradiance in results is mostly W/mm², with W/cm² for safety outputs.
- World frame: the table is X/Y with Z up.
- Each element has a local frame with **local z = the direction light should travel**,
  local x → world Y and y → world Z at zero rotation.
- Pose: `yaw`, `pitch`, `roll` in degrees. `Frame::from_pose` (math.rs) and `rotation()` (geom.ts)
  must stay identical.
- A mirror folding +X into +Y has `yaw = −45°`. In general, the fold yaw is
  `atan2(sin a − sin b, cos a − cos b)` (see `fold()` in examples.ts).

**JSON**
- JSON has no Infinity, so flat radii travel as ±1e30 (`toJson` / `fromJson` in api.ts). The
  engine treats |R| > 1e12 as a plane.

**Adding an element kind** touches all of these. Keep them in sync:
1. `scene.rs` `ElementKind` (serde `snake_case`, `#[serde(default)]` for optional fields, so that
   old saved scenes still load);
2. `build.rs` (surfaces, media, meshes, bounding radius);
3. any per-kind handling in `safety.rs` / `wave.rs`;
4. `types.ts`;
5. `geom.ts` (`outlineRaw`, `halfHeight`, `isRound`);
6. `View3D.tsx` if the lathe/extrude outline is not right in 3D;
7. `Inspector.tsx` editor (and the LIDT-editor exclusion list);
8. `presets.ts` (preset + `KIND_LABEL`);
9. a README entry and an engine test;
10. `validate_element` in build.rs (positive sizes, valid ranges).

**Physics and accounting rules**
- **Energy accounting must close.** `Accounting.unaccounted_w` should be ≈ 1e-13 W. Any new
  sink (absorber, conversion, roulette, …) needs its own bucket in `Acc`, in `Acc::merge`, in
  `results.rs` and in the UI budget.
- **Determinism.** A given seed reproduces the same rays, because RNG streams are per (source,
  chunk). The trace's rayon `fold`/`reduce` sums in a scheduling-dependent order, so results can
  differ at round-off level (≈1e-16 relative) between runs. The design optimiser relies on
  this near-determinism: don't introduce shared RNG state or thread-count-dependent sampling.
  Where it is cheap, fold parallel results in a fixed order (see nlo.rs `Job`).
- **Cancellation.** Long phases take `cancel: &(dyn Fn() -> bool + Sync)` and check it
  periodically. The server cancels a superseded `/api/simulate` through a per-client generation counter
  (browser tabs send an `x-client-id` header, see api.ts), so tabs don't cancel each other.
- **Meshes.** Meshes (imported mounts, tube walls) are perfect absorbers. Hits beyond
  `world.surfaces.len()` index into `world.meshes` (`World::mesh_of_hit`).
- **Warnings.** Warnings go into `SimResult.warnings` as plain sentences, with an emoji prefix
  per category (⚡ breakdown, ▣ tube wall, ∿ nonlinear, …).
- **Comments.** Write physics comments with the formula and its source. Leave out narration.

**Repository**
- Private GitHub repository `FunkyManTom/optic-sim`; the default branch is `main`.
- Commit or push only when asked.
- Never commit `thorlabs/`, `*.zmx` or other vendor data, which is gitignored.
- Treat lab and user details as private. Don't send them to external services.

**Decisions on defaults** (made with the user, Nov 2026; keep unless they change them): ghost
cutoff 10⁻⁴ (≤ 64 paths); bulk thresholds = intrinsic self-focusing-corrected values where
published, irradiance criterion 1–100 ns, nearest λ within 1.5×, ÷4 unless the source is marked
seeded; measured coatings: dielectric T = 1 − R, metal A = 1 − R, n_eff fit acceptance as in
tabcoat.rs, AOI warning 5° outside the measured range, paraxial limit 0.2 rad. Ask the user
before assuming any value that is not given (see the user's standing rule).

## Current state (end of Nov 2026)

**Features**
- Ray + wave hybrid simulation. Coatings (TMM).
- Gratings (scalar efficiency), waveplates and polarisers.
- Calcite displacers and BBO/KDP SHG/SFG/THG, including phase-match helpers.
- Beam dumps with a thermal model.
- Beam tubes with smooth bends and mitred elbows.
- Thorlabs/Zemax/STEP import.
- Air-breakdown warnings and safety checks (LIDT, B-integral, thermal lens).
- Ghost-focus analysis on all beam paths above a cutoff (air breakdown, bulk damage with
  published thresholds, surface LIDT), with aberration and aperture-clipping estimates.
- Measured Thorlabs coatings (server-side library, downloadable on request).
- Optimiser and tolerancing.
- Exports.
- Performance options: Russian roulette and a per-detector wave-optics switch.
- Table annotations for building: focal points (engine paraxial trace), waists, powers,
  hover card, snap onto beams, mirror fold helper, measuring tool, clickable warnings.
- About 90 engine tests (+1 server test), all passing, including literature rebuilds
  (Boyd–Kleinman, Airy, KDP/BBO/calcite/quartz handbook values, Fresnel rhomb) and fuzz-derived
  robustness tests. build.rs validates every element and the settings (validate_element,
  check_settings): extend it when adding an element kind.

**Benchmark.** The stress-test example (48 elements, 6 experiments) runs in about 17.7 s on a
Ryzen 7700X with its shipped settings. Its SHG line now converts; before that fix the run took
about 7 s. Numbers are in README → Performance.

## Future plans / open work (roughly by priority)

1. **Response format.** Compression is on (tower-http CompressionLayer: zstd/gzip, ≈ 9.7 → 2 MB
   for the stress table); the result JSON itself could still be slimmed (e.g. binary segments).
   The element BVH is done (bvh.rs; bit-identical results, see `examples/dump_result.rs`).
2. **Physics gaps** (README limitations):
   - RCWA / vector grating efficiencies;
   - biaxial crystals (LBO, KTP);
   - anisotropic Fresnel coefficients and e↔o conversion on reflection;
   - walk-off in wave-optics paths;
   - diffraction inside thick elements;
   - group-velocity mismatch for ≲ ps pulses, plus OPA/DFG;
   - B-integral along ghost paths; interference between ghost paths in the safety checks;
   - tube wall reflectance and heating;
   - surface scatter (BSDF) — the user did not originally request this.
3. **Data:** map Zemax `COAT` names to library coatings automatically; bulk absorption for
   glasses; measured thin-film dispersion instead of Cauchy fits; bulk damage thresholds for
   CaF₂ (ns), dense flints and calcite (none published that we found).
4. **UX for large tables:**
   - grouping or sub-assemblies (move or copy an experiment as a unit);
   - optional default of roulette ≈ 1e-4 for new scenes;
   - per-element stray-light attribution (which source hits which absorber).

When picking up any of these, discuss scope with the user first if it changes default results or
the scene format.
