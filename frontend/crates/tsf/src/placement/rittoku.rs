// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// 六徳 IME：変換中の字の形が縦書きらしいか（2字ぶん以上縦に長く、カーソルの細い形ではない）。
/// アプリは書く向きを知らせないことが多いので、形で見る。1字のうちは見分けず横書きとして扱う
pub fn looks_vertical(r: Rect) -> bool {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    w >= 8 && h >= w * 2
}

/// 六徳 IME：縦書きの変換中の字の横に置く（列の左、入らなければ右。どちらにも入らなければ広い方で画面の中に）。
/// 縦は列の上端に合わせ、画面の下を越えれば上へずらす（IME-F-38：行に重ならない側）
pub fn place_beside(caret: Rect, width: i32, height: i32, work: Rect, gap: i32) -> (i32, i32) {
    let left = caret.left - gap - width;
    let right = caret.right + gap;
    let x = if left >= work.left {
        left
    } else if right + width <= work.right {
        right
    } else if caret.left - work.left >= work.right - caret.right {
        work.left
    } else {
        (work.right - width).max(work.left)
    };
    let y = caret.top.min(work.bottom - height).max(work.top);
    (x, y)
}

/// 形で選ぶ：縦書きらしければ横に（`place_beside`）、ほかは下に（`place`）
pub fn place_by_shape(caret: Rect, width: i32, height: i32, work: Rect, gap: i32) -> (i32, i32) {
    if looks_vertical(caret) {
        place_beside(caret, width, height, work, gap)
    } else {
        place(caret, width, height, work, gap)
    }
}
