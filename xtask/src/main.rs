//! xtask — build-time tooling for phonenumbers-rs.
//!
//! * `cargo run -p xtask -- sync-metadata` — parse the vendored libphonenumber
//!   XML / prefix datasets and regenerate the static tables in
//!   `crates/pn-metadata/src/generated/`.
//! * `cargo run -p xtask -- verify-metadata` — regenerate into a scratch
//!   directory and fail if the checked-in tables differ (CI gate).
//! * `cargo run -p xtask -- dump-metadata [--out DIR]` — emit JSON dumps of
//!   the parsed model for the python parity checker
//!   (`tools/check_vs_upstream.py`).

mod dump;
mod gen;
mod gen2;
mod geo;
mod lut;
mod model;
mod xml;

use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn read(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("cannot read {}: {e}", p.display()))
}

struct Artifacts {
    files: Vec<(String, String)>, // (relative path under generated/, content)
    lut_drops: usize,
}

fn generate(vendor: &Path) -> Result<Artifacts, String> {
    geo::self_check();
    let lib = vendor.join("libphonenumber");
    let version = geo::vendor_version(vendor);

    let main_xml = read(&lib.join("PhoneNumberMetadata.xml"))?;
    let testing_xml = read(&lib.join("PhoneNumberMetadataForTesting.xml"))?;
    let short_xml = read(&lib.join("ShortNumberMetadata.xml"))?;
    let alt_xml = read(&lib.join("PhoneNumberAlternateFormats.xml"))?;

    let main = xml::parse_metadata_file(&main_xml, false, false)?;
    let testing = xml::parse_metadata_file(&testing_xml, false, false)?;
    let short = xml::parse_metadata_file(&short_xml, true, false)?;
    let alt = xml::parse_alt_formats(&alt_xml)?;

    let mut files = Vec::new();
    let mut lut_drops = 0usize;
    let (regions_mod, drops) =
        gen::gen_regions_module(&main.regions, "REGIONS", "REGION_INDEX", "main metadata");
    lut_drops += drops;
    files.push(("regions.rs".into(), regions_mod));
    let (testing_mod, drops) = gen2::gen_testing_module(&testing.regions);
    lut_drops += drops;
    files.push(("testing.rs".into(), testing_mod));
    let (short_mod, drops) = gen2::gen_short_module(&short.regions);
    lut_drops += drops;
    files.push(("short.rs".into(), short_mod));
    files.push(("alt.rs".into(), gen2::gen_alt_module(&alt)));
    files.push(("maps.rs".into(), gen2::gen_maps_module(&main.regions)));
    let (geo_module, _) = geo::gen_geo_module(vendor)?;
    files.push(("geo.rs".into(), geo_module));
    files.push((
        "version.rs".into(),
        // python-phonenumbers publishes `__version__ = "9.0.44"` (no `v`).
        gen2::gen_version_module(version.trim_start_matches('v')),
    ));

    let mod_rs = "//! Generated static metadata — see `xtask sync-metadata`.\n\
                  #![allow(dead_code, clippy::all)]\n\
                  pub mod alt;\n\
                  pub mod geo;\n\
                  pub mod maps;\n\
                  pub mod regions;\n\
                  pub mod short;\n\
                  pub mod testing;\n\
                  pub mod version;\n";
    files.push(("mod.rs".into(), mod_rs.into()));
    Ok(Artifacts { files, lut_drops })
}

fn write_artifacts(dir: &Path, arts: &Artifacts) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    for (name, content) in &arts.files {
        std::fs::write(dir.join(name), content).map_err(|e| format!("write {name}: {e}"))?;
    }
    Ok(())
}

fn run() -> Result<(), String> {
    let root = workspace_root();
    let vendor = root.join("vendor");
    let generated = root.join("crates/pn-metadata/src/generated");

    let cmd = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "sync-metadata".into());
    match cmd.as_str() {
        "sync-metadata" => {
            let arts = generate(&vendor)?;
            write_artifacts(&generated, &arts)?;
            println!(
                "generated {} files in {} (metadata version {}, lut validation drops: {})",
                arts.files.len(),
                generated.display(),
                geo::vendor_version(&vendor),
                arts.lut_drops
            );
            Ok(())
        }
        "verify-metadata" => {
            let arts = generate(&vendor)?;
            let mut stale = Vec::new();
            for (name, content) in &arts.files {
                let path = generated.join(name);
                match std::fs::read_to_string(&path) {
                    Ok(existing) if &existing == content => {}
                    _ => stale.push(name.clone()),
                }
            }
            if stale.is_empty() {
                println!("generated metadata is up to date");
                Ok(())
            } else {
                Err(format!(
                    "generated metadata out of date: {}",
                    stale.join(", ")
                ))
            }
        }
        "dump-metadata" => {
            let out = {
                let mut args = std::env::args().skip(2);
                match args.next().as_deref() {
                    Some("--out") => PathBuf::from(args.next().ok_or("missing --out dir")?),
                    _ => root.join("target/metadata-dump"),
                }
            };
            let lib = vendor.join("libphonenumber");
            let main = xml::parse_metadata_file(
                &read(&lib.join("PhoneNumberMetadata.xml"))?,
                false,
                false,
            )?;
            let testing = xml::parse_metadata_file(
                &read(&lib.join("PhoneNumberMetadataForTesting.xml"))?,
                false,
                false,
            )?;
            let short = xml::parse_metadata_file(
                &read(&lib.join("ShortNumberMetadata.xml"))?,
                true,
                false,
            )?;
            let alt = xml::parse_alt_formats(&read(&lib.join("PhoneNumberAlternateFormats.xml"))?)?;
            dump::dump_all(&out, &main, &testing, &short, &alt)?;
            geo::dump_geo_json(&vendor, &out)?;
            println!("wrote dumps to {}", out.display());
            Ok(())
        }
        other => Err(format!(
            "unknown command {other:?} (sync-metadata | verify-metadata | dump-metadata)"
        )),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
