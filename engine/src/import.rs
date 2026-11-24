//! Importers for catalogue data (Thorlabs and similar vendors):
//! * Zemax sequential `.zmx` prescriptions → `ElementKind::Assembly`
//! * Measured transmission of an uncoated sample → bulk internal transmittance of a material

use crate::material::{self, Absorption, Material};
use crate::scene::{ElementKind, StackSurface};
use serde::Serialize;

#[derive(Serialize)]
pub struct ZmxImport {
    pub name: String,
    pub part_number: String,
    pub kind: ElementKind,
    /// Glass names used in the file that are not in the material catalogue / scene.
    pub missing_materials: Vec<String>,
    pub design_wavelengths_nm: Vec<f64>,
    pub primary_wavelength_nm: Option<f64>,
    pub notes: Vec<String>,
}

#[derive(Default, Clone)]
struct RawSurf {
    typ: String,
    curv: f64,
    conic: f64,
    disz: f64,
    glass: Option<String>,
    semi_d: f64,
    mech_semi_d: f64,
    parm: Vec<(usize, f64)>,
    xdat: Vec<(usize, f64)>,
    comment: String,
    coat: Option<String>,
}

/// Zemax / vendor glass names that denote materials in the built-in catalogue.
pub fn glass_alias(name: &str) -> Option<(&'static str, &'static str)> {
    let n = name.trim().to_ascii_uppercase().replace(' ', "");
    let a = match n.as_str() {
        "C79-80" | "C7980" | "CORNING7980" | "7980" | "F_SILICA" | "FUSEDSILICA" | "FUSED_SILICA" | "SILICA" | "SIO2" | "UVFS" | "F-SILICA" | "SUPRASIL" | "HPFS" => ("Fused Silica", "Corning 7980 / UV fused silica (Malitson)"),
        "N-BK7HT" | "N-BK7HTI" | "BK7" => ("N-BK7", "same refractive data as N-BK7 (SCHOTT)"),
        "N-SF6HTULTRA" => ("N-SF6HT", "same refractive data as N-SF6HT (SCHOTT)"),
        "CAF2" | "CALCIUM_FLUORIDE" => ("CaF2", "calcium fluoride"),
        "SAPPHIRE" | "AL2O3" => ("Sapphire", "sapphire (ordinary index)"),
        "ZNSE" => ("ZnSe", "zinc selenide"),
        "WATER" | "H2O" => ("Water", "water"),
        _ => return None,
    };
    Some(a)
}

fn num(t: Option<&str>) -> f64 {
    match t {
        Some(s) if s.eq_ignore_ascii_case("INFINITY") => f64::INFINITY,
        Some(s) => s.parse().unwrap_or(0.0),
        None => 0.0,
    }
}

/// Decode a .zmx file's bytes (UTF-16 with BOM or UTF-8/ASCII).
pub fn decode_text(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let u: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16_lossy(&u);
    }
    String::from_utf8_lossy(bytes).trim_start_matches('\u{feff}').to_string()
}

