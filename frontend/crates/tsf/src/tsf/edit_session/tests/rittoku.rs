// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

#[test]
fn the_start_note_has_only_numbers() {
    assert_eq!(
        start_note(Some((12, 0)), Some((12, 0)), Some(40)),
        "composition start acp=12+0 sel=12+0 doc_end=40"
    );
    // 文書の末尾に入るときは目印をつける（空の文書は末尾と言わない）
    assert_eq!(
        start_note(Some((40, 0)), Some((12, 0)), Some(40)),
        "composition start acp=40+0 sel=12+0 doc_end=40 at_doc_end"
    );
    assert_eq!(
        start_note(Some((0, 0)), None, Some(0)),
        "composition start acp=0+0 sel=? doc_end=0"
    );
    assert_eq!(start_note(None, None, None), "composition start acp=? sel=? doc_end=?");
}
