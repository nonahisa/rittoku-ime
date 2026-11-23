// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// Rittoku IME：起こし役の口（`--launch-program-outside`）を持つエンジンか（Rittoku IME のエンジン。名前で見る）
pub(crate) fn launches_outside(exe: &Path) -> bool {
    let name = exe
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    ["rittoku-ime-core", "rittoku-core", "novel-ime-core"].contains(&name.as_str())
}
