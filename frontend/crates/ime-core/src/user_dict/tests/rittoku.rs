// rittoku: Rittoku IME で足した試し（構造の整理 2.1 で元の tests から移した。中身は替えていない）
use super::*;

/// オリジナルIME（IME-F-22）：統合小説執筆環境の「IME辞書出力」（novel-ai-assistant の `formatDictionary`・`encodeDictionary`）の
/// MS-IME 形（BOM 付き UTF-16LE・3列・CRLF・末尾も改行）と Google 形（UTF-8・4列目に作品名：解説）を、設定のアプリと同じ
/// 読み方で読み、書き出した件数と同じ件数になり、読めない行が無いこと。読みには長音符・ゝ を含める。語は作り物
#[test]
fn reads_the_novel_assistants_dictionary_exports() {
    let rows = [("ゆずき", "柚葵", "人名"), ("あるてぃーな", "アルティーナ", "人名"), ("こゝのへ", "九重", "地名"), ("ほしよみのぎ", "星詠みの儀", "名詞")];
    let msime: String = rows.iter().map(|(r, w, p)| format!("{r}	{w}	{p}
")).collect();
    let mut bytes = vec![0xFF, 0xFE];
    for u in msime.encode_utf16() {
        bytes.extend(u.to_le_bytes());
    }
    // 設定のアプリは BOM を見て UTF-16LE で読む（web/index.html の dict_file）
    let units: Vec<u16> = bytes[2..].chunks(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let (e, skipped) = parse(&String::from_utf16(&units).unwrap());
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(e.len(), rows.len());
    assert_eq!((e[1].reading.as_str(), e[1].word.as_str(), e[1].pos.as_str()), ("あるてぃーな", "アルティーナ", "人名"));
    let google: String = rows.iter().map(|(r, w, p)| format!("{r}	{w}	{p}	作品A：主人公の妹
")).collect();
    let (e, skipped) = parse(&google);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(e.len(), rows.len());
    assert_eq!(e[0].comment, "作品A：主人公の妹");
    assert_eq!(e[2].reading, "こゝのへ");
}
