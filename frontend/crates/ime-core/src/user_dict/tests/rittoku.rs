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

/// 単語のファイルが替わった直後に読めなくても、前の単語を使い続け、読めるようになったら読み直す（元の 6aa742c7。空の辞書を覚えたままだった）
#[test]
fn a_file_that_cannot_be_read_does_not_empty_the_dictionary() {
    let dir = std::env::temp_dir().join(format!("rittoku-user-dict-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("user_dictionary.txt");
    let stamp = || std::fs::metadata(&p).ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    std::fs::write(&p, "かさ\t笠\t名詞\n").unwrap();
    let first = read_again(p.clone(), stamp(), None);
    assert_eq!(first.2.words("かさ"), list(&["笠"]));
    // UTF-8 でない（読めない）物に替わった
    std::fs::write(&p, [0x82u8, 0xa9, 0x82, 0xb3, b'\t', 0x8a, 0x7d]).unwrap();
    let kept = read_again(p.clone(), stamp(), Some(first.clone()));
    assert_eq!(kept.2.words("かさ"), list(&["笠"]), "前の単語のまま");
    assert_ne!(kept.1, stamp(), "次に使うときに、また読む");
    // 起きてすぐ読めなかったときも、読めたことにしない
    let none = read_again(p.clone(), stamp(), None);
    assert!(none.2.words("かさ").is_empty());
    assert_ne!(none.1, stamp());
    #[cfg(windows)]
    {
        // ほかのプログラムがつかんでいる間
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::write(&p, "かさ\t傘\t名詞\nほし\t星\t名詞\n").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&p).unwrap();
        let kept = read_again(p.clone(), stamp(), Some(kept.clone()));
        assert_eq!(kept.2.words("かさ"), list(&["笠"]));
        drop(held);
        assert_eq!(read_again(p.clone(), stamp(), Some(kept)).2.words("ほし"), list(&["星"]));
    }
    // 消したときは空にする
    std::fs::remove_file(&p).unwrap();
    assert!(read_again(p.clone(), None, Some(first)).2.words("かさ").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
