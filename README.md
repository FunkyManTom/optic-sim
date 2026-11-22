# Optic Sim

Physically based simulation of optical beamlines for lasers and classical light sources, with an
interactive optical-table builder.

* **engine/** (Rust): the physics. Non-sequential, polarisation-resolved, spectral Monte Carlo ray
  tracer plus second-moment Gaussian-beam propagation, thin-film coatings, thermal model.
  Multithreaded with rayon.
* **server/** (Rust, axum): local JSON API around the engine; also serves the built UI.
* **ui/** (TypeScript, React, three.js): 2D table builder, 3D view, inspector, results.

## Running

```bash
cd ui && npm install && npm run build && cd ..
cargo run --release -p server        # → http://127.0.0.1:8787
```

For UI development, run the server as above and `cd ui && npm run dev` (http://localhost:5173,
which proxies `/api` to the server).

Physics validation suite:

```bash
cargo test --release -p engine
```

## Using the builder

* Add components from the left palette (click, or drag onto the table).
* Table: drag to move (12.5 mm snap; Shift = 1 mm), blue handle rotates (7.5° snap), wheel zooms,
  drag empty space to pan. Keys: `R`/`Shift+R` ±15° (`Alt` 1°), arrows nudge, `Del`, `Ctrl+D`,
  `Ctrl+Z`/`Ctrl+Y`, `F` zooms to fit (also done automatically when a scene is loaded).
* World frame: table X/Y, Z up, millimetres. Each element's dashed arrow is its local +z axis; light
  is expected to arrive travelling along it. Mirrors reflect light arriving that way, so a 90° fold of
  a beam travelling +X toward +Y is `yaw = −45°`.
* Results: **Power budget** (where every watt ends up), **Detectors** (irradiance map, centroid,
  ISO 11146 beam radii, spectrum, Stokes, ghost orders), **Beam caustic** (w(s), waists, Rayleigh
  ranges, beam size on each surface), **Thermal** (beam dumps).
* **Beam tubes (guards):** *Stops & detection → Beam tube*. A radially symmetric, perfectly
  absorbing pipe (inner diameter, wall) built from straight sections, smooth circular bends and
  mitred corners (bend radius 0). The path starts at the element position along its axis; a bend's
  *toward* angle is 0° = sideways (local +x), 90° = up. Light does not follow a bend: it strikes the
  wall. For a folded guard, use a mitred corner. The inspector shows each corner's world position
  and the fold-mirror yaw and pitch that turn the beam into the next leg. Safety → Beam tubes
  reports the power on each tube's wall, where along the tube it lands (arc length s from the
  entrance), the peak wall irradiance and a W/mm profile. Any wall strike also raises a warning.
* **Wave optics:** for laser sources every significant beam path that reaches a detector is
  propagated as a coherent field. The Detectors tab toggles between **Rays** (incoherent) and
  **Wave** (interference and diffraction). Settings → Wave optics sets the grid size, number of
  paths, wavelength samples (temporal coherence) and M² realisations (spatial coherence).
* **Ionisation warning:** set lasers to *Pulsed* (duration, repetition rate, shape). The peak
  intensity along the beam is checked against air-breakdown thresholds. The hot spot is marked
  on the table and the Beam caustic tab shows intensity vs. path length with the thresholds.
* **Import part…** (left panel): drop a Thorlabs document `.zip`, or individual `.zmx`,
  `.step/.stp` and `.xlsx/.csv` files:
  * Zemax prescription → exact optical surfaces: STANDARD, EVENASPH, ODDASPHE (e.g. axicons) and
    Q-type Qbfs aspheres (Forbes 2011 conic form). Physical surface size = mechanical semi-diameter
    (`MEMA`). Vendor glass names are mapped (e.g. `C79-80` → Corning 7980 fused silica). Unknown
    glasses must be mapped explicitly or supplied with a Zemax `.agf` glass catalogue, which can be
    dropped into the same dialog.
  * Thorlabs coatings (`THOR…`) are encrypted in Zemax's coating file and cannot be read; those
    surfaces import uncoated, and the dialog says so.
  * STEP model → tessellated (OpenCascade, WASM, loaded on demand) and registered to the
    prescription by matching lens bodies to glass elements. If the CAD file has no complete
    lens bodies, it is aligned to the housing's symmetry axis and centred on the lens stack; this
    is flagged so you can check it against the drawing. CAD solids crossing the optical axis are
    treated as lens bodies (display only); the remaining parts become perfectly absorbing
    obstructions.
  * Measured transmission of an uncoated sample → bulk internal transmittance τᵢ(λ), with
    both Fresnel surfaces removed: T = τ(1−R)²/(1−R²τ²). The result overrides that glass in the scene.
  * Spec-table images can't be read automatically; enter density/heat capacity/etc. in the dialog.
  Imported parts are kept under **My parts** (browser storage).
* While a simulation runs, **Run** turns into **■ Stop** with a timer. The server also stops any
  run longer than Settings → Time limit (default 60 s) and says what to reduce. A newer request
  (e.g. auto-run after an edit) cancels the previous one.
* **Design** (header) opens the optimiser and tolerancing panel. Select an element to add any of
  its numeric parameters as a variable (with bounds) or a tolerance (±δ, uniform or normal). Goals
  include power or spot radius or centroid on a detector, beam radius, divergence, waist size or
  waist distance after an element, absorbed fraction and conversion efficiency, each with
  `= / ≤ / ≥ / minimise / maximise`. **Apply optimum** writes the result back (undoable).
  Tolerancing reports one-at-a-time sensitivities, Monte-Carlo statistics and yield.
* **Export ▾**: setup JSON, a printable HTML report (setup, view image, budget, detectors, waists,
  safety, conversion, warnings), a PNG of the current view, all results as JSON, and CSVs of the
  power budget, the selected detector map (ray and wave), the beam caustics and the safety checks.
* **Safety:** give optics a datasheet LIDT (Inspector → Damage threshold). Results → Safety lists
  the damage checks, the B-integral and self-focusing, and thermal lensing.
* **Nonlinear & crystals** presets: calcite beam displacer, BBO/KDP SHG, BBO THG. The crystal
  inspector solves the phase-matching angle and the d_eff-optimal φ. Results → Conversion shows
  efficiency, ΔkL, walk-off, acceptance and the generated beam, which is traced on as a new source.
* Scenes save and load as JSON (`Save`/`Load`). Custom materials go in the scene's `materials`
  array, using the same schema as `engine/src/material.rs` (Sellmeier, Cauchy, tabulated n/k,
  internal transmittance, thermal data).

## Performance

**Stress test.** *Examples → Stress test: full optical table* is a 1.4 × 1.1 m table with 48
elements and six experiments:
* a Q-switched Nd:YAG line with an attenuator, Galilean expander, a guarded mitred periscope,
  SHG with dichroic separation, and a pick-off;
* a Michelson interferometer;
* an Hg prism spectrometer;
* a 405 nm grating line;
* white-light polarisation optics with a calcite displacer;
* a guarded HeNe alignment beam.

The command-line benchmark prints wall time per phase, the power balance and the warnings:

```
cargo run --release -p engine --example bench -- scene.json [rays] [repeats] [threads]
```

The stress scene's JSON is the example's export (Save).

Timings on a Ryzen 7 7700X (8 cores / 16 threads), 100 k rays per source:

| Settings | Total | Trace | Wave optics | Segments |
|---|---|---|---|---|
| All defaults (no roulette, wave optics on every detector) | 15.2 s | 8.0 s | 7.0 s | 106 M |
| As shipped in the example (roulette 10⁻⁴, wave optics on 2 detectors) | 6.6 s | 5.0 s | 1.2 s | 60 M |

All detector powers agree between the two rows within 0.9 %. Threads scale 9× from 1 to 16.

What makes a large table slow, and what to do about it:
* **Ghost branching (split mode).** Every partially reflecting surface doubles the ray tree, so
  the number of faint multi-bounce ghosts grows combinatorially; the Michelson alone makes
  ~370 segments per launched ray. Settings → *Roulette below* (e.g. 10⁻⁴) continues branches
  weaker than that fraction by Russian roulette instead of tracing them all. Results stay
  unbiased; the power redistributed by roulette is listed in the power budget and averages to
  zero. AR-coat optics where the real ones are coated: it is both more realistic and faster.
* **Wave optics** propagates every laser path that reaches any detector, each with up to 12
  coherence realisations. Untick *Wave optics* on detectors that only need ray results (power
  meters, profilers, white-light cameras).
* **Element count.** Each ray segment tests every element's bounding sphere. The cost per
  segment grows from 78 ns (48 elements) to 124 ns (96) and 162 ns (192).
* The SHG / SFG solver runs its pulse slices and M² realisations in parallel (≈ 0.4 s per
  crystal at the default 128² grid).
* Hover the stats line under the results to see the time spent in each phase.

**Stray light found by the stress test.** Building the table exposed exactly the problems a
busy real table has. The simulator reports them as tube-wall and absorber warnings:
* an over-filled, edge-on prism in the spectrometer sent half its light across the table;
* the prism's ~13 % front-face reflection hit the Nd:YAG guard tube until it was blocked;
* the grating's ±3/±4 orders reached a guard tube on the far side of the table;
* an HR mirror's residual transmission lands on the elbow wall behind it.

## Physics model

| Aspect | Model |
|---|---|
| Ray transport | Exact 3D non-sequential intersection with spheres, conics, even aspheres, cylinders, planes, convex polyhedra |
| Interfaces | Full complex Fresnel coefficients applied to the ray's 3D field vector (polarisation ray tracing, Chipman convention); TIR; absorbing media |
| Coatings | Coherent transfer-matrix method (Byrnes formulation) for arbitrary multilayers, quarter-wave stack formulas, metal films; or idealised R/A |
| Thick substrates | Incoherent: each reflection/transmission is a separate ray (ghosts) |
| Indices | Catalogue glass data are relative to air (as SCHOTT and Zemax define them); the absolute index is n_rel·n_air(λ), so designs in air match Zemax and vacuum setups are also correct |
| Dispersion | Sellmeier (SCHOTT, Malitson, Ghosh…), Cauchy, measured tabulated n/k for metals (Johnson & Christy, Rakić, via refractiveindex.info, CC0) |
| Bulk absorption | Beer–Lambert from k(λ) or tabulated internal transmittance; absorbed power booked to the element |
| Laser sources | Rays sampled from the Wigner function of a Gaussian-Schell-model beam (w₀, waist position, M² per axis, astigmatism). Exact for the irradiance in first-order optics, so the diffraction-limited focus comes out right; aberrations come from the exact trace |
| Classical sources | Point/disk/rect/Gaussian/sphere emitters; Lambertian, cone, Gaussian, isotropic angular laws; blackbody, line, Gaussian/Lorentzian or tabulated spectra; unpolarised light traced as orthogonal pairs |
| Beam caustic | Chief ray along the dominant path plus 8 parabasal rays give the 4×4 ray-transfer matrix through tilted/curved surfaces; Wigner second-moment matrix V' = M V Mᵀ (ISO 11146) |
| Waveplates | Uniaxial retardance with the angle-dependent extraordinary index |
| Gratings | Vector grating equation (conical diffraction included); scalar efficiency models (blazed, sinusoidal) or a fixed table |
| Beam tubes | Closed triangle mesh of the true wall (bore, skin, end faces), tessellated to ≤ 2 µm sagitta; perfect absorber; wall hits mapped to exact (s, φ) cylinder/torus coordinates, so irradiance uses the true area element |
| Beam dumps | Perfect absorbers; lumped thermal model (convection + radiation, RK4 transient) plus a Gaussian-spot local temperature rise |
| Wave optics | Physical-optics propagation along each beam path from the ray tree: angular spectrum / Fresnel transforms with an aberration-aware pilot beam; elements mapped by tracing one ray per field sample through the exact 3D surfaces (polarisation Jones matrix, OPL phase, energy-conserving resampling); hard-edge masks for apertures; coherent vector sum over paths at detectors; wavelength quantile sampling (temporal coherence) and tilted-Gaussian realisations (Gaussian-Schell beams, M² > 1) |
| Imported parts | Zemax STANDARD/EVENASPH prescriptions; STEP mounts as BVH-accelerated triangle-mesh absorbers |
| Breakdown | Peak intensity 2·P_peak·T/(πw₁w₂) along the caustic vs. pulse-duration and wavelength-dependent air thresholds (Morgan 1975, Raizer 1977, Couairon & Mysyrowicz 2007), plus the self-focusing critical power in air. Coherent detector peaks are checked too |
| Double refraction | Uniaxial crystals with `double_refraction` (displacers, χ⁽²⁾ crystals): o/e split at entry with tangential k matching on the index ellipsoid; the e-ray travels along its Poynting vector s ∝ k/n_e² + (1/n_o² − 1/n_e²)(k·ĉ)ĉ with phase k·s |
| Frequency conversion | SHG / SFG (type I and II) in uniaxial χ⁽²⁾ crystals: coupled-amplitude split-step solver (Boyd SI) with exact o/e dispersion in angular-spectrum space, walk-off, diffraction, phase mismatch, pump depletion (Manley–Rowe), Gaussian-Schell realisations and temporal pulse slices. d_eff from the point-group tensor (3m: BBO; −42m: KDP). Rays are depleted by the local conversion map; the harmonic is launched as a new laser source with its second-moment parameters |
| Damage (LIDT) | Peak fluence 2E/(πw₁w₂) and CW power per 1/e² diameter on every surface of the dominant path vs. the datasheet LIDT scaled ∝√τ and ∝λ |
| B-integral | B = k₀∫n₂I ds along the caustic using the peak intensity; self-focusing P_cr = 3.77λ²/(8πn₀n₂) per medium. n₂ for N-BK7, fused silica, CaF₂, sapphire, air and BBO (DeSalvo et al. 1996) |
| Thermal lensing | f = πKw²/(P·dn/dT) (Innocenzi et al. 1990) from the absorbed power (bulk + coatings); wavefront error P·dn/dT/(2πKλ) vs. λ/14 |
| Optimisation | Bounded Nelder–Mead on JSON-pointer variables; every evaluation is a full trace + caustic with a fixed seed (deterministic merit); caustic-based goals are noise-free |
| Tolerancing | ±δ sensitivities and Monte-Carlo trials (uniform/normal) with per-goal statistics and yield |
| Accounting | Every launched watt is booked as absorbed (per element), detected, escaped, or explicitly dropped by the power threshold or depth limit. The "unaccounted" line should be ~0 |

### Validation (engine/tests/physics.rs)

Glass indices against datasheet n_d (≤2·10⁻⁵); crystal indices; measured metal reflectance; Fresnel
vs analytic, Brewster, TIR, energy conservation; quarter-wave AR and an HR stack against the
closed-form reflectance; Gaussian free-space propagation with M² (ray-traced w(z) within 0.6 %); lens
focus position and waist vs thick-lens ABCD; incoherent plate transmission at Brewster; λ/4, λ/2 and
Malus's law; the cube splitter; a 45° silver mirror vs TMM; the grating equation; the thermal steady
state, time constant and transient; Wien's law; coherence length.

Wave optics (engine/tests/wave.rs): Gaussian propagation (coherent, and M² = 2 via
realisations); focal spot behind a lens vs. ABCD; single-slit Fraunhofer zero (3 %) and first
side-lobe height 0.0472; Michelson fringes (P = 0.992 / 0.496 / 10⁻¹¹ / 0.496 for λ/8 steps);
loss of visibility beyond the coherence length. Also: grid convergence through the
f/1.6 LA1074 imported from your Zemax file; Thorlabs `.zmx` import vs. the thick-lens focus;
mount-mesh obstruction; Fresnel-corrected transmission inversion; Keplerian ns-pulse breakdown
warning (and no warning in CW).

Safety, conversion and design (engine/tests/safety.rs, nlo.rs, conversion.rs, design.rs): LIDT
fluence and √τ scaling, B-integral and thermal-lens formulas; BBO type I phase matching at 22.8°
(1064 nm) and 47.6° (532 nm), KDP at 41.2°, BBO type II THG at 38.6°; plane-wave tanh² depletion
and Manley–Rowe; calcite displacer offset (L·tan ρ) and o-ray pass-through with full power; an
SHG → THG cascade with closed energy accounting; optimiser convergence on a Galilean expander,
with the result obeying θ·w₀ = M²λ/π; tolerance statistics.

Beam tubes (engine/tests/tube.rs): exact bend geometry and arc length; watertight mesh for mitres
in any direction; no loss in a straight tube. A beam running into a smooth bend lands at the
analytic arc length, with peak wall irradiance I₀·cos θᵢ (within 1 %). A mitred elbow with a fold
mirror at the reported pose passes the full power. Without the mirror, the beam stops square on
the far wall at I₀.

### Test fixtures (not in the repository)

Some import tests (`engine/tests/parts.rs`, `engine/tests/wave.rs`) use Thorlabs Zemax files,
which are not redistributed here. Download them from the product pages and save them in
`engine/tests/data/` under these names:

| File | Product page |
|---|---|
| `LA1074-ML-Zemax-ZMX.zmx` | https://www.thorlabs.com/item/LA1074-ML |
| `ASL2520-Zemax-ZMX.zmx` | https://www.thorlabs.com/item/ASL2520 |
| `AX1220M-Zemax-ZMX.zmx` | https://www.thorlabs.com/item/AX1220M |
| `ACA254-030-532-Zemax-ZMX.zmx` | https://www.thorlabs.com/item/ACA254-030-532 |
| `MAP051919-A-Zemax-ZMX.zmx` | https://www.thorlabs.com/item/MAP051919-A |

A test whose file is missing fails with the download link and the exact path to save it to.

### Current limitations

These are the known places where the model is approximate or incomplete:

1. **Wave optics scope.** Interference and diffraction are computed for laser sources only.
   Classical sources are incoherent ray sums. Only paths whose chief ray reaches a detector are
   propagated, at most `max_paths`, the strongest first. Inside an element the field is
   mapped geometrically (no diffraction within the glass thickness). Propagation is scalar per
   transverse component, so very high-NA vector effects are not included. Strongly aberrated beams
   need large grids; the app warns and recommends a grid size.
2. **Breakdown thresholds** are order-of-magnitude values for clean air and can be overridden in
   Settings. Dust or aerosols lower nanosecond thresholds by orders of magnitude, and the
   "caution" level covers this.
3. **Gratings** use scalar efficiency theory (valid for period ≫ λ, polarisation-independent); there
   is no RCWA yet.
4. **Birefringence:** waveplates use retardance only. Double refraction is modelled in beam
   displacers and nonlinear crystals. Fresnel coefficients at anisotropic interfaces use the mode's
   own index (isotropic formula, a few % approximation), and e↔o conversion on internal reflection
   is neglected. Biaxial crystals (LBO, KTP) are not supported yet. Wave-optics paths do not include
   walk-off inside displacers.
5. Thin-film material indices (TiO₂, Ta₂O₅, HfO₂, MgF₂ films) are representative Cauchy fits.
   Built-in glasses carry no bulk-absorption data (add an internal-transmittance table if needed).
6. Lens and mirror edges are treated as absorbing ground surfaces. There is no surface scatter (BSDF).
7. The thermal model is lumped (Biot number reported) with a semi-infinite-solid spot estimate.
8. Detector Stokes parameters project the field onto the detector's x/y axes (approximate at
   strongly oblique incidence).
9. Air is standard dry air (15 °C, 101.325 kPa).
10. Zemax import: coordinate breaks, folded (negative-thickness) systems and non-STANDARD/EVENASPH
    surfaces are rejected with a message. Vendor coating names (`COAT`) aren't in the file, so
    those surfaces import uncoated; set the coating in the inspector.
11. **Frequency conversion** is quasi-static: each temporal slice is solved as CW, so group-velocity
    mismatch is only flagged (it matters for ≲ ps pulses), not solved. There is no OPA/OPO
    (difference-frequency), no thermal dephasing and no χ⁽³⁾ coupling inside the crystal.
    d_eff uses the Eckardt/SNLO coefficients.
12. **Safety checks** follow the dominant (caustic) path only, so ghost foci are not checked.
    LIDT scaling is meaningful only for ≈10 ps–1 µs pulses. The thermal lens ignores expansion and
    stress-optic terms, BBO/KDP have no thermal data, and KDP has no n₂ (no B-integral inside it).
13. **Optimiser** is local (Nelder–Mead): give sensible bounds and a reasonable start. Detector
    goals carry ray-sampling noise, so use enough rays.
14. **Beam tubes** are ideal absorbers: they have no wall reflectance or scatter and no thermal
    model. Wall irradiance is for average power, from Monte Carlo bins (Δs × 2.5°), so beams not
    much larger than a bin (≈0.5 mm) read up to ~10 % low. Wave-optics paths end at the wall.
15. **Large scenes:** element culling is linear in the number of elements (no acceleration
    structure across elements yet), and results are sent uncompressed (≈7–11 MB JSON for the
    stress table).

STEP tessellation uses [occt-import-js](https://github.com/kovacsv/occt-import-js) (OpenCascade,
LGPL-2.1), loaded only when a STEP file is imported.