pub fn parse_zmx(text: &str, known_materials: &[Material]) -> Result<ZmxImport, String> {
    let mut unit: f64 = 1.0; // → mm
    let mut name = String::new();
    let mut notes = vec![];
    let mut waves: Vec<(usize, f64)> = vec![];
    let mut pwav = 1usize;
    let mut surfs: Vec<RawSurf> = vec![];
    let mut cur: Option<RawSurf> = None;
    let mut wave_unit_um = 1.0;

    for line in text.lines() {
        let l = line.trim_end_matches('\r');
        let indented = l.starts_with(' ') || l.starts_with('\t');
        let mut tok = l.split_whitespace();
        let Some(key) = tok.next() else { continue };
        if !indented {
            if let Some(s) = cur.take() {
                surfs.push(s);
            }
            match key {
                "SURF" => cur = Some(RawSurf { typ: "STANDARD".into(), ..Default::default() }),
                "UNIT" => {
                    unit = match tok.next().unwrap_or("MM") {
                        "MM" => 1.0,
                        "CM" => 10.0,
                        "IN" => 25.4,
                        "METER" | "M" => 1000.0,
                        u => return Err(format!("unsupported lens unit {u}")),
                    };
                    // UNIT <lens> <src prefix> <src unit> <analysis prefix> <analysis unit> ... wave unit is not encoded here (µm default)
                }
                "NAME" => name = l[4..].trim().to_string(),
                "NOTE" => {
                    let t: Vec<&str> = tok.collect();
                    if t.len() > 1 {
                        notes.push(t[1..].join(" "));
                    }
                }
                "WAVM" => {
                    let i: usize = tok.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                    let w = num(tok.next());
                    let wt = num(tok.next());
                    if wt > 0.0 {
                        waves.push((i, w));
                    }
                }
                "WAVL" => {
                    // older format: WAVL w1 w2 ...
                    for (i, w) in tok.enumerate() {
                        waves.push((i + 1, num(Some(w))));
                    }
                }
                "PWAV" => pwav = tok.next().and_then(|v| v.parse().ok()).unwrap_or(1),
                "WAVU" => {
                    wave_unit_um = match tok.next().unwrap_or("UM") {
                        "NM" => 1e-3,
                        "MM" => 1e3,
                        _ => 1.0,
                    }
                }
                _ => {}
            }
            continue;
        }
        let Some(s) = cur.as_mut() else { continue };
        match key {
            "TYPE" => s.typ = tok.next().unwrap_or("STANDARD").to_string(),
            "CURV" => s.curv = num(tok.next()),
            "CONI" => s.conic = num(tok.next()),
            "DISZ" => s.disz = num(tok.next()),
            "GLAS" => s.glass = tok.next().map(|g| g.to_string()),
            "DIAM" => s.semi_d = num(tok.next()),
            "MEMA" => s.mech_semi_d = num(tok.next()),
            "XDAT" => {
                let i: usize = tok.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                s.xdat.push((i, num(tok.next())));
            }
            "PARM" => {
                let i: usize = tok.next().and_then(|v| v.parse().ok()).unwrap_or(0);
                s.parm.push((i, num(tok.next())));
            }
            "COMM" => s.comment = tok.collect::<Vec<_>>().join(" "),
            "COAT" => s.coat = tok.next().map(|c| c.to_string()),
            _ => {}
        }
    }
    if let Some(s) = cur.take() {
        surfs.push(s);
    }
    // waves deduplicated by index, keep defined ones
    waves.sort_by_key(|w| w.0);
    waves.dedup_by_key(|w| w.0);
    if surfs.len() < 3 {
        return Err("no lens surfaces found (expected OBJ, ≥1 surface, IMA)".into());
    }

    let mut out_notes = vec![];
    let mut missing = vec![];
    let catalog = material::catalog();
    let mut alias_notes: Vec<String> = vec![];
    let mut known = |g: &str| -> Option<String> {
        if let Some(m) = known_materials.iter().chain(catalog.iter()).find(|m| m.name.eq_ignore_ascii_case(g)) {
            return Some(m.name.clone());
        }
        let (n, why) = glass_alias(g)?;
        let note = format!("glass {g} → {n} ({why})");
        if !alias_notes.contains(&note) {
            alias_notes.push(note);
        }
        Some(n.to_string())
    };

    // Surfaces between object (0) and image (last).
    let inner = &surfs[1..surfs.len() - 1];
    let mut z = 0.0;
    let mut stack: Vec<StackSurface> = vec![];
    let mut prev_glass: Option<String> = None;
    for (i, s) in inner.iter().enumerate() {
        let qtype = s.typ.contains("QTYPE") || s.typ == "QED_TYPE";
        match s.typ.as_str() {
            "STANDARD" | "EVENASPH" | "ODDASPHE" => {}
            _ if qtype => {}
            t => return Err(format!("surface {}: surface type {t} is not supported (STANDARD, EVENASPH, ODDASPHE and Q-type (Qbfs) are)", i + 1)),
        }
        let mirror = s.glass.as_deref().is_some_and(|g| g.eq_ignore_ascii_case("MIRROR"));
        let mat_after = match &s.glass {
            Some(g) if !mirror => Some(match known(g) {
                Some(n) => n,
                None => {
                    if !missing.contains(g) {
                        missing.push(g.clone());
                    }
                    g.clone()
                }
            }),
            _ => None,
        };
        let mut asph = vec![];
        if s.typ == "EVENASPH" {
            let mut p: Vec<(usize, f64)> = s.parm.iter().filter(|(i, _)| (1..=8).contains(i)).cloned().collect();
            p.sort_by_key(|x| x.0);
            for (i, v) in &p {
                if *i == 1 {
                    if *v != 0.0 {
                        out_notes.push(format!("surface {}: r² aspheric term folded into the curvature", i));
                    }
                    continue;
                }
                let k = i - 2; // PARM 2 → A4
                if asph.len() <= k {
                    asph.resize(k + 1, 0.0);
                }
                asph[k] = v / unit.powi(2 * (*i as i32) - 1);
            }
        }
        // Zemax odd asphere: z = conic + Σ βᵢ rⁱ, i = 1…8 (PARM i)
        let mut odd: Vec<f64> = vec![];
        if s.typ == "ODDASPHE" {
            let mut p: Vec<(usize, f64)> = s.parm.iter().filter(|(i, _)| (1..=8).contains(i)).cloned().collect();
            p.sort_by_key(|x| x.0);
            for (i, v) in &p {
                if odd.len() < *i {
                    odd.resize(*i, 0.0);
                }
                odd[i - 1] = v / unit.powi(*i as i32 - 1);
            }
            while odd.last() == Some(&0.0) {
                odd.pop();
            }
        }
        // Zemax Q-type asphere: XDAT 1 = type (0 Qbfs, 1 Qcon), 2 = #terms, 3 = norm radius, 4… = a₀…
        let mut qbfs = None;
        if qtype {
            let get = |k: usize| s.xdat.iter().find(|x| x.0 == k).map(|x| x.1);
            let mode = get(1).unwrap_or(0.0);
            if mode != 0.0 {
                return Err(format!("surface {}: Q-type asphere in Qcon mode is not supported yet (Qbfs is)", i + 1));
            }
            let nterms = get(2).unwrap_or(0.0).max(0.0) as usize;
            let rn = get(3).unwrap_or(0.0) * unit;
            if rn <= 0.0 {
                return Err(format!("surface {}: Q-type asphere without a normalisation radius", i + 1));
            }
            let coeffs: Vec<f64> = (0..nterms).map(|m| get(4 + m).unwrap_or(0.0) * unit).collect();
            qbfs = Some(crate::geometry::Qbfs { norm_radius: rn, coeffs });
        }
        let mut curv = s.curv / unit;
        if s.typ == "EVENASPH" {
            if let Some((_, a1)) = s.parm.iter().find(|p| p.0 == 1) {
                // z ≈ c r²/2 + α1 r²  →  equivalent paraxial curvature c' = c + 2α1
                curv += 2.0 * a1 / unit;
            }
        }
        let dummy = prev_glass.is_none() && mat_after.is_none() && !mirror && curv == 0.0 && asph.is_empty() && odd.is_empty() && qbfs.is_none();
        if !dummy {
            if let Some(c) = &s.coat {
                let note = format!("vendor coating '{c}' is not defined in the file (Thorlabs coatings are distributed encrypted); surfaces using it are imported uncoated — set the coating in the inspector");
                if !out_notes.contains(&note) {
                    out_notes.push(note);
                }
            }
            stack.push(StackSurface {
                z_mm: z,
                radius_mm: if curv == 0.0 { 1e30 } else { 1.0 / curv }, // 1e30 = flat (JSON has no ∞)
                conic: s.conic,
                asph,
                // the physical surface extends to the mechanical semi-diameter (MEMA) when given;
                // DIAM is the clear aperture / ray footprint
                semi_diameter_mm: s.semi_d.max(s.mech_semi_d) * unit,
                clear_semi_diameter_mm: Some(s.semi_d * unit),
                odd_asph: odd,
                qbfs,
                material_after: mat_after.clone(),
                coating: crate::scene::Coating::None,
                mirror,
                comment: s.comment.clone(),
            });
        }
        if !s.disz.is_finite() {
            return Err(format!("surface {}: infinite thickness inside the system", i + 1));
        }
        if s.disz < 0.0 {
            return Err("negative thicknesses (folded/mirror systems) are not supported yet".into());
        }
        z += s.disz * unit;
        prev_glass = mat_after;
    }
    // drop trailing air-only surfaces after the last optical surface
    if stack.is_empty() {
        return Err("no optical surfaces in the prescription".into());
    }
    // centre the element on the middle of its vertex span
    let z0 = stack.first().unwrap().z_mm;
    let z1 = stack.last().unwrap().z_mm;
    let mid = 0.5 * (z0 + z1);
    for s in stack.iter_mut() {
        s.z_mm -= mid;
    }
    let part = inner.iter().map(|s| s.comment.trim()).find(|c| !c.is_empty()).unwrap_or("").to_string();
    let mut design: Vec<f64> = vec![];
    for w in &waves {
        let v = w.1 * wave_unit_um * 1e3;
        if !design.iter().any(|d: &f64| (d - v).abs() < 1e-9) {
            design.push(v);
        }
    }
    let primary = waves.iter().find(|w| w.0 == pwav).map(|w| w.1 * wave_unit_um * 1e3);
    out_notes.extend(alias_notes.drain(..));
    let mut all_notes: Vec<String> = notes;
    all_notes.extend(out_notes.iter().cloned());
    Ok(ZmxImport {
        name: if name.is_empty() { part.clone() } else { name.clone() },
        part_number: part.clone(),
        kind: ElementKind::Assembly {
            part_number: part,
            description: name,
            surfaces: stack,
            meshes: vec![],
            notes: all_notes,
        },
        missing_materials: missing,
        design_wavelengths_nm: design,
        primary_wavelength_nm: primary,
        notes: out_notes,
    })
}

