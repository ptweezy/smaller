//! Real files: CORPUS names files or folders, with spaces in between.
use crate::compress::check;
use crate::util::check::FORMATS;
use crate::util::harness::all_cases;
use crate::util::native::Settings;
use crate::util::subject;
use std::path::{Path, PathBuf};

fn files_in(path: &Path, files: &mut Vec<PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<_> = path.read_dir().unwrap().map(|e| e.unwrap().path()).collect();
        entries.sort();
        entries.iter().for_each(|p| files_in(p, files));
    } else {
        files.push(path.into());
    }
}

#[test]
#[ignore = "needs CORPUS"]
fn files() {
    let mut files = Vec::new();
    std::env::var("CORPUS")
        .expect("CORPUS isn't set")
        .split_whitespace()
        .for_each(|p| files_in(p.as_ref(), &mut files));
    all_cases(files.len() as u64, |t| {
        let plain = std::fs::read(&files[t.case as usize]).unwrap();
        for part in plain.chunks(16 << 20) {
            let format = t.rng.pick(&FORMATS);
            for level in subject::levels() {
                check(t, format, level, part, 2);
            }
            for level in 1..=9 {
                let set = Settings { level, strategy: 0, mem: 8, window_bits: 15 };
                let Some(zlib) = &t.zlib else { break };
                let stream = zlib.compress(format, set, &[(part, 0)]);
                t.check_valid(format, &stream, part);
            }
            for i in 0..t.judges.len() {
                for level in t.judges[i].levels.clone() {
                    let format = if t.judges[i].supports(format) { format } else { FORMATS[0] };
                    // Some compressors take minutes for more.
                    let at = t.rng.below(part.len());
                    let piece = &part[at..part.len().min(at + 300_000)];
                    if let Some(stream) = t.judges[i].compress(format, level, piece) {
                        t.check_valid(format, &stream, piece);
                    }
                }
            }
        }
    });
}
