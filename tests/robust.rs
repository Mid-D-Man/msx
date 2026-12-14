// tests/robust.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/binary-format.md, section "Golden files"
// ============================================================================
//! A damaged file must give an error, never a panic and never a huge
//! allocation. Each golden file is cut short, has bytes overwritten and has
//! four bytes set to extreme values, thousands of times with a fixed seed. The
//! `v4` files are uncompressed and exercise the scene reader. The `legacy`
//! files are compressed and exercise the decompressor, which is not yet safe
//! on damaged input, so that test only runs on request.

use std::collections::BTreeSet;
use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Mutex;

/// Where each panic happened, for the failure message.
static PANICS: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

fn files(sub: &str) -> Vec<(String, Vec<u8>)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden").join(sub);
    let mut out: Vec<(String, Vec<u8>)> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "msxb"))
        .map(|p| (p.file_stem().unwrap().to_string_lossy().to_string(), fs::read(&p).unwrap()))
        .collect();
    out.sort();
    assert!(out.len() >= 40);
    out
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn check(data: &[u8]) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = msx::decode(data);
    }));
}

fn damage_and_report(sub: &str) {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let what = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        PANICS.lock().unwrap().insert(format!("{place}: {what}"));
    }));
    PANICS.lock().unwrap().clear();
    damage(sub);
    std::panic::set_hook(hook);
    let found = PANICS.lock().unwrap().clone();
    assert!(found.is_empty(), "decode panicked on a damaged {sub} file at:\n{}", found.into_iter().collect::<Vec<_>>().join("\n"));
}

#[test]
fn damaged_uncompressed_files_never_panic() {
    damage_and_report("v4");
}

// Open gap: the MBFA decompressor panics on some cut files and tries to
// allocate gigabytes for some damaged lengths. Run it with
// `cargo test --test robust -- --ignored` to see the failures.
#[test]
#[ignore = "mbfa panics and over allocates on damaged input"]
fn damaged_compressed_files_never_panic() {
    damage_and_report("legacy");
}

fn damage(sub: &str) {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for (_, original) in files(sub) {
        // Every cut point of the first 200 bytes, then random ones.
        for cut in (0..original.len().min(200)).chain((0..60).map(|_| rng.below(original.len()))) {
            check(&original[..cut]);
        }
        for _round in 0..150 {
            let mut data = original.clone();
            for _ in 0..1 + rng.below(4) {
                let at = 32 + rng.below(data.len().saturating_sub(32));
                if at < data.len() {
                    data[at] = rng.next() as u8;
                }
            }
            check(&data);
        }
        // Four bytes set to a huge number: a length or a count, wherever one sits.
        for round in 0..150 {
            let mut data = original.clone();
            let at = 32 + rng.below(data.len().saturating_sub(36));
            let value = [0xFFFF_FFFFu32, 0x7FFF_FFFF, 0x0100_0000, 0x0001_0000][round % 4];
            if at + 4 <= data.len() {
                data[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            check(&data);
        }
    }
}
