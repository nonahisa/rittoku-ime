// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

fn column(left: i32, top: i32, chars: i32) -> Rect {
    Rect { left, top, right: left + 20, bottom: top + 20 * chars }
}

/// 六徳 IME：縦書きの変換中の字（縦に長い）は、行（列）に重ならないよう、列の左に（入らなければ右に）置く。IME-F-38
#[test]
fn a_vertical_composition_gets_the_window_beside_its_column() {
    assert!(looks_vertical(column(1000, 100, 3)));
    assert!(!looks_vertical(column(1000, 100, 1)), "1字は横書きと見分けられない（下に置く）");
    assert!(!looks_vertical(caret(100, 200)), "細いカーソルの形は縦書きにしない");
    assert!(!looks_vertical(Rect { left: 100, top: 200, right: 400, bottom: 220 }), "横に長い");
    assert!(!looks_vertical(Rect::default()));
    // 左に入る
    assert_eq!(place_beside(column(1000, 100, 3), 300, 400, WORK, 4), (696, 100));
    // 左に入らなければ右に
    assert_eq!(place_beside(column(200, 100, 3), 300, 400, WORK, 4), (224, 100));
    // どちらにも入らなければ、広い方で画面の中に
    let narrow = Rect { right: 500, ..WORK };
    assert_eq!(place_beside(column(150, 100, 3), 400, 400, narrow, 4), (100, 100), "右の方が広い");
    // 下の端では、上へずらして画面の中に
    assert_eq!(place_beside(column(1000, 900, 3), 300, 400, WORK, 4), (696, 640));
    // place_by_shape：縦なら横に、横なら下に
    assert_eq!(place_by_shape(column(1000, 100, 3), 300, 400, WORK, 4), (696, 100));
    assert_eq!(place_by_shape(caret(100, 200), 300, 400, WORK, 4), place(caret(100, 200), 300, 400, WORK, 4));
}

/// rittoku：変換中の字の形から書く向き。1字・細いカーソルは分からない
#[test]
fn the_writing_direction_comes_from_the_composition_shape() {
    assert_eq!(writing_direction(column(1000, 100, 3)), Some(true));
    assert_eq!(writing_direction(Rect { left: 100, top: 200, right: 400, bottom: 220 }), Some(false));
    assert_eq!(writing_direction(column(1000, 100, 1)), None, "1字");
    assert_eq!(writing_direction(caret(100, 200)), None, "細いカーソル");
    assert_eq!(writing_direction(Rect::default()), None);
}

/// 窓の確かめで見た形：ローマ字の最初の1打（半角1字）は 幅14・高さ29（作者のふだんの欄では 幅15・高さ30）で、
/// 形だけ見ると縦に長い。これを縦書きと決めて、横書きの欄で記号の隣の数字が効かなかった。字数を見て、1字のうちは決めない。
/// 横書きの4字は 幅74・高さ29
#[test]
fn one_half_width_char_does_not_decide_the_writing_direction() {
    let shape = |w: i32, h: i32| Rect { left: 100, top: 200, right: 100 + w, bottom: 200 + h };
    assert_eq!(writing_direction_of(shape(14, 29), 1), None, "半角1字（試しの Chrome）");
    assert_eq!(writing_direction_of(shape(15, 30), 1), None, "半角1字（作者のふだんの欄）");
    assert_eq!(writing_direction_of(shape(74, 29), 4), Some(false), "横書きの4字");
    // 字数が増えても形が1字ぶんのまま（カーソルの形を返すアプリ）なら、縦と決めない
    assert_eq!(writing_direction_of(shape(14, 29), 2), None);
    assert_eq!(writing_direction_of(shape(14, 29), 3), None);
    assert_eq!(writing_direction_of(shape(14, 29), 6), None);
    // 縦書き：3字から、字数ぶんの高さがあるときだけ
    assert_eq!(writing_direction_of(column(1000, 100, 3), 3), Some(true));
    assert_eq!(writing_direction_of(column(1000, 100, 7), 7), Some(true));
    assert_eq!(writing_direction_of(column(1000, 100, 2), 2), None, "2字ではまだ決めない");
    assert_eq!(writing_direction_of(column(1000, 100, 1), 1), None);
    assert_eq!(writing_direction_of(Rect::default(), 5), None);
}

