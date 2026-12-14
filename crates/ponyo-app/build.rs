use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// 构建时从 workspace 全部 .rs 源码收集字形，写入 OUT_DIR/glyphs.txt。
/// 保证界面文案（含 display_name、日志、提示）用到的中文都在内嵌子集里。
fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace = manifest.parent().and_then(Path::parent).unwrap_or(&manifest).to_path_buf();
    let mut chars = BTreeSet::new();
    collect_rs(&workspace.join("crates"), &mut chars);
    let text: String = chars.into_iter().collect();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let _ = std::fs::write(out.join("glyphs.txt"), text);
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../ponyo-core/src");
    println!("cargo:rerun-if-changed=../ponyo-platform/src");
}

fn collect_rs(dir: &Path, out: &mut BTreeSet<char>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n == "target") { continue; }
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            if let Ok(s) = std::fs::read_to_string(&p) {
                out.extend(s.chars().filter(|c| !c.is_ascii_control()));
            }
        }
    }
}
