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

/// rittoku：1字ぶんの形、またはカーソルの形（`w`・`h`）から書く向き。括弧の対の矢印に使う。
/// Chromium は、1字では横書きは縦に長い形（19×35）、縦書きは横に長い形（35×16）を返す（〜12 の窓の記録。
/// 縦書きの原稿エディターは、アプリの答えは横書き）。カーソルは、横書きでは幅0・行の高さ、縦書きのふつうの欄では幅0・高さ1〜2 で、
/// 縦書きは決まらない（Chromium のソースから。窓ではまだ）。真四角に近いときと小さすぎるときは決めない
pub fn direction_of_one(w: i32, h: i32) -> Option<bool> {
    let (w, h) = (w.max(0) as i64, h.max(0) as i64);
    if w.max(h) < 8 {
        None
    } else if w * 5 >= h * 6 {
        Some(true)
    } else if h * 5 >= w * 6 {
        Some(false)
    } else {
        None
    }
}

/// rittoku：並んだ2字の形から書く向き。横に長いときだけ横書きと決める。
/// 縦に長くても縦書きとは決めない：狭い欄で2字目が次の行の頭へ折り返すと、横書きでも縦に長くなり（31×73 など）、↓ で違う行へ飛ぶ。
/// Chrome のふつうの欄は、全角の1字を 31×29 と返し、1字では決まらない（0.12.6 の窓の確かめ）。1.5 倍に届かなければ決めない
pub fn direction_of_two(w: i32, h: i32) -> Option<bool> {
    let (w, h) = (w.max(0) as i64, h.max(0) as i64);
    if w.min(h) < 8 {
        None
    } else if w * 2 >= h * 3 {
        Some(false)
    } else {
        None
    }
}

/// rittoku：変換中の字の書く向き。先頭の1字（`one`）で決まればそれを使い、決まらないときは、閉じカッコの後ろへ出るとき（`stepping`）だけ
/// 先頭の2字（`two`）を測る。足した閉じカッコの手前へ戻る矢印は、今までどおり1字だけで見る
pub fn direction_of_head(one: Option<bool>, stepping: bool, two: impl FnOnce() -> Option<bool>) -> Option<bool> {
    if one.is_some() || !stepping { one } else { two() }
}
