# TODO

## UI improvements

Implemented (Nov 2026): collision-aware labels with leader lines; View ▾ menu; resizable and
collapsible results; Undo toast; focal points and focal lengths on the table and in the
inspector; snap onto beams; mirror fold helper; click-cycling through stacked elements, Esc,
shortcut overview; measuring tool; clickable warnings; number-field stepping; inline element
errors; "ghost rays" naming.

Ideas that came up while building them (not agreed yet):
- The 3D view has none of the new annotations (focal points, waists, labels).
- Hover card for beam paths (power and beam size at the cursor position along a beam).
- Snap onto ghost or diffracted beams too (only main laser beams snap now).

## AMS ion cooler (ALIS, CologneAMS): proposed features (not started)

Goal: colleagues model the laser path into the gas-filled RFQ cooler-buncher used for isobar
suppression by laser photodetachment (negative ions). Keep it general: several lasers, later a
tunable one, different isotope pairs.

### Known so far
- Reference: Marchhart et al., Nucl. Instrum. Methods B 565 (2025) 165751 (copy in
  `thorlabs/ALIS.pdf`, not committed).
  - RFQ length 720 mm, inscribed rod radius r₀ = 5.232 mm.
  - He buffer gas ≈ 1–4 Pa.
  - 3 mm apertures in the injection and extraction electrodes.
  - Ion cloud a few mm across (Fig. 2).
  - Residence times 1–15 ms with long tails (Fig. 5, Table 2).
- Laser path (from the user):
  - The laser enters through a window behind a bending magnet and follows the beamline axis for
    ≈ 5 m.
  - The cooler starts ≈ 1.5 m downstream of that window.
  - A power meter at the end of the ≈ 5 m section can be used to check the simulation.
- Lasers: currently two, both continuous-wave, one green and one infrared. Exact wavelengths
  and powers unknown; ask, don't assume.

### Open questions for the colleagues
1. Cooler CAD: format (STEP?), coordinate frame and units, model size.
2. Should the electrodes reflect laser light (metal, specular), or are perfect absorbers enough?
3. Photodetachment cross-section data σ(λ) for their isotope or molecule pairs (e.g. SrF₃⁻ for
   ⁹⁰Sr against ⁹⁰Zr), and measured residence-time distributions to import.
4. Entrance window: material, thickness, diameter, coating, tilt.
5. Laser details: exact wavelengths, powers, beam diameter and divergence (or M²) at the
   window, polarisation; the planned tunable laser's range.
6. Any other optics in the ≈ 5 m path (mirrors, lenses, apertures), the power-meter position
   and its aperture.

### Proposed features
1. **CAD import of mechanical assemblies (cooler, beamline).**
   - A STEP import that doesn't need a lens prescription.
   - Placement in beamline coordinates, with a unit choice.
   - A role per body: absorber, specular metal reflector, display only, or region boundary.
   - The power and strike location on each body (like the tube-wall maps), so laser power on
     aperture plates and rods is visible.
2. **Regions with their own medium.**
   - Closed volumes (box, cylinder or a CAD body) filled with vacuum or a gas at a given
     pressure (e.g. He at a few Pa), with correct transitions at windows.
   - Breakdown checks must not reuse air thresholds inside them: warn if no data apply.
   - Changes the scene format, so agree the scope first.
3. **Interaction-volume element (photodetachment target).**
   - Ion-cloud radial profile (Gaussian, or an imported table) along the cooler length.
   - Residence-time distribution (imported, e.g. from a leak-out measurement).
   - User-defined species with σ(λ) tables and their sources; no built-in constants.
   - Output: overlap of laser intensity and ion density along the cooler, and the surviving
     fraction per species averaged over the residence-time distribution (isobar suppression,
     analyte loss).
   - CW and pulsed lasers (number of pulses per residence time).
   - Validate against an analytic case: uniform beam, single residence time, exp(−σΦt).
4. **Wavelength sweep (tunable lasers).**
   - Run the scene over a wavelength range and plot suppression per species, window and
     coating transmission, focus shift and aperture clipping.
   - The optimiser can already vary `spectrum.wl_nm`; the sweep is reporting on top of that.
5. **Alignment margin through the apertures.**
   - Tolerancing goals for clipped power at the 3 mm apertures and for the laser/ion overlap.
   - Gives the allowed pointing and offset errors over the ≈ 5 m path.
6. **Comparison with the power meter.**
   - A detector at the measured position, with the window's and coatings' losses itemised in
     the power budget, so simulated and measured transmission can be compared directly.
