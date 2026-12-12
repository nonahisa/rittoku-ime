// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;

/// 六徳 IME：変換中の字の形が縦書きらしいか（2字ぶん以上縦に長く、カーソルの細い形ではない）。
/// アプリは書く向きを知らせないことが多いので、形で見る。1字のうちは見分けず横書きとして扱う
pub fn looks_vertical(r: Rect) -> bool {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    w >= 8 && h >= w * 2
}

/// rittoku：変換中の字の形から書く向き（Some(true) 縦・Some(false) 横・None 分からない：1字だけ・細いカーソル）。
/// 記号の隣の数字を縦書きでは切るのに使う
pub fn writing_direction(r: Rect) -> Option<bool> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if looks_vertical(r) {
        Some(true)
    } else if h >= 8 && w >= h * 2 {
        Some(false)
    } else {
        None
    }
}

/// rittoku：`writing_direction` に、変換中に見せている字の数 `chars` を足した形。
/// 半角1字の形（幅14・高さ29）は縦に長いので、形だけで決めると横書きの欄を縦書きと見誤った（窓の確かめの `direction:` の記録で見た）。
/// - 1字のうちは決めない
/// - 横：前と同じ（幅が高さの2倍以上）
/// - 縦：3字から、幅の2倍以上の高さがあり、高さが字数ぶん（字数×幅の9割）以上のときだけ。
///   字数が増えても形が1字ぶんのまま（カーソルの形を返すアプリ）なら決めない
pub fn writing_direction_of(r: Rect, chars: usize) -> Option<bool> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if chars <= 1 {
        None
    } else if h >= 8 && w >= h * 2 {
        Some(false)
    } else if chars >= 3 && w >= 8 && h >= w * 2 && (h as i64) * 10 >= (chars as i64) * (w as i64) * 9 {
        Some(true)
    } else {
        None
    }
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

/// rittoku：書く向き。アプリの答え（`app`：縦書きか。答えないアプリは None）が縦書きなら、それを先に使う。
/// ほかは形で見る（縦書きの欄でも「縦でない」と答えるアプリがあるかもしれないので、Some(false) だけでは決めない）
pub fn writing_direction_with(app: Option<bool>, r: Rect, chars: usize) -> Option<bool> {
    if app == Some(true) {
        Some(true)
    } else {
        writing_direction_of(r, chars)
    }
}