#[derive(Serialize)]
pub struct TransmissionImport {
    pub material: Material,
    /// (λ nm, measured T, Fresnel R per surface, derived internal transmittance τᵢ)
    pub rows: Vec<[f64; 4]>,
    pub notes: Vec<String>,
}

/// Convert the measured transmittance T(λ) of an uncoated plane-parallel sample of thickness
/// d into the bulk internal transmittance τᵢ(λ), inverting
///   T = τ (1−R)² / (1 − R² τ²)      (incoherent multiple reflections, normal incidence)
/// with R(λ) from the material's own dispersion. The result is attached to the material as
/// `Absorption::InternalTransmittance`.
pub fn transmission_to_material(base: &Material, thickness_mm: f64, wl_nm: &[f64], t_meas: &[f64], source: &str) -> Result<TransmissionImport, String> {
    if wl_nm.len() != t_meas.len() || wl_nm.len() < 2 {
        return Err("need at least two (wavelength, transmission) pairs".into());
    }
    if thickness_mm <= 0.0 {
        return Err("sample thickness must be > 0".into());
    }
    let percent = t_meas.iter().cloned().fold(0.0, f64::max) > 1.5;
    let mut pairs: Vec<(f64, f64)> = wl_nm.iter().zip(t_meas).map(|(w, t)| (*w, if percent { t / 100.0 } else { *t })).collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    pairs.dedup_by(|a, b| a.0 == b.0);
    let mut rows = vec![];
    let mut notes = vec![];
    let mut clipped = 0;
    let mut excess: f64 = 0.0;
    for (w, t) in &pairs {
        // the sample was measured in air: Fresnel loss uses the index relative to air
        let n = base.index_catalog(w * 1e-3);
        let r = ((n.re - 1.0).powi(2) + n.im.powi(2)) / ((n.re + 1.0).powi(2) + n.im.powi(2));
        let t = t.clamp(0.0, 1.0);
        let a = r * r * t;
        let b = (1.0 - r).powi(2);
        let tau = if t <= 0.0 { 0.0 } else if a < 1e-15 { t / b } else { (-b + (b * b + 4.0 * a * t).sqrt()) / (2.0 * a) };
        if tau > 1.0 {
            clipped += 1;
            excess = excess.max(t - (1.0 - r) / (1.0 + r));
        }
        rows.push([*w, t, r, tau.clamp(0.0, 1.0)]);
    }
    if clipped > 0 {
        notes.push(format!(
            "{clipped} points (transparent range) lie up to {:.2} % above the lossless Fresnel limit (1−R)/(1+R) — within typical spectrophotometer accuracy — and are set to τᵢ = 1; bulk losses below ≈{:.1} % per {thickness_mm} mm are not resolved by this data",
            excess * 100.0,
            excess * 100.0
        ));
    }
    // downsample for the engine (keep ≤ 600 points)
    let step = rows.len().div_ceil(600).max(1);
    let sel: Vec<&[f64; 4]> = rows.iter().step_by(step).collect();
    let mut m = base.clone();
    m.absorption = Some(Absorption::InternalTransmittance {
        thickness_mm,
        wl_um: sel.iter().map(|r| r[0] * 1e-3).collect(),
        tau: sel.iter().map(|r| r[3].max(1e-12)).collect(),
    });
    m.source = format!("{}; bulk absorption from {source} ({thickness_mm} mm sample, Fresnel-corrected)", base.source);
    let (lo, hi) = (pairs.first().unwrap().0, pairs.last().unwrap().0);
    notes.push(format!("absorption data covers {lo:.0}–{hi:.0} nm; outside this range the end values are held"));
    Ok(TransmissionImport { material: m, rows, notes })
}

