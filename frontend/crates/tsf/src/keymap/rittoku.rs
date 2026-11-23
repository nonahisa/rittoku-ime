// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// オリジナルIME（IME-F-08）：変換中に押したら、変換中の字を確定してからアプリへ渡すキー。
/// 統合小説執筆環境の原稿エディターのキー：Ctrl+Alt+（字）・Ctrl+/・F8・Shift+F8・Alt+↑↓・Ctrl+F・Ctrl+S、と Ctrl+T。
/// ほかの Ctrl のキー（Ctrl+C・Ctrl+Z など）は今までどおり
pub fn commits_before_passing(vk: u32, m: Mods) -> bool {
    const MODIFIERS: &[u32] = &[0x10, 0x11, 0x12, 0x14, 0x5B, 0x5C, 0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5];
    if m.win || MODIFIERS.contains(&vk) {
        return false;
    }
    match (m.ctrl, m.alt) {
        (true, true) => true,
        (true, false) => matches!(vk, 0xBF | 0x46 | 0x53 | 0x54), // / F S T
        (false, true) => matches!(vk, 0x26 | 0x28),               // ↑ ↓
        (false, false) => vk == 0x77,                             // F8・Shift+F8
    }
}
