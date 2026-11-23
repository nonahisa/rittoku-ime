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
