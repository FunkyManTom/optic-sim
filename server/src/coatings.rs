//! Vendor coating library: Thorlabs "Product Raw Data" spreadsheets in a local folder
//! (default `thorlabs/coatings`, env `COATINGS_DIR`). The files are vendor data and are not
//! redistributed with the repository; the UI offers to download missing ones from
//! media.thorlabs.com (each file's URL is listed below).

use engine::import::{Cell, thorlabs_coating};
use engine::scene::{TabulatedCoating, TabulatedKind};
use engine::tabcoat::{NEffOrigin, TabModel};
use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::RwLock;

const SA: &str = "https://media.thorlabs.com/globalassets/family-pages/sharedassets";
const CA: &str = "https://media.thorlabs.com/contentassets";

pub struct Entry {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    url: (&'static str, &'static str),
    kind: TabulatedKind,
    /// Catalogue metal for the Fresnel angle extrapolation of metal films.
    metal: Option<&'static str>,
    /// AOI for files that do not state it (deg), with the reason recorded in the source text.
    default_aoi: Option<(f64, &'static str)>,
}

use TabulatedKind::{Dielectric as D, Metal as M};

const V_NOTE: &str = "measurement AOI not stated in the file; tagged 0° (Thorlabs V-coat design AOI)";

pub const MANIFEST: &[Entry] = &[
    Entry { id: "thorlabs-a", label: "Thorlabs -A broadband AR (350–700 nm)", file: "a_broadband_ar-coating.xlsx", url: (SA, "a/a_/a_broadband_ar-coating.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-ab", label: "Thorlabs -AB broadband AR (400–1100 nm)", file: "ab_broadband_ar-coating.xlsx", url: (SA, "a/ab/ab_broadband_ar-coating.xlsx"), kind: D, metal: None, default_aoi: Some((8.0, "measurement AOI not stated in the file; tagged 8° like the sibling -A/-B/-C/-UV data")) },
    Entry { id: "thorlabs-b", label: "Thorlabs -B broadband AR (650–1050 nm)", file: "b_broadband_ar-coating.xlsx", url: (SA, "b/b_/b_broadband_ar-coating.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-c", label: "Thorlabs -C broadband AR (1050–1700 nm)", file: "c_broadband_ar-coating.xlsx", url: (SA, "c/c_/c_broadband_ar-coating.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-uv", label: "Thorlabs -UV broadband AR (245–400 nm)", file: "uvfs_uv_broadband_ar-coating.xlsx", url: (SA, "u/uv/uvfs_uv_broadband_ar-coating.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-v1064", label: "Thorlabs V-coat 1064 nm", file: "standard_1064nm_v_arc.xlsx", url: (SA, "s/st/standard_1064nm_v_arc.xlsx"), kind: D, metal: None, default_aoi: Some((0.0, V_NOTE)) },
    Entry { id: "thorlabs-v532", label: "Thorlabs V-coat 532 nm", file: "standard_532nm_v_arc.xlsx", url: (SA, "s/st/standard_532nm_v_arc.xlsx"), kind: D, metal: None, default_aoi: Some((0.0, V_NOTE)) },
    Entry { id: "thorlabs-vyag", label: "Thorlabs V-coat YAG (532 + 1064 nm)", file: "standard_yag_v_arc.xlsx", url: (SA, "s/st/standard_yag_v_arc.xlsx"), kind: D, metal: None, default_aoi: Some((0.0, V_NOTE)) },
    Entry { id: "thorlabs-k14", label: "Thorlabs -K14 Nd:YAG mirror (1047–1064 nm)", file: "nb1-k14_nb07-k14_raw_data.xlsx", url: (SA, "n/nb/nb1-k14_nb07-k14_raw_data.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-k13", label: "Thorlabs -K13 Nd:YAG mirror (532 + 1064 nm)", file: "nb1-k13_nb07-k13_raw_data.xlsx", url: (SA, "n/nb/nb1-k13_nb07-k13_raw_data.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-k12", label: "Thorlabs -K12 Nd:YAG mirror (524–532 nm)", file: "nb1-k12_nb07-k12_raw_data.xlsx", url: (SA, "n/nb/nb1-k12_nb07-k12_raw_data.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-k08", label: "Thorlabs -K08 Nd:YAG mirror (349–355 nm)", file: "nb1-k08_nb07-k08_raw_data.xlsx", url: (SA, "n/nb/nb1-k08_nb07-k08_raw_data.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-e02", label: "Thorlabs -E02 broadband dielectric mirror (400–750 nm)", file: "e02reflectiondata.xlsx", url: (SA, "e/e0/e02reflectiondata.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-e03", label: "Thorlabs -E03 broadband dielectric mirror (750–1100 nm)", file: "e03reflectiondata2.xlsx", url: (SA, "e/e0/e03reflectiondata2.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-p01", label: "Thorlabs -P01 protected silver", file: "thorlabs_protected_silver_coating.xlsx", url: (SA, "t/th/thorlabs_protected_silver_coating.xlsx"), kind: M, metal: Some("Silver"), default_aoi: None },
    Entry { id: "thorlabs-g01", label: "Thorlabs -G01 protected aluminium", file: "thorlabs_protected_aluminum_coating.xlsx", url: (SA, "t/th/thorlabs_protected_aluminum_coating.xlsx"), kind: M, metal: Some("Aluminium"), default_aoi: None },
    Entry { id: "thorlabs-f01", label: "Thorlabs -F01 UV-enhanced aluminium", file: "thorlabs_uv-enhanced_aluminum_coating.xlsx", url: (SA, "t/th/thorlabs_uv-enhanced_aluminum_coating.xlsx"), kind: M, metal: Some("Aluminium"), default_aoi: None },
    Entry { id: "thorlabs-hbsyx1", label: "Thorlabs HBSYx1 harmonic separator (R 1064, T 532), 45°", file: "hbsyx1_performance.xlsx", url: (CA, "010dcac08e634321a605c5cfab7acae3/hbsyx1_performance.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-hbsyx2", label: "Thorlabs HBSYx2 harmonic separator (R 532, T 1064), 45°", file: "hbsyx2_performance.xlsx", url: (CA, "556fad54865849a4a9040ea04b064122/hbsyx2_performance.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-hbsyx3", label: "Thorlabs HBSYx3 harmonic separator (R 355, T 532/1064), 45°", file: "hbsyx3_performance.xlsx", url: (CA, "2ef04bf9ad2d42eca6a51d37092033ae/hbsyx3_performance.xlsx"), kind: D, metal: None, default_aoi: None },
    Entry { id: "thorlabs-hbsyx34", label: "Thorlabs HBSYx34 harmonic separator (R 266/355, T 532/1064), 45°", file: "hbsyx34_performance.xlsx", url: (CA, "93f8545ddc7a4c39895f4632b3b77c5a/hbsyx34_performance.xlsx"), kind: D, metal: None, default_aoi: None },
];

#[derive(Serialize, Clone)]
pub struct Info {
    pub id: String,
    pub label: String,
    pub kind: TabulatedKind,
    pub aoi_range_deg: [f64; 2],
    pub wl_range_nm: [f64; 2],
    /// [s, p] effective index and how it was obtained ("fitted" | "assumed")
    pub n_eff: [f64; 2],
    pub n_eff_origin: [String; 2],
    /// Why a fitted n_eff was rejected, per polarisation.
    pub n_eff_note: [Option<String>; 2],
    pub source: String,
}

struct Loaded {
    info: Info,
    data: TabulatedCoating,
}

#[derive(Default)]
struct Library {
    loaded: Vec<Loaded>,
    missing: Vec<String>,
    errors: Vec<String>,
}

static LIB: RwLock<Option<Library>> = RwLock::new(None);

pub fn dir() -> PathBuf {
    let d = std::env::var("COATINGS_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../thorlabs/coatings"));
    // tidy "server/../thorlabs" when the folder exists
    d.canonicalize().unwrap_or(d)
}

// ---------------------------------------------------------------- minimal .xlsx reader

fn col_index(r: &str) -> usize {
    let mut n = 0usize;
    for ch in r.chars().take_while(|c| c.is_ascii_alphabetic()) {
        n = n * 26 + (ch.to_ascii_uppercase() as usize - 'A' as usize + 1);
    }
    n.saturating_sub(1)
}

fn zip_text(z: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Result<String, String> {
    let mut f = z.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut s = String::new();
    f.read_to_string(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Read all worksheets of an .xlsx as rows of cells (shared and inline strings, numbers).
pub fn read_xlsx(path: &Path) -> Result<Vec<(String, Vec<Vec<Cell>>)>, String> {
    let f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let mut shared: Vec<String> = vec![];
    if let Ok(s) = zip_text(&mut z, "xl/sharedStrings.xml") {
        let d = roxmltree::Document::parse(&s).map_err(|e| e.to_string())?;
        for si in d.root_element().children().filter(|n| n.has_tag_name("si")) {
            shared.push(si.descendants().filter(|n| n.has_tag_name("t")).filter_map(|n| n.text()).collect());
        }
    }
    let wb = zip_text(&mut z, "xl/workbook.xml")?;
    let rels = zip_text(&mut z, "xl/_rels/workbook.xml.rels")?;
    let wb = roxmltree::Document::parse(&wb).map_err(|e| e.to_string())?;
    let rels = roxmltree::Document::parse(&rels).map_err(|e| e.to_string())?;
    let rel_ns = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut out = vec![];
    for sh in wb.descendants().filter(|n| n.has_tag_name("sheet")) {
        let name = sh.attribute("name").unwrap_or("").to_string();
        let Some(rid) = sh.attribute((rel_ns, "id")) else { continue };
        let Some(target) = rels.descendants().find(|n| n.attribute("Id") == Some(rid)).and_then(|n| n.attribute("Target")) else { continue };
        let t = target.trim_start_matches('/');
        let path = if t.starts_with("xl/") { t.to_string() } else { format!("xl/{t}") };
        let xml = zip_text(&mut z, &path)?;
        let d = roxmltree::Document::parse(&xml).map_err(|e| e.to_string())?;
        let mut rows: Vec<Vec<Cell>> = vec![];
        for row in d.descendants().filter(|n| n.has_tag_name("row")) {
            let mut cells: Vec<Cell> = vec![];
            for c in row.children().filter(|n| n.has_tag_name("c")) {
                let col = col_index(c.attribute("r").unwrap_or("A"));
                let v = c.children().find(|n| n.has_tag_name("v")).and_then(|n| n.text());
                let cell = match (c.attribute("t"), v) {
                    (Some("s"), Some(v)) => v.parse::<usize>().ok().and_then(|i| shared.get(i)).map(|s| Cell::Text(s.clone())),
                    (Some("inlineStr"), _) => Some(Cell::Text(c.descendants().filter(|n| n.has_tag_name("t")).filter_map(|n| n.text()).collect())),
                    (Some("str"), Some(v)) => Some(Cell::Text(v.to_string())),
                    (_, Some(v)) => v.trim().parse::<f64>().ok().map(Cell::Num).or_else(|| Some(Cell::Text(v.to_string()))),
                    _ => None,
                };
                if let Some(cell) = cell {
                    if cells.len() <= col {
                        cells.resize(col + 1, Cell::Text(String::new()));
                    }
                    cells[col] = cell;
                }
            }
            rows.push(cells);
        }
        out.push((name, rows));
    }
    Ok(out)
}

// ---------------------------------------------------------------- library

fn load_one(e: &Entry, path: &Path) -> Result<Loaded, String> {
    let sheets = read_xlsx(path)?;
    let mut source = format!("Thorlabs product raw data ({}), {}/{}", e.file, e.url.0, e.url.1);
    if let Some((_, why)) = e.default_aoi {
        source.push_str(&format!("; {why}"));
    }
    let mut data = thorlabs_coating(e.label, &source, e.kind, &sheets, e.default_aoi.map(|d| d.0))?;
    data.fresnel_metal = e.metal.map(String::from);
    let m = TabModel::new(&data, e.metal.and_then(engine::material::find))?;
    let is_metal = e.kind == TabulatedKind::Metal;
    let origin = |o: NEffOrigin| match o {
        _ if is_metal => "not used (metal: Fresnel extrapolation)",
        NEffOrigin::Fitted => "fitted",
        NEffOrigin::Assumed => "assumed",
        NEffOrigin::User => "user",
    }
    .to_string();
    Ok(Loaded {
        info: Info {
            id: e.id.into(),
            label: e.label.into(),
            kind: e.kind,
            aoi_range_deg: m.aoi_range_deg,
            wl_range_nm: m.wl_range_nm,
            n_eff: m.n_eff,
            n_eff_origin: [origin(m.n_eff_origin[0]), origin(m.n_eff_origin[1])],
            n_eff_note: m.fit_note.clone(),
            source,
        },
        data,
    })
}

pub fn scan() {
    let d = dir();
    let mut lib = Library::default();
    for e in MANIFEST {
        let p = d.join(e.file);
        if !p.exists() {
            lib.missing.push(e.file.into());
            continue;
        }
        match load_one(e, &p) {
            Ok(l) => lib.loaded.push(l),
            Err(err) => lib.errors.push(format!("{}: {err}", e.file)),
        }
    }
    for err in &lib.errors {
        eprintln!("coating library: {err}");
    }
    println!("coating library: {} loaded, {} missing, {} unreadable ({})", lib.loaded.len(), lib.missing.len(), lib.errors.len(), d.display());
    *LIB.write().unwrap() = Some(lib);
}

pub fn status() -> serde_json::Value {
    let g = LIB.read().unwrap();
    let lib = g.as_ref().expect("scanned at start-up");
    let missing_bytes: Vec<&Entry> = MANIFEST.iter().filter(|e| lib.missing.iter().any(|m| m == e.file)).collect();
    serde_json::json!({
        "dir": dir().display().to_string(),
        "coatings": lib.loaded.iter().map(|l| &l.info).collect::<Vec<_>>(),
        "missing": missing_bytes.iter().map(|e| serde_json::json!({ "file": e.file, "label": e.label, "url": format!("{}/{}", e.url.0, e.url.1) })).collect::<Vec<_>>(),
        "errors": lib.errors,
    })
}

pub fn get(id: &str) -> Option<TabulatedCoating> {
    LIB.read().unwrap().as_ref()?.loaded.iter().find(|l| l.info.id == id).map(|l| l.data.clone())
}

/// Download every missing manifest file into the library folder, then rescan.
pub fn download_missing() -> Result<serde_json::Value, String> {
    let d = dir();
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let missing: Vec<&Entry> = {
        let g = LIB.read().unwrap();
        let lib = g.as_ref().unwrap();
        MANIFEST.iter().filter(|e| lib.missing.iter().any(|m| m == e.file)).collect()
    };
    let mut failed = vec![];
    for e in missing {
        let url = format!("{}/{}", e.url.0, e.url.1);
        let res = ureq::get(&url).header("User-Agent", "optic-sim").call().map_err(|x| x.to_string()).and_then(|mut r| r.body_mut().with_config().limit(20 * 1024 * 1024).read_to_vec().map_err(|x| x.to_string()));
        match res {
            // xlsx files are zip archives ("PK")
            Ok(bytes) if bytes.starts_with(b"PK") => {
                let tmp = d.join(format!("{}.part", e.file));
                std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, d.join(e.file))).map_err(|x| x.to_string())?;
            }
            Ok(_) => failed.push(format!("{}: not a spreadsheet", e.file)),
            Err(x) => failed.push(format!("{}: {x}", e.file)),
        }
    }
    scan();
    let mut s = status();
    s["failed"] = serde_json::json!(failed);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses every manifest file that is present (vendor data; skipped when absent).
    #[test]
    fn library_files_parse() {
        let d = dir();
        let mut n = 0;
        for e in MANIFEST {
            let p = d.join(e.file);
            if !p.exists() {
                eprintln!("skip {} (not downloaded)", e.file);
                continue;
            }
            let l = match load_one(e, &p) {
                Ok(l) => l,
                Err(err) => panic!("{}: {err}", e.file),
            };
            let i = &l.info;
            let curves: Vec<String> = l.data.curves.iter().map(|c| format!("{:?}@{}°[{:.0}–{:.0}]{}", c.pol, c.aoi_deg, c.wl_nm[0], c.wl_nm.last().unwrap(), if c.t.is_some() { "+T" } else { "" })).collect();
            if let Ok(m) = TabModel::new(&l.data, e.metal.and_then(engine::material::find)) {
                for (q, f) in m.fit.iter().enumerate() {
                    if let Some(f) = f {
                        eprintln!("   fit {} n={:.3} rms={:.4} rms_noshift={:.4} span={:.3} bound={}", ["s", "p"][q], f.n, f.rms, f.rms_no_shift, f.r_span, f.at_bound);
                    }
                }
            }
            eprintln!("{:<16} aoi {:?} λ {:.0}–{:.0} n_eff {:.3}/{:.3} ({}/{}) | {}", e.id, i.aoi_range_deg, i.wl_range_nm[0], i.wl_range_nm[1], i.n_eff[0], i.n_eff[1], i.n_eff_origin[0], i.n_eff_origin[1], curves.join(" "));
            n += 1;
        }
        eprintln!("{n} coating files parsed");
    }
}
