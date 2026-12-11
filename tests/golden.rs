// tests/golden.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/binary-format.md, section "Golden files"
// ============================================================================
//! The 1.0 freeze. `tests/golden/source` holds copies of the examples as they
//! were at the freeze, `legacy` what the version 2 and 3 writers made of
//! them (compressed), and `v4` what the 1.0 writer makes (uncompressed). A
//! reader keeps decoding every file to the scene its source parses to, and
//! the writer keeps writing the v4 bytes. `MSX_BLESS=1` rewrites the v4 files
//! after a deliberate format change.

use std::fs;
use std::path::{Path, PathBuf};

use msx::{compile, decode, parse_scene, render};

fn golden() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn sources() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = fs::read_dir(golden().join("source"))
        .expect("tests/golden/source")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "msx"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().to_string(), fs::read_to_string(&p).unwrap()))
        .collect();
    out.sort();
    assert!(out.len() >= 40, "found only {} golden sources", out.len());
    out
}

fn svg_of(source: &str, name: &str) -> String {
    let scene = parse_scene(source).unwrap_or_else(|e| panic!("{name}: parse failed: {e}"));
    normalise(&render(&scene))
}

fn normalise(svg: &str) -> String {
    svg.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn version_2_and_3_files_still_decode_to_their_source() {
    for (name, source) in sources() {
        let data = read(&golden().join("legacy").join(format!("{name}.msxb")));
        assert!(matches!(data[4], 2 | 3), "{name}: legacy file has version {}", data[4]);
        let scene = decode(&data).unwrap_or_else(|e| panic!("{name}: decode failed: {e}"));
        assert_eq!(normalise(&render(&scene)), svg_of(&source, &name), "{name}: the legacy file decodes to a different scene");
    }
}

#[test]
fn the_writer_keeps_writing_the_version_4_bytes() {
    let bless = std::env::var_os("MSX_BLESS").is_some();
    let dir = golden().join("v4");
    if bless {
        fs::create_dir_all(&dir).unwrap();
    }
    for (name, source) in sources() {
        let scene = parse_scene(&source).unwrap_or_else(|e| panic!("{name}: parse failed: {e}"));
        let data = compile(&scene, false).unwrap_or_else(|e| panic!("{name}: compile failed: {e}"));
        let path = dir.join(format!("{name}.msxb"));
        if bless {
            fs::write(&path, &data).unwrap();
            continue;
        }
        let want = read(&path);
        assert!(
            data == want,
            "{name}: the writer no longer writes the frozen version 4 bytes. A deliberate format change \
             needs a new version (see docs/format-spec.md, \"Records and versioning\"), then MSX_BLESS=1."
        );
    }
}

#[test]
fn version_4_files_decode_to_their_source() {
    for (name, source) in sources() {
        let data = read(&golden().join("v4").join(format!("{name}.msxb")));
        assert_eq!(data[4], 4, "{name}");
        let (scene, skipped) = msx_binary::decode_reporting(&data).unwrap_or_else(|e| panic!("{name}: decode failed: {e}"));
        assert!(skipped.is_empty(), "{name}: {skipped:?}");
        assert_eq!(normalise(&render(&scene)), svg_of(&source, &name), "{name}: the v4 file decodes to a different scene");
    }
}