#[derive(Serialize)]
pub struct AgfImport {
    pub materials: Vec<Material>,
    pub skipped: Vec<String>,
}

/// Parse a Zemax glass catalogue (.agf). Supported dispersion formulas: 1 Schott,
/// 2 Sellmeier 1, 6 Sellmeier 3, 10 Extended, 11 Sellmeier 5. Internal transmittance (IT)
/// rows become bulk absorption; LD gives the validity range.
pub fn parse_agf(text: &str, catalog_name: &str) -> AgfImport {
    use crate::material::Dispersion;
    let mut out = vec![];
    let mut skipped = vec![];
    let mut cur: Option<(String, u32)> = None;
    let mut cd: Vec<f64> = vec![];
    let mut ld: Option<[f64; 2]> = None;
    let mut it: Vec<(f64, f64, f64)> = vec![];
    let flush = |cur: &mut Option<(String, u32)>, cd: &mut Vec<f64>, ld: &mut Option<[f64; 2]>, it: &mut Vec<(f64, f64, f64)>, out: &mut Vec<Material>, skipped: &mut Vec<String>| {
        if let Some((name, formula)) = cur.take() {
            let k = |i: usize| cd.get(i).cloned().unwrap_or(0.0);
            let disp = match formula {
                1 => Some(Dispersion::Polynomial { terms: vec![[k(0), 0.0], [k(1), 2.0], [k(2), -2.0], [k(3), -4.0], [k(4), -6.0], [k(5), -8.0]] }),
                2 => Some(Dispersion::Sellmeier { a: 1.0, b: vec![k(0), k(2), k(4)], c: vec![k(1), k(3), k(5)] }),
                6 => Some(Dispersion::Sellmeier { a: 1.0, b: vec![k(0), k(2), k(4), k(6)], c: vec![k(1), k(3), k(5), k(7)] }),
                10 => Some(Dispersion::Polynomial { terms: vec![[k(0), 0.0], [k(1), 2.0], [k(2), -2.0], [k(3), -4.0], [k(4), -6.0], [k(5), -8.0], [k(6), -10.0], [k(7), -12.0]] }),
                11 => Some(Dispersion::Sellmeier { a: 1.0, b: vec![k(0), k(2), k(4), k(6), k(8)], c: vec![k(1), k(3), k(5), k(7), k(9)] }),
                _ => None,
            };
            match disp {
                Some(d) => {
                    // internal transmittance rows: λ (µm), τ, thickness (mm) → α = −ln τ / d
                    let mut rows: Vec<(f64, f64)> = it.iter().filter(|r| r.2 > 0.0 && r.1 > 0.0).map(|r| (r.0, -(r.1.min(1.0)).ln() / r.2)).collect();
                    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
                    let absorption = if rows.len() >= 2 {
                        Some(Absorption::Coefficient { wl_um: rows.iter().map(|r| r.0).collect(), alpha_per_mm: rows.iter().map(|r| r.1).collect() })
                    } else {
                        None
                    };
                    out.push(Material {
                        name: name.clone(),
                        dispersion: d,
                        extraordinary: None,
                        absorption,
                        thermal: None,
                        range_um: *ld,
                        source: format!("Zemax glass catalogue {catalog_name} (formula {formula})"),
                        category: "glass".into(),
                        relative_to_air: true,
                        n2_m2_w: None,
                        dn_dt: None,
                        chi2: None,
                        bulk_lidt: vec![],
                    });
                }
                None => skipped.push(format!("{name} (dispersion formula {formula} not supported)")),
            }
        }
        cd.clear();
        *ld = None;
        it.clear();
    };
    for line in text.lines() {
        let mut t = line.split_whitespace();
        match t.next() {
            Some("NM") => {
                flush(&mut cur, &mut cd, &mut ld, &mut it, &mut out, &mut skipped);
                let name = t.next().unwrap_or("").to_string();
                let formula = t.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0) as u32;
                cur = Some((name, formula));
            }
            Some("CD") => cd = t.filter_map(|v| v.parse().ok()).collect(),
            Some("LD") => {
                let v: Vec<f64> = t.filter_map(|v| v.parse().ok()).collect();
                if v.len() >= 2 {
                    ld = Some([v[0], v[1]]);
                }
            }
            Some("IT") => {
                let v: Vec<f64> = t.filter_map(|v| v.parse().ok()).collect();
                if v.len() >= 3 {
                    it.push((v[0], v[1], v[2]));
                }
            }
            _ => {}
        }
    }
    flush(&mut cur, &mut cd, &mut ld, &mut it, &mut out, &mut skipped);
    AgfImport { materials: out, skipped }
}

