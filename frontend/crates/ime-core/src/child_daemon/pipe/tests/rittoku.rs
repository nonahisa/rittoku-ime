// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// Rittoku IME：外で起こすのは Rittoku IME のエンジンだけ（起こし役の口を持つ）。試しはパッケージの外で動く
#[test]
fn only_rittoku_engines_are_started_outside_the_package() {
    assert!(launches_outside(Path::new(r"C:\x\rittoku-ime\rittoku-ime-core.exe")));
    assert!(launches_outside(Path::new(r"C:\x\novel-ime\novel-ime-core.exe")));
    assert!(!launches_outside(Path::new(r"C:\x\setsuna-ime\setsuna-engine.exe")));
    assert!(!win::in_package());
}
