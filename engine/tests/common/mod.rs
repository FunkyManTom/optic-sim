//! Shared test helpers.

/// Read a Thorlabs Zemax fixture from `tests/data`. The vendor files are not part of the
/// repository; if one is missing, the panic message says where to download it.
#[allow(dead_code)]
pub fn zmx_fixture(file: &str) -> Vec<u8> {
    let path = format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| {
        let part = file.trim_end_matches(".zmx").trim_end_matches("-Zemax-ZMX");
        panic!(
            "\n\nMissing test fixture {file} ({e}).\n\
             The Thorlabs Zemax files are not included in the repository. To run this test:\n\
             1. Open https://www.thorlabs.com/item/{part}\n\
             2. Download the Zemax file for {part} (Documents / CAD & Zemax downloads; may be inside {part}-Documents.zip)\n\
             3. Save it as {path}\n\n"
        )
    })
}