// ------------------------------------------------------------------------------------------
// Vendor coating raw data (Thorlabs "Product Raw Data" spreadsheets)
// ------------------------------------------------------------------------------------------

/// One spreadsheet cell (the server unpacks .xlsx files into these).
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Num(f64),
    Text(String),
}

/// Angle of incidence written in a text, e.g. "45° AOI", "AOI=8°", "taken at 8° AOI", "45˚".
fn aoi_in(text: &str) -> Option<f64> {
    let t = text.replace('˚', "°").replace("º", "°");
    let b = t.as_bytes();
    let deg = t.find('°')?;
    let mut i = deg;
    while i > 0 && (b[i - 1].is_ascii_digit() || b[i - 1] == b'.') {
        i -= 1;
    }
    t[i..deg].parse().ok()
}

fn text(c: Option<&Cell>) -> &str {
    match c {
        Some(Cell::Text(s)) => s.as_str(),
        _ => "",
    }
}

/// Interpret Thorlabs coating raw-data sheets as a `TabulatedCoating`.
///
/// Layout (all Thorlabs coating files): column A holds metadata (title, "Additional
/// Information", sometimes "This data was taken at 8° AOI."); a header row has one or more
/// "Wavelength (nm|µm)" columns, each followed by data columns such as "% Reflectance (45°,
/// P-Pol.)", "% Transmission, S-Polarized" or "Reflectance, Unpol. (%)". The AOI is taken from
/// the column header, else the row above it, else the sheet name, else the sheet's title or
/// metadata, else `default_aoi`. Values are percent; rows with λ ≤ 0 are dropped.
pub fn thorlabs_coating(name: &str, source: &str, kind: crate::scene::TabulatedKind, sheets: &[(String, Vec<Vec<Cell>>)], default_aoi: Option<f64>) -> Result<crate::scene::TabulatedCoating, String> {
    use crate::scene::{CoatingCurve, CurvePol, TabulatedCoating};
    let mut curves: Vec<CoatingCurve> = vec![];
    for (sheet, rows) in sheets {
        let Some(h) = rows.iter().position(|r| r.iter().skip(1).any(|c| text(Some(c)).to_lowercase().starts_with("wavelength"))) else { continue };
        let hdr = &rows[h];
        let above = if h > 0 { Some(&rows[h - 1]) } else { None };
        // sheet-level AOI: sheet name, then any text above the header (title/metadata in any column)
        let sheet_aoi = aoi_in(sheet).or_else(|| rows[..h].iter().flatten().find_map(|c| aoi_in(text(Some(c))))).or_else(|| rows.iter().filter_map(|r| r.first()).find_map(|c| aoi_in(text(Some(c)))));
        let mut col = 1;
        while col < hdr.len() {
            let ht = text(hdr.get(col)).to_lowercase();
            if !ht.starts_with("wavelength") {
                col += 1;
                continue;
            }
            let scale = if ht.contains("µm") || ht.contains("μm") || ht.contains("(um)") { 1000.0 } else { 1.0 };
            let mut end = col + 1;
            while end < hdr.len() && !text(hdr.get(end)).to_lowercase().starts_with("wavelength") {
                end += 1;
            }
            // data columns of this group, keyed by (aoi, pol) → (R col, T col)
            let mut groups: Vec<(f64, CurvePol, Option<usize>, Option<usize>)> = vec![];
            for dc in col + 1..end {
                let t = text(hdr.get(dc));
                let tl = t.to_lowercase();
                let is_r = tl.contains("reflect");
                let is_t = tl.contains("transm");
                if !is_r && !is_t {
                    continue;
                }
                if !t.contains('%') {
                    return Err(format!("{name}: column '{t}' in sheet '{sheet}' is not marked as percent"));
                }
                let pol = if tl.contains("p-pol") { CurvePol::P } else if tl.contains("s-pol") { CurvePol::S } else { CurvePol::Unpolarized };
                // header, then the nearest labelled cell to the left in the row above (merged cells)
                let above_aoi = above.and_then(|a| (col..=dc).rev().find_map(|k| aoi_in(text(a.get(k)))));
                let aoi = aoi_in(t).or(above_aoi).or(sheet_aoi).or(default_aoi).ok_or_else(|| format!("{name}: no angle of incidence for column '{t}' in sheet '{sheet}'"))?;
                let g = match groups.iter().position(|g| g.0 == aoi && g.1 == pol) {
                    Some(i) => i,
                    None => {
                        groups.push((aoi, pol, None, None));
                        groups.len() - 1
                    }
                };
                if is_r { groups[g].2 = Some(dc) } else { groups[g].3 = Some(dc) }
            }
            for (aoi, pol, rc, tc) in groups {
                let Some(rc) = rc else { continue }; // T without R is not used
                let (mut wl, mut r, mut t) = (vec![], vec![], vec![]);
                for row in &rows[h + 1..] {
                    let (Some(Cell::Num(w)), Some(Cell::Num(rv))) = (row.get(col), row.get(rc)) else { continue };
                    if *w <= 0.0 {
                        continue;
                    }
                    let tv = match tc {
                        Some(tc) => match row.get(tc) {
                            Some(Cell::Num(v)) => Some(*v / 100.0),
                            _ => continue,
                        },
                        None => None,
                    };
                    wl.push(w * scale);
                    r.push(rv / 100.0);
                    if let Some(v) = tv {
                        t.push(v);
                    }
                }
                if wl.len() >= 2 {
                    curves.push(CoatingCurve { aoi_deg: aoi, pol, wl_nm: wl, r, t: tc.map(|_| t) });
                }
            }
            col = end;
        }
    }
    if curves.is_empty() {
        return Err(format!("{name}: no reflectance data found"));
    }
    Ok(TabulatedCoating { name: name.into(), source: source.into(), kind, curves, n_eff: None, fresnel_metal: None })
}