/// 統合の縦書きの原稿エディターで見た形：4字で 幅35・高さ16。横書きの4字（幅77・高さ35）と比がほぼ同じで、
/// 形では分けられず、縦書きでも「50％オフ」が1番目に出た。アプリが縦書きと答えたら、形より先に使う
#[test]
fn the_apps_word_for_vertical_writing_comes_before_the_shape() {
    let shape = |w: i32, h: i32| Rect { left: 100, top: 200, right: 100 + w, bottom: 200 + h };
    assert_eq!(writing_direction_with(Some(true), shape(35, 16), 4), Some(true), "縦書きの原稿エディター");
    assert_eq!(writing_direction_with(Some(true), shape(35, 9), 1), Some(true), "1字のうちでも、答えがあれば決める");
    assert_eq!(writing_direction_with(Some(false), shape(77, 35), 4), Some(false), "横書きの原稿エディター");
    // 答えない・縦でないと答えるアプリでは、今までどおり形で見る
    assert_eq!(writing_direction_with(None, shape(77, 35), 4), Some(false));
    assert_eq!(writing_direction_with(None, shape(14, 29), 1), None);
    assert_eq!(writing_direction_with(Some(false), shape(14, 29), 1), None);
    assert_eq!(writing_direction_with(Some(false), column(1000, 100, 3), 3), Some(true));
}

/// 括弧の対の矢印：1字・カーソルの形で、縦書きの原稿エディターと横書きの欄を見分ける
#[test]
fn one_char_or_a_caret_tells_the_writing_direction() {
    for (w, h) in [(35, 16), (35, 19)] {
        assert_eq!(direction_of_one(w, h), Some(true), "縦書き {w}x{h}");
    }
    for (w, h) in [(19, 35), (14, 29), (15, 30), (1, 35), (0, 20)] {
        assert_eq!(direction_of_one(w, h), Some(false), "横書き {w}x{h}");
    }
    for (w, h) in [(0, 0), (0, 1), (0, 2), (1, 1), (20, 20), (18, 20), (-5, -5)] {
        assert_eq!(direction_of_one(w, h), None, "分からない {w}x{h}");
    }
}

/// 閉じカッコの後ろへ出る矢印：1字では決まらない真四角の字を、並んだ2字の形で見分ける（31×29 は Chrome の欄で測った値）
#[test]
fn two_chars_tell_the_direction_a_square_one_cannot() {
    assert_eq!(direction_of_one(31, 29), None);
    for (w, h) in [(62, 29), (60, 29), (46, 29), (600, 58)] {
        assert_eq!(direction_of_two(w, h), Some(false), "横書き {w}x{h}");
    }
    // 縦に長いのは、縦書きか、横書きの折り返し（31×73）か見分けられない
    for (w, h) in [(0, 0), (0, 29), (31, 29), (40, 29), (62, 58), (-5, 20), (31, 73), (29, 62), (62, 400)] {
        assert_eq!(direction_of_two(w, h), None, "分からない {w}x{h}");
    }
}

/// 2字を測るのは、1字で決まらず、閉じカッコの後ろへ出るときだけ
#[test]
fn two_chars_are_measured_only_when_one_cannot_tell_and_the_caret_steps_out() {
    let chrome = || direction_of_two(62, 29);
    assert_eq!(direction_of_head(direction_of_one(31, 29), true, chrome), Some(false), "Chrome の欄で、変換中の閉じカッコ");
    assert_eq!(direction_of_head(direction_of_one(31, 29), false, || unreachable!()), None, "足した閉じカッコの手前へ戻る");
    assert_eq!(direction_of_head(direction_of_one(37, 23), true, || unreachable!()), Some(true), "縦書きの原稿エディター");
    assert_eq!(direction_of_head(direction_of_one(23, 37), true, || unreachable!()), Some(false), "横書きの原稿エディター");
}
