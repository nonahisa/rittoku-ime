//! 読み込むもの：作品辞書・台詞の語・登録した語・ジャンル・方言・同音語の組・カタカナ英語・学習。
//! どれも試しの画面の server.py と同じファイルを同じ形で読み書きする（試しの画面と学習を分け合える）。

use crate::text::{all_hira, clen, has_kanji_or_kata, is_hira, is_kata};
use crate::{hira, paths};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// 作った順を保つ（表記, 読み）の並び。Python の dict と同じく、同じ表記を入れ直すと場所はそのままで読みだけ替わる。
pub type Terms = Vec<(String, String)>;

pub fn put(t: &mut Terms, k: &str, v: &str) {
    match t.iter_mut().find(|(a, _)| a == k) {
        Some(e) => e.1 = v.to_string(),
        None => t.push((k.to_string(), v.to_string())),
    }
}
fn set_default(t: &mut Terms, k: &str, v: &str) {
    if !t.iter().any(|(a, _)| a == k) {
        t.push((k.to_string(), v.to_string()));
    }
}

/// ファイルが読めなかった訳。書き直す前の読みでは「無い」（`Ok(None)`）と必ず分ける：
/// 分けないと、一度読めなかっただけで空から始め、いまの1語だけで全部を上書きする（Windows版のセッションの指摘）
#[derive(Debug)]
pub(crate) enum Unread {
    /// あるのに、いま読めない（ほかのプロセスが開いているなど）。次に読めることがある
    Busy(std::io::Error),
    /// 中身が JSON でない（空のファイルも）
    Broken,
}
impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unread::Busy(e) => write!(f, "現在読み込めない（{e}）"),
            Unread::Broken => write!(f, "破損している（JSON として読み込めない）"),
        }
    }
}

/// 中身のバイト。無ければ `Ok(None)`。ほかのプロセスが掴んでいるだけのことがあるので、少し待って読み直す
pub(crate) fn read_bytes(p: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let mut left = 4;
    loop {
        match fs::read(p) {
            Ok(b) => return Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) if left == 0 => return Err(e),
            Err(_) => {
                left -= 1;
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    }
}
/// JSON のファイル：無ければ `Ok(None)`
pub(crate) fn read_strict(p: &Path) -> Result<Option<Value>, Unread> {
    match read_bytes(p).map_err(Unread::Busy)? {
        None => Ok(None),
        Some(b) => serde_json::from_slice(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).map(Some).map_err(|_| Unread::Broken),
    }
}
/// 見るだけの読み（書き直しには使わない）
fn read_json(p: &Path) -> Option<Value> {
    read_strict(p).ok().flatten()
}
/// 書き直すために読む、組（{…}）のファイルと、壊れていたか。機械が書くものだけに使う：壊れていたら、写しを脇へ残して空から始める。
/// 元のファイルは、呼ぶ側が書けたときに初めて替わる（書けなければ、次もまた「壊れている」から始められる）。いま読めないだけなら Err（呼ぶ側は書かない）
fn read_map_to_write(p: &Path) -> anyhow::Result<(Map<String, Value>, bool)> {
    match read_strict(p) {
        Ok(None) => Ok((Map::new(), false)),
        Ok(Some(Value::Object(o))) => Ok((o, false)),
        Err(e @ Unread::Busy(_)) => Err(anyhow::anyhow!("{e}")),
        Ok(Some(_)) | Err(Unread::Broken) => {
            set_aside(p)?;
            Ok((Map::new(), true))
        }
    }
}
/// 壊れたファイルの写しを `<名前>.壊れた-<時刻>` に残す（拡張子が替わるので、どこからも読まれない）
fn set_aside(p: &Path) -> std::io::Result<()> {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    fs::copy(p, p.with_file_name(format!("{name}.壊れた-{}", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f"))))?;
    eprintln!("[novel-ime-core] 壊れたファイルを脇へ残した");
    Ok(())
}

/// 学習・登録した語を「読んで、足して、全部を書く」あいだ持つロック（エンジンが2つ起きているとき、片方の1語が消えないように）。
/// 半秒待っても取れなければ、持たずに進む（打つのを止めない）。落とすと外れる。入れ子にしない
pub(crate) struct WriteLock {
    #[allow(dead_code)]
    file: Option<fs::File>,
    busy: bool,
}
pub(crate) fn write_lock() -> WriteLock {
    lock_in(&paths::learn_dir())
}
impl WriteLock {
    /// 取れているか（`write_lock` は、取れなくても進むための印を返す）
    fn held(&self) -> bool {
        self.file.is_some()
    }
    /// ほかのエンジンが持っていて取れなかったか（ロックの仕組みが使えない置き場では false）
    pub(crate) fn busy(&self) -> bool {
        self.busy
    }
}
/// `dir` の中の `書く.lock` を取る（決まりは `write_lock` と同じ）
pub(crate) fn lock_in(dir: &Path) -> WriteLock {
    let _ = fs::create_dir_all(dir);
    lock_tries(&dir.join("書く.lock"), 50)
}
/// 待たずに1回だけ試す
pub(crate) fn write_lock_now() -> WriteLock {
    lock_tries(&paths::learn_dir().join("書く.lock"), 1)
}
/// フロントエンドの行を取り込むあいだのロック（待たずに1回だけ）。書くロックとは別：書くのがふさがっていても、取り込んで待たせておける
fn take_in_lock() -> WriteLock {
    lock_tries(&paths::learn_dir().join("取り込み.lock"), 1)
}
pub(crate) fn lock_tries(path: &Path, tries: usize) -> WriteLock {
    let Ok(f) = fs::OpenOptions::new().create(true).truncate(false).write(true).open(path) else { return WriteLock { file: None, busy: false } };
    let mut busy = false;
    for i in 0..tries {
        match f.try_lock() {
            Ok(()) => return WriteLock { file: Some(f), busy: false },
            Err(e) => busy = matches!(e, fs::TryLockError::WouldBlock),
        }
        if i + 1 < tries {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    WriteLock { file: None, busy }
}
/// フォルダーの *.json（OS が返す順。Python の glob と同じ）
fn jsons(dir: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json") {
                v.push(p);
            }
        }
    }
    v
}
fn is_mob(j: &Value) -> bool {
    j.get("isMob").is_some_and(|v| v.as_bool().unwrap_or(false) || v.as_i64().unwrap_or(0) != 0)
}
pub fn safe_name(work: &str) -> String {
    let w = if work.is_empty() { "共通" } else { work };
    w.chars().map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c }).collect()
}

/// 作品の一覧（設定のフォルダーがあるもの。テスト・実験は外す）
pub fn works() -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(paths::novel())
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().join("設定").is_dir())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|w| !w.contains("テスト") && !w.contains("実験"))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// 設定資料の読みを、打つときの形に：ひらがなにし、繰り返しの印は前の字に開く（かねこみすゞ → かねこみすず）。
/// 統合は「ゝ」「ゞ」をかなとして書くが、キーでは前の字をもう一度打つ
pub fn typed_reading(s: &str) -> String {
    const PLAIN: &str = "かきくけこさしすせそたちつてとはひふへほう";
    const VOICED: &str = "がぎぐげござじずぜぞだぢづでどばびぶべぼゔ";
    let swap = |c: char, from: &str, to: &str| from.chars().position(|x| x == c).and_then(|i| to.chars().nth(i));
    let mut out = String::new();
    for c in hira(s.trim()).chars() {
        let last = out.chars().next_back();
        out.push(match (c, last) {
            ('ゝ' | 'ヽ', Some(l)) => swap(l, VOICED, PLAIN).unwrap_or(l),
            ('ゞ' | 'ヾ', Some(l)) => swap(l, PLAIN, VOICED).unwrap_or(l),
            _ => c,
        });
    }
    out
}

/// 作品辞書：設定資料の名前と読み（2字以上・読みがかな）
pub fn work_terms(work: &str) -> Terms {
    work_terms_in(&paths::novel().join(work))
}

/// 作品辞書：作品のフォルダー（`dir`）の設定資料から
pub fn work_terms_in(dir: &Path) -> Terms {
    let mut t = Terms::new();
    let base = dir.join("設定");
    for kind in ["characters", "locations", "organizations", "abilities", "world"] {
        for f in jsons(&base.join(kind)) {
            let Some(j) = read_json(&f) else { continue };
            if is_mob(&j) {
                continue;
            }
            if let (Some(name), Some(rd)) = (j.get("name").and_then(Value::as_str), j.get("reading").and_then(Value::as_str)) {
                let rd = typed_reading(rd);
                if clen(name) >= 2 && all_hira(&rd) {
                    put(&mut t, name, &rd);
                }
            }
        }
    }
    t
}

fn kana_quote_ok(q: &str) -> bool {
    // [ァ-ヶーぁ-ゖっッ！？]{2,}
    clen(q) >= 2 && q.chars().all(|c| is_kata(c) || c == 'ー' || is_hira(c) || c == '！' || c == '？')
}

/// 核向けの辞書の1行目（六徳 IME への改名のあとの名前も読む）
pub fn dict_head(h: &str) -> bool {
    let h = h.trim_start_matches('\u{feff}').trim_end();
    ["#ime-dictionary v1", "#novel-ime-dictionary v1", "#rittoku-dictionary v1"].iter().any(|x| h.starts_with(x))
}

/// 統合が書き出す核向けの辞書（`.aiwriter/exports/ime/novel-ime.tsv`。計画 3.5）。1行目の印が無い・読めないときは None。
/// 列は 表記・読み・種類・本体の名前。表記2字以上・読みがかな・どちらも64字までの行だけを使い、ほかは数えて捨てる
pub fn dict_terms(p: &Path) -> Option<(Terms, usize)> {
    let b = fs::read(p).ok()?;
    let s = String::from_utf8(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b).to_vec()).ok()?;
    let mut lines = s.lines();
    if !dict_head(lines.next()?) {
        return None;
    }
    let (mut t, mut bad) = (Terms::new(), 0usize);
    for l in lines {
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
        // 本文でよく使う語（種類 frequent）は設定資料の語に混ぜない（`dict_frequent` で弱く使う）
        if f.get(2).is_some_and(|k| k.trim() == FREQUENT) {
            continue;
        }
        let (name, rd) = (f.first().copied().unwrap_or("").trim(), typed_reading(f.get(1).copied().unwrap_or("")));
        if clen(name) >= 2 && clen(name) <= 64 && clen(&rd) <= 64 && all_hira(&rd) {
            put(&mut t, name, &rd);
        } else {
            bad += 1;
        }
    }
    Some((t, bad))
}

/// 読みの無い用語（統合が `#noreading` で始まる行で渡す。列は 表記・種類・本体の名前・本文に出る回数。前のエンジンは `#` の行を読まない。
/// D0246）。語でない見出しを外したあとの（表記, 回数）。種類 world は、世界観のうち分類が「用語」でない項目
/// 2つ目は同じ辞書の人物の行（用語の読みを推すとき、名前の所はその読みにする）。辞書がいま読めなければ None
pub fn dict_noreading(p: &Path) -> Option<(Vec<(String, u64)>, Terms)> {
    let s = fs::read_to_string(p).ok()?;
    if !s.lines().next().is_some_and(dict_head) {
        return Some((vec![], vec![]));
    }
    let mut out: Vec<(String, u64)> = vec![];
    for l in s.lines() {
        let f: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
        if f[0] != "#noreading" || f.len() < 5 {
            continue;
        }
        let (name, kind, n) = (f[1].trim(), f[2].trim(), f[4].trim().parse::<u64>().unwrap_or(0));
        if n == 0 || !(2..=64).contains(&clen(name)) || kind == "world" && (n < 3 || name.contains('の')) || out.iter().any(|(a, _)| a == name) {
            continue;
        }
        out.push((name.to_string(), n));
    }
    let people = s.lines().map(|l| l.split('\t').collect::<Vec<_>>()).filter(|f| f.len() > 2 && f[2] == "character" && !f[0].starts_with('#')).map(|f| (f[0].to_string(), typed_reading(f[1]))).filter(|(_, r)| all_hira(r)).collect();
    Some((out, people))
}
/// 作品の本文（同じ読みの別の語が本文によく出るかを数えるため。メモリーに持つだけ）
pub fn body_text(dir: &Path) -> String {
    const MAX: u64 = 30 << 20;
    let (mut out, mut left, mut todo) = (String::new(), MAX, vec![dir.to_path_buf()]);
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().to_string());
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if !name.starts_with('.') && name != "設定" && name != "資料" {
                    todo.push(p);
                }
            } else if (name.ends_with(".txt") || name.ends_with(".md")) && m.len() <= left {
                left -= m.len();
                out.push_str(&String::from_utf8_lossy(&fs::read(&p).unwrap_or_default()));
                out.push('\n');
            }
        }
    }
    out
}
/// `body` に `word` が出る回数。漢字1字は、ほかの漢字と続かない所だけ（「桜」に「桜井」を数えない）。
/// ひらがな2字までは、ほかの語の中にいくらでもあって数えられないので、いちばん多いとみなす
pub fn count_word(body: &str, word: &str) -> u64 {
    let kanji = |c: Option<char>| c.is_some_and(|c| ('一'..='鿿').contains(&c) || c == '々');
    let n = clen(word);
    if n == 0 || n <= 2 && all_hira(word) {
        return u64::MAX;
    }
    if n > 1 || !kanji(word.chars().next()) {
        return body.matches(word).count() as u64;
    }
    body.match_indices(word).filter(|(i, _)| !kanji(body[..*i].chars().next_back()) && !kanji(body[i + word.len()..].chars().next())).count() as u64
}

/// 統合が足す「本文でよく使う語」の種類（欄の名前は統合と合わせる）
pub const FREQUENT: &str = "frequent";

/// 同じ辞書の「本文でよく使う語」（種類 `FREQUENT`。5列目は回数、無くてもよい）。同じ読みに表記が2つ以上あるときは、
/// 回数が6割以上の表記だけ（回数が無い・並ぶときは、その読みは使わない。作者が両方書く語を片方へ寄せない）
pub fn dict_frequent(p: &Path) -> Terms {
    let Ok(b) = fs::read(p) else { return vec![] };
    let Ok(s) = String::from_utf8(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b).to_vec()) else { return vec![] };
    let mut lines = s.lines();
    if !lines.next().is_some_and(dict_head) {
        return vec![];
    }
    let mut by: Vec<(String, Vec<(String, f64)>)> = vec![];
    for l in lines {
        let f: Vec<&str> = l.trim_end_matches('\r').split('\t').collect();
        if f.get(2).map(|k| k.trim()) != Some(FREQUENT) {
            continue;
        }
        let (name, rd) = (f[0].trim().to_string(), typed_reading(f.get(1).copied().unwrap_or("")));
        if !(clen(&name) >= 2 && clen(&name) <= 64 && clen(&rd) <= 64 && all_hira(&rd)) || name == rd {
            continue;
        }
        let n = f.get(4).and_then(|x| x.trim().parse::<f64>().ok()).unwrap_or(0.0);
        match by.iter_mut().find(|(r, _)| *r == rd) {
            Some((_, v)) => v.push((name, n)),
            None => by.push((rd, vec![(name, n)])),
        }
    }
    let mut out = Terms::new();
    for (rd, v) in by {
        let tot: f64 = v.iter().map(|x| x.1).sum();
        let pick = if v.len() == 1 { Some(&v[0]) } else { v.iter().find(|x| tot > 0.0 && x.1 / tot >= 0.6) };
        if let Some((name, _)) = pick {
            put(&mut out, name, &rd);
        }
    }
    out
}

/// 台詞の語：一人称（カタカナを含むかな書き）と、話し方の欄の「」の中のかなだけの言い回し
pub fn speech_terms(work: &str) -> Terms {
    speech_terms_in(&paths::novel().join(work))
}

/// 台詞の語：作品のフォルダー（`dir`）の設定資料から
pub fn speech_terms_in(dir: &Path) -> Terms {
    let mut t = Terms::new();
    for f in jsons(&dir.join("設定").join("characters")) {
        let Some(j) = read_json(&f) else { continue };
        if is_mob(&j) {
            continue;
        }
        let fp = j.get("firstPerson");
        let mut fps: Vec<Value> = vec![];
        match fp {
            Some(Value::String(_)) => fps.push(fp.unwrap().clone()),
            Some(Value::Object(o)) => {
                fps.push(o.get("default").cloned().unwrap_or(Value::Null));
                if let Some(Value::Array(a)) = o.get("variants") {
                    fps.extend(a.iter().cloned());
                }
            }
            _ => {}
        }
        for x in fps {
            let s = match &x {
                Value::String(s) => Some(s.clone()),
                Value::Object(o) => o.get("value").or_else(|| o.get("text")).and_then(Value::as_str).map(String::from),
                _ => None,
            };
            if let Some(s) = s {
                let ok = clen(&s) >= 2 && s.chars().all(|c| is_kata(c) || c == 'ー' || is_hira(c)) && s.chars().any(is_kata);
                if ok {
                    set_default(&mut t, &s, &hira(&s));
                }
            }
        }
        let ss = j.get("speechStyle").and_then(Value::as_str).unwrap_or("");
        // 「([^「」]{2,12})」
        let cs: Vec<char> = ss.chars().collect();
        let mut i = 0;
        while i < cs.len() {
            if cs[i] == '「' {
                if let Some(k) = cs[i + 1..].iter().position(|&c| c == '「' || c == '」') {
                    let end = i + 1 + k;
                    if cs[end] == '」' && (2..=12).contains(&k) {
                        let q: String = cs[i + 1..end].iter().collect::<String>().replace(['〜', '～', '…'], "");
                        if kana_quote_ok(&q) && clen(&hira(&q)) >= 2 {
                            set_default(&mut t, &q, &hira(&q).replace(['！', '？'], ""));
                        }
                        i = end + 1;
                        continue;
                    }
                    i = end;
                    continue;
                }
            }
            i += 1;
        }
    }
    t
}

pub fn words_path(work: &str) -> PathBuf {
    paths::words_dir().join(format!("{}.json", safe_name(work)))
}
/// その場で登録した語
/// 自分の機械のファイルに、ほかの機械で登録した・外した語を当てる（同じ語は、いちばん新しい出来事が勝つ。新しいのが自分の出来事ならファイルのまま）
pub fn user_words(work: &str) -> Terms {
    let mut t: Terms = match read_json(&words_path(work)) {
        Some(Value::Object(m)) => m.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect(),
        _ => vec![],
    };
    let evs = crate::record::word_events(work);
    if evs.is_empty() {
        return t;
    }
    let me = crate::record::machine_id();
    let mut last: Vec<(String, &Value)> = vec![];
    for v in &evs {
        let k = v["書き方"].as_str().unwrap_or("").to_string();
        match last.iter_mut().find(|(a, _)| *a == k) {
            Some(e) => e.1 = v,
            None => last.push((k, v)),
        }
    }
    for (k, v) in last {
        if v["dev"] == me.as_str() {
            continue;
        }
        let r = v["読み"].as_str().unwrap_or("");
        if v["op"] == "登録" {
            put(&mut t, &k, r);
        } else {
            t.retain(|(a, b)| !(*a == k && b == r));
        }
    }
    t
}
/// 登録する。同じ語をもう一度送ると外す。戻りは足したか
pub fn toggle_word(work: &str, text: &str, reading: &str) -> anyhow::Result<bool> {
    let reading = hira(reading);
    anyhow::ensure!(!text.is_empty() && all_hira(&reading), "読みはかなで");
    // 画面から1回ずつ頼まれる物なので、打つときより長く待つ。それでも取れなければ、もう片方の語を消さないように断る
    let lock = lock_tries(&paths::learn_dir().join("書く.lock"), 300);
    anyhow::ensure!(!lock.busy(), "別の登録を処理中のため、登録を中止しました。しばらく待ってから、もう一度登録してください");
    // 作者が手で直すこともあるファイルなので、読めない・壊れているときは触らずに断る
    let mut d = match read_strict(&words_path(work)) {
        Ok(None) => Map::new(),
        Ok(Some(Value::Object(m))) => m,
        Ok(Some(_)) => anyhow::bail!("登録した単語のファイル（{}.json）の形式が正しくないため、登録を中止しました", safe_name(work)),
        Err(e) => anyhow::bail!("登録した単語のファイル（{}.json）が{e}ため、登録を中止しました", safe_name(work)),
    };
    // ほかの機械で登録した語（ファイルには無い）を外すときも、外したと記録する
    let shown = user_words(work).iter().any(|(w, r)| w == text && *r == reading);
    let own = d.get(text).and_then(Value::as_str).map(str::to_string);
    // 自分のファイルに残っていても、ほかの機械で外していれば見えていない。そのときは登録し直す（外すと数えると、2回押さないと戻らない）
    let added = if shown {
        // 外すのは、この読みで登録した分だけ（別の読みで登録してある自分の分は残す）
        if own.as_deref() == Some(reading.as_str()) {
            d.shift_remove(text);
        }
        false
    } else {
        // このファイルは1つの字に読みを1つだけ持つ。別の読みで足すと前の読みが黙って消えるので、書かずに断る（点検）。
        // 断るのは、別の読みがいま一覧に見えているとき（ほかの機械の登録も）。ほかの機械で外した語は見えず、断ると外しようが無い
        if let Some((_, o)) = user_words(work).iter().find(|(w, _)| w == text) {
            anyhow::bail!("この単語は、別の読み（{o}）ですでに登録されています。変更する場合は、先にその登録を解除してください");
        }
        d.insert(text.to_string(), Value::String(reading.clone()));
        true
    };
    write_atomic(&words_path(work), &serde_json::to_string_pretty(&Value::Object(d))?)?;
    let kept = crate::record::append(if added { "登録" } else { "外した" }, work, &reading, text, None);
    // ほかの機械で登録した・外した語は、自分の出来事を記録に書けて初めて替わる。自分のファイルの分は、書けなくても替わっている
    if user_words(work).iter().any(|(w, r)| w == text && *r == reading) != added {
                kept.map_err(|e| anyhow::anyhow!("記録に書き込めなかったため、{}（{e}）", if added { "登録できませんでした" } else { "登録を解除できませんでした" }))?;
    }
    Ok(added)
}

/// 仮のファイルへ書き、ディスクへ流し切ってから名前を替える（停電で空のファイルが残らないように）。
/// 仮の名前は1回ごとに違う（エンジンが2つでも混ざらない）
pub(crate) fn write_atomic(p: &Path, s: &str) -> anyhow::Result<()> {
    write_atomic_if(p, s, || true)
}
/// `ok`：置き替える直前にもう一度見る。false なら書かずに Err
fn write_atomic_if(p: &Path, s: &str, ok: impl Fn() -> bool) -> anyhow::Result<()> {
    use std::io::Write;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(d) = p.parent() {
        fs::create_dir_all(d)?;
    }
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let tmp = p.with_file_name(format!("{name}.{}-{}.tmp", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let put = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(s.as_bytes())?;
        f.sync_all()?;
        drop(f);
        let mut left = 4;
        loop {
            if !ok() {
                return Err(std::io::Error::other("書き込みの途中で条件が変わったため、中止しました"));
            }
            match fs::rename(&tmp, p) {
                Err(_) if left > 0 => {
                    left -= 1;
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                r => return r,
            }
        }
    };
    let r = put();
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(r?)
}

fn tsv_rows(p: &Path) -> Vec<Vec<String>> {
    fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .map(|l| l.trim_end_matches('\r').split('\t').map(String::from).collect())
        .collect()
}
fn names_in(dir: &Path, ext: &str) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(ext).map(String::from))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}
pub fn genres() -> Vec<String> {
    names_in(&paths::genre_dir(), ".tsv")
}
pub fn dialects() -> Vec<String> {
    names_in(&paths::dialect_dir(), ".tsv")
}
/// ジャンルの語（読み<TAB>表記）
pub fn genre_terms(g: &str) -> Terms {
    let mut t = Terms::new();
    if g.is_empty() {
        return t;
    }
    for p in tsv_rows(&paths::genre_dir().join(format!("{g}.tsv"))) {
        if p.len() >= 2 {
            put(&mut t, &p[1], &p[0]);
        }
    }
    t
}
/// 方言：語と、語尾（長いものから）
pub fn dialect_terms(name: &str) -> (Terms, Vec<(String, String)>) {
    let (mut w, mut e) = (Terms::new(), vec![]);
    if name.is_empty() {
        return (w, e);
    }
    for q in tsv_rows(&paths::dialect_dir().join(format!("{name}.tsv"))) {
        if q.len() >= 3 && q[2] == "語尾" {
            e.push((q[0].clone(), q[1].clone()));
        } else if q.len() >= 2 {
            put(&mut w, &q[1], &q[0]);
        }
    }
    e.sort_by_key(|x| std::cmp::Reverse(clen(&x.0)));
    (w, e)
}
/// 同音語の組：組ごとに（語, 短い意味）
pub fn homophones() -> Vec<Vec<(String, String)>> {
    tsv_rows(&paths::homo_tsv())
        .into_iter()
        .map(|q| {
            q[1..]
                .iter()
                .filter_map(|x| x.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())))
                .collect()
        })
        .collect()
}
/// カタカナ英語の表（カタカナ → 英語の綴りの並び）
pub fn kata_en() -> HashMap<String, Vec<String>> {
    let mut m = HashMap::new();
    if let Some(Value::Object(o)) = read_json(&paths::kata_en()) {
        for (k, v) in o {
            let list = v
                .as_array()
                .map(|a| a.iter().filter_map(|x| x.get("英語").and_then(Value::as_str).map(String::from)).collect())
                .unwrap_or_default();
            m.insert(k, list);
        }
    }
    m
}

/// 学習（確定した書き方を数える。作品ごと。試しの画面と同じファイル）。
/// `whole`・`words` は、自分の機械の分（ファイル）に、ほかの機械の「選んだ」（`record::foreign`）を足したもの。ファイルへ書くのは自分の分だけ
pub struct Learn {
    path: PathBuf,
    work: String,
    own_whole: Map<String, Value>,
    own_words: Map<String, Value>,
    /// 1回だけ選んだ書き方（読み → {書き方: 1}）。まだ効かせず、もう1回選んだら2回分を `whole` へ移す
    /// （D0233「どの変換も2回で覚える」。それまでに覚えた分は、1回でもそのまま効く）
    once: Map<String, Value>,
    /// 1回だけ選んだ語のつながり（`words` と同じ鍵）。文が違っても、同じ読みと書き方の語を2回選んだら `words` へ移す
    once_words: Map<String, Value>,
    pub whole: Map<String, Value>,
    pub words: Map<String, Value>,
    /// `words` から渡した文章の分を除いたもの（作者が選んだ分だけ。`words_dict` の元）
    chosen_words: Map<String, Value>,
    /// 渡した文章から覚えた分だけ（重みを掛けたもの。`text_dict` の元）
    text_words: Map<String, Value>,
    /// 読んだときの、学習を消した印（`record::cleared_stamp`）。書く前に替わっていたら書かない
    pub(crate) cleared: Option<u64>,
    /// 渡した文章から覚えたファイル（`textlearn`）の、読んだときの印
    pub text_stamp: u64,
}

/// 1回だけの控え（`once`・`once_words`）に残す読みの数
const ONCE_MAX: usize = 3000;

fn first_max(g: &Map<String, Value>) -> Option<(&String, f64)> {
    let mut best: Option<(&String, f64)> = None;
    for (k, v) in g {
        let n = v.as_f64().unwrap_or(0.0);
        if best.is_none_or(|(_, b)| n > b) {
            best = Some((k, n));
        }
    }
    best
}

/// 記録の「語」の欄：[[読み, 書き方], …]
fn pairs_of(v: &Value) -> Vec<(String, String)> {
    v.as_array().map(|a| a.iter().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string()))).collect()).unwrap_or_default()
}

impl Learn {
    pub fn load(work: &str) -> Self {
        Self::of(work, read_json(&Self::path_of(work)))
    }
    fn path_of(work: &str) -> PathBuf {
        paths::learn_dir().join(format!("{}.json", safe_name(work)))
    }
    /// 足して書く前の読み直し。いま読めないときは Err（書かない）。壊れていたら脇へ残し、自分の足し書きの記録から組み直す
    pub fn load_to_write(work: &str) -> anyhow::Result<Self> {
        let path = Self::path_of(work);
        let stamp = crate::record::cleared_stamp();
        anyhow::ensure!(stamp.is_some(), "学習を削除した記録を読み込めません");
        let gone = crate::record::cleared()?;
        let (o, lost) = read_map_to_write(&path)?;
        let mut l = Self::of(work, Some(Value::Object(o)));
        l.cleared = stamp;
        if lost {
            let al = uid_aliases();
            for v in gone.chosen(crate::record::own()).iter().filter(|v| same_work(&v["作品"], work, &al)) {
                let ws = pairs_of(&v["語"]);
                l.bump_own(v["読み"].as_str().unwrap_or(""), v["書き方"].as_str().unwrap_or(""), &ws, 1);
            }
        }
        Ok(l)
    }
    fn of(work: &str, file: Option<Value>) -> Self {
        let path = Self::path_of(work);
        let (mut whole, mut words, mut once, mut once_words) = (Map::new(), Map::new(), Map::new(), Map::new());
        if let Some(Value::Object(mut o)) = file {
            if let Some(Value::Object(w)) = o.remove("whole") {
                whole = w;
            }
            if let Some(Value::Object(w)) = o.remove("words") {
                words = w;
            }
            if let Some(Value::Object(w)) = o.remove("once") {
                once = w;
            }
            if let Some(Value::Object(w)) = o.remove("once_words") {
                once_words = w;
            }
        }
        let al = uid_aliases();
        let others = crate::record::foreign();
        let forgot: Vec<&Value> = others.iter().filter(|v| v["op"] == "忘れた" && same_work(&v["作品"], work, &al)).collect();
        if !forgot.is_empty() {
            Self::forget_from_others(&mut whole, &mut words, &forgot, work, &al);
        }
        let (own_whole, own_words) = (whole.clone(), words.clone());
        let chosen_words = words.clone();
        let mut l = Self { path, work: work.to_string(), own_whole, own_words, once, once_words, whole, words, chosen_words, text_words: Map::new(), cleared: crate::record::cleared_stamp(), text_stamp: crate::textlearn::stamp(work) };
        // 渡した文章から覚えた数を、重みを掛けて足す（見るほうだけ。ふだんの学習のファイルには書かない）
        for (k, g) in crate::textlearn::merged(work) {
            let Value::Object(g) = g else { continue };
            let e = l.words.entry(k.clone()).or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(e) = e {
                for (s, n) in g.clone() {
                    let cur = e.get(&s).and_then(Value::as_f64).unwrap_or(0.0);
                    e.insert(s.clone(), Value::from(cur + n.as_f64().unwrap_or(0.0) * crate::textlearn::WEIGHT));
                }
            }
            l.text_words.insert(k, Value::Object(g));
        }
        let foreign = match crate::record::cleared() {
            Ok(c) => c.chosen(others),
            // 消した印がいま読めない：ほかの機械の分を足さずに答え、次の頼みで読み直す（印を合わない値にしておく）
            Err(_) => {
                l.text_stamp = u64::MAX;
                vec![]
            }
        };
        for v in foreign {
            if same_work(&v["作品"], work, &al) {
                let ws = pairs_of(&v["語"]);
                l.bump_view(v["読み"].as_str().unwrap_or(""), v["書き方"].as_str().unwrap_or(""), &ws, 1);
            }
        }
        l
    }
    /// ほかの機械で忘れたものを、自分の機械の数からも外す（外さないと、消した機械の外では残り、［元に戻す］で二重になる）。
    /// 残すのは、忘れたあとに自分で選んだ回数まで。何度当てても同じなので、当てた印は要らない
    fn forget_from_others(whole: &mut Map<String, Value>, words: &mut Map<String, Value>, forgot: &[&Value], work: &str, al: &HashMap<String, String>) {
        let mine: Vec<Value> = crate::record::own().into_iter().filter(|v| v["op"] == "選んだ" && same_work(&v["作品"], work, al)).collect();
        for f in forgot {
            let (reading, text) = (f["読み"].as_str().unwrap_or(""), f["書き方"].as_str().unwrap_or(""));
            let n = whole.get(reading).and_then(|g| g.get(text)).and_then(Value::as_f64).unwrap_or(0.0);
            let later = mine.iter().filter(|v| v["読み"] == f["読み"] && v["書き方"] == f["書き方"] && crate::record::cmp_time(v, f).is_gt()).count() as f64;
            if n > later {
                Self::lower(whole, reading, text, n - later);
                let mut prev = String::new();
                for (r, s) in pairs_of(&f["語"]) {
                    Self::lower(words, &format!("{prev}|{r}"), &s, n - later);
                    prev = s;
                }
            }
        }
    }
    fn save(&self) -> anyhow::Result<()> {
        // 読んでから書くまでのあいだに消されていたら、消す前の全部を書き戻さない（ロックを取れずに進んだとき）
        let same = || crate::record::cleared_stamp() == self.cleared;
        anyhow::ensure!(same(), "学習が消されたので、消す前の分を書かない");
        // 1回だけの控えは、書くたびに全部を書き直すので、新しい順に ONCE_MAX まで（古い1回は、もう1回目とみなさない）
        let newest = |m: &Map<String, Value>| -> Map<String, Value> { m.iter().skip(m.len().saturating_sub(ONCE_MAX)).map(|(k, v)| (k.clone(), v.clone())).collect() };
        let mut o = Map::new();
        o.insert("whole".into(), Value::Object(self.own_whole.clone()));
        o.insert("words".into(), Value::Object(self.own_words.clone()));
        if !self.once.is_empty() {
            o.insert("once".into(), Value::Object(newest(&self.once)));
        }
        if !self.once_words.is_empty() {
            o.insert("once_words".into(), Value::Object(newest(&self.once_words)));
        }
        write_atomic_if(&self.path, &serde_json::to_string(&Value::Object(o))?, same)
    }
    /// 自分の機械の `times` 回分を足す（書く分と見る分の両方）
    fn bump_own(&mut self, reading: &str, text: &str, ws: &[(String, String)], times: u32) {
        Self::bump(&mut self.own_whole, reading, text, times);
        let mut prev = String::new();
        for (r, s) in ws {
            Self::bump(&mut self.own_words, &format!("{prev}|{r}"), s, times);
            prev = s.clone();
        }
        self.bump_view(reading, text, ws, times);
    }
    fn bump_view(&mut self, reading: &str, text: &str, ws: &[(String, String)], times: u32) {
        Self::bump(&mut self.whole, reading, text, times);
        let mut prev = String::new();
        for (r, s) in ws {
            Self::bump(&mut self.words, &format!("{prev}|{r}"), s, times);
            Self::bump(&mut self.chosen_words, &format!("{prev}|{r}"), s, times);
            prev = s.clone();
        }
    }
    fn bump(m: &mut Map<String, Value>, k: &str, s: &str, times: u32) {
        let g = m.entry(k.to_string()).or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(g) = g {
            // 見るほうには文章から覚えた数（重みで端数）も入るので、f64 で足す（端数が無ければ整数のまま書く）
            let n = g.get(s).and_then(Value::as_f64).unwrap_or(0.0) + f64::from(times);
            g.insert(s.to_string(), if n.fract() == 0.0 { Value::from(n as i64) } else { Value::from(n) });
        }
    }
    pub fn add(&mut self, reading: &str, text: &str, words: &[crate::Word], times: u32) -> anyhow::Result<()> {
        let ws: Vec<(String, String)> = words.iter().map(|x| (x.r.clone(), x.s.clone())).collect();
        self.bump_own(reading, text, &ws, times);
        self.save()?;
        self.tell_others(reading, text, &ws, times);
        Ok(())
    }
    /// 1回選んだ：初めてなら覚えておくだけにし、2回目から数える。もう覚えている書き方なら、1回足す
    pub fn pick(&mut self, reading: &str, text: &str, words: &[crate::Word]) -> anyhow::Result<()> {
        let ws: Vec<(String, String)> = words.iter().map(|x| (x.r.clone(), x.s.clone())).collect();
        self.pick_words(&ws);
        let times = if self.whole.get(reading).and_then(|g| g.get(text)).and_then(Value::as_f64).unwrap_or(0.0) > 0.0 {
            1
        } else if self.once.get(reading).and_then(|g| g.get(text)).is_some() {
            Self::lower(&mut self.once, reading, text, 1.0);
            2
        } else {
            Self::bump(&mut self.once, reading, text, 1);
            return self.save();
        };
        // 語は `pick_words` で数えた
        self.bump_own(reading, text, &[], times);
        self.save()?;
        self.tell_others(reading, text, &ws, times);
        Ok(())
    }
    /// 語のつながりも2回で覚える。読みと書き方が同じなら、前の語が違っても合わせて数える
    fn pick_words(&mut self, ws: &[(String, String)]) {
        let mut prev = String::new();
        for (i, (r, s)) in ws.iter().enumerate() {
            // 1つの文に同じ語が2つあっても、選んだのは1回
            if ws[..i].contains(&ws[i]) {
                prev = s.clone();
                continue;
            }
            let (key, tail) = (format!("{prev}|{r}"), format!("|{r}"));
            let n = |m: &Map<String, Value>| m.iter().filter(|(k, _)| k.ends_with(&tail)).filter_map(|(_, g)| g.get(s).and_then(Value::as_f64)).sum::<f64>();
            Self::bump(&mut self.once_words, &key, s, 1);
            if n(&self.chosen_words) > 0.0 || n(&self.once_words) >= 2.0 {
                let all: Vec<(String, f64)> = self.once_words.iter().filter(|(k, _)| k.ends_with(&tail)).filter_map(|(k, g)| Some((k.clone(), g.get(s)?.as_f64()?))).collect();
                for (k, c) in all {
                    Self::lower(&mut self.once_words, &k, s, c);
                    for m in [&mut self.own_words, &mut self.words, &mut self.chosen_words] {
                        Self::bump(m, &k, s, c as u32);
                    }
                }
            }
            prev = s.clone();
        }
    }
    /// ほかの機械へ渡す記録に書く。書けなくても、自分の学習は済んでいる
    fn tell_others(&self, reading: &str, text: &str, ws: &[(String, String)], times: u32) {
        if let Err(e) = crate::record::append_times("選んだ", &self.work, reading, text, Some(ws), times) {
            eprintln!("[novel-ime-core] ほかの機械へ渡す記録に書けない：{e}");
        }
    }
    /// 忘れる（Ctrl+Delete）：この読みのこの書き方の回数を全部外し、一緒に数えた語のつながりからも同じ回数を引く
    /// `exact`：この読みと書き方だけ（設定の一覧から）。そうでなければ、文の中の、つないで覚えた語も忘れる
    pub fn forget(&mut self, reading: &str, text: &str, words: &[crate::Word], exact: bool) -> anyhow::Result<()> {
        let mut ws: Vec<(String, String)> = words.iter().map(|x| (x.r.clone(), x.s.clone())).collect();
        let count = |m: &Map<String, Value>, k: &str, s: &str| m.get(k).and_then(|g| g.get(s)).and_then(Value::as_f64).unwrap_or(0.0);
        let (n, once) = (count(&self.own_whole, reading, text), count(&self.once, reading, text));
        // 文として覚えていないのは、つないで覚えた語を含む文：その語のほうを忘れる
        if !exact && n + once + count(&self.whole, reading, text) == 0.0 {
            for (r, s) in self.joined_in(reading, text, words) {
                let one = [crate::Word { s: s.clone(), r: r.clone() }];
                self.forget(&r, &s, &one, true)?;
            }
        }
        // 続けて確定した語をつないで覚えた物は、丸ごと1語で数えてある。同じ字を一覧から選んだ分は、語に分けて数えてあるので、残りをそこから引く
        let whole_word = vec![(reading.to_string(), text.to_string())];
        let joined = format!("|{reading}");
        let as_one = [&self.own_words, &self.chosen_words, &self.once_words].iter().any(|m| count(m, &joined, text) > 0.0);
        let mut left = n + once;
        if left > 0.0 {
            Self::lower(&mut self.once, reading, text, once);
            Self::lower(&mut self.own_whole, reading, text, n);
            if as_one {
                let had = count(&self.own_words, &joined, text) + count(&self.once_words, &joined, text);
                self.lower_words(&whole_word, left);
                left -= had;
            }
            if left > 0.0 && ws != whole_word {
                self.lower_words(&ws, left);
            }
            self.save()?;
        }
        if as_one {
            ws = whole_word;
        }
        // 自分の機械に無くても書く（ほかの機械で選んだ分を忘れるとき）。書けないと、組み直しや受け渡しで戻るので、知らせる
        crate::record::append("忘れた", &self.work, reading, text, Some(&ws))?;
        Ok(())
    }
    /// 語のつながりを `n` 回分引く。まだ効いていない1回だけの分から先に
    fn lower_words(&mut self, ws: &[(String, String)], n: f64) {
        let mut prev = String::new();
        for (r, s) in ws {
            let key = format!("{prev}|{r}");
            let o = self.once_words.get(&key).and_then(|g| g.get(s)).and_then(Value::as_f64).unwrap_or(0.0).min(n);
            Self::lower(&mut self.once_words, &key, s, o);
            Self::lower(&mut self.own_words, &key, s, n - o);
            prev = s.clone();
        }
    }
    /// 文 `text`（読み `reading`）の中にある、つないで覚えた語（読み, 書き方）。`words` は `text` を語に切った物で、そこに1語である物は数えない
    pub fn joined_in(&self, reading: &str, text: &str, words: &[crate::Word]) -> Vec<(String, String)> {
        let mut out = vec![];
        for (r, g) in self.whole.iter().filter(|(r, _)| clen(r) >= 2 && *r != reading && reading.contains(r.as_str())) {
            let Value::Object(g) = g else { continue };
            let one = self.chosen_words.get(&format!("|{r}"));
            for s in g.keys().filter(|s| clen(s) >= 2 && text.contains(s.as_str()) && !words.iter().any(|w| w.s == **s)) {
                if one.and_then(|m| m.get(s)).is_some() {
                    out.push((r.clone(), s.clone()));
                }
            }
        }
        out
    }
    fn lower(m: &mut Map<String, Value>, k: &str, s: &str, n: f64) {
        let Some(Value::Object(g)) = m.get_mut(k) else { return };
        let left = g.get(s).and_then(Value::as_f64).unwrap_or(0.0) - n;
        if left > 0.0 {
            g.insert(s.to_string(), if left.fract() == 0.0 { Value::from(left as i64) } else { Value::from(left) });
        } else {
            // 残りの順を替えない（同じ回数なら、先にある物が1番目になる）
            g.shift_remove(s);
        }
        if g.is_empty() {
            m.shift_remove(k);
        }
    }
    /// 2回以上・6割以上同じ書き方で確定した語（読み2字以上・漢字かカタカナを含む・かな書きと違う）
    /// 作者が選んだ分だけ（渡した文章の分は `text_dict`。文章の分もここに入れると、短い読みの語がカタカナの名前や
    /// かなの副詞の中まで差し替わり、別の話の1位が下がった〔直った 63・壊れた 95〕）
    pub fn words_dict(&self) -> Terms {
        Self::dict_of(&self.chosen_words)
    }
    /// 渡した文章から覚えた語（同じ形の決まり）。1位は動かさず候補に足す（エンジンが2番目へ）
    pub fn text_dict(&self) -> Terms {
        let ruby = self.ruby_dict();
        Self::dict_of(&self.text_words).into_iter().filter(|(s, _)| !ruby.iter().any(|(a, _)| a == s)).collect()
    }
    /// 渡した文章でルビを付けた語（作者が読みを示した語）。作者が選んだ学習と同じく先頭へ
    pub fn ruby_dict(&self) -> Terms {
        crate::textlearn::ruby_terms(&self.work).into_iter().filter(|(s, r)| clen(r) >= 1 && s != r).collect()
    }
    fn dict_of(words: &Map<String, Value>) -> Terms {
        let mut agg: Vec<(String, Map<String, Value>)> = vec![];
        for (k, g) in words {
            let r = k.split_once('|').map(|x| x.1).unwrap_or("").to_string();
            let idx = match agg.iter().position(|(a, _)| *a == r) {
                Some(i) => i,
                None => {
                    agg.push((r, Map::new()));
                    agg.len() - 1
                }
            };
            if let Value::Object(g) = g {
                for (s, n) in g {
                    let cur = agg[idx].1.get(s).and_then(Value::as_f64).unwrap_or(0.0);
                    agg[idx].1.insert(s.clone(), Value::from(cur + n.as_f64().unwrap_or(0.0)));
                }
            }
        }
        let mut out = Terms::new();
        for (r, g) in &agg {
            let Some((s, n)) = first_max(g) else { continue };
            let tot: f64 = g.values().filter_map(Value::as_f64).sum();
            if clen(r) >= 2 && n >= 2.0 && n / tot >= 0.6 && s != r && has_kanji_or_kata(s) {
                put(&mut out, s, r);
            }
        }
        out
    }
    /// 同じ読みで覚えている書き方の全部
    pub fn texts_of(&self, reading: &str) -> Vec<String> {
        self.whole.get(reading).and_then(Value::as_object).map(|g| g.keys().cloned().collect()).unwrap_or_default()
    }
    /// 同じ読みでいちばん多く確定した書き方と、その数
    pub fn whole_of(&self, reading: &str) -> Option<(String, i64)> {
        match self.whole.get(reading) {
            Some(Value::Object(g)) => first_max(g).map(|(k, n)| (k.clone(), n as i64)),
            _ => None,
        }
    }
    /// 1位と候補で、直前の語と読みが同じで書き方だけ違う語を比べる（CTX=2 の形）
    pub fn delta(&self, top: &[crate::Word], cand: &[crate::Word]) -> f64 {
        fn keyed(ws: &[crate::Word]) -> Vec<((String, String), String)> {
            let mut out: Vec<((String, String), String)> = vec![];
            let mut prev = String::new();
            for x in ws {
                let k = (prev.clone(), x.r.clone());
                match out.iter_mut().find(|(a, _)| *a == k) {
                    Some(e) => e.1 = x.s.clone(),
                    None => out.push((k, x.s.clone())),
                }
                prev = x.s.clone();
            }
            out
        }
        let (a, b) = (keyed(top), keyed(cand));
        let mut d = 0.0;
        for (k, s) in &b {
            if let Some((_, sa)) = a.iter().find(|(ka, _)| ka == k) {
                if sa != s {
                    if let Some(Value::Object(g)) = self.words.get(&format!("{}|{}", k.0, k.1)) {
                        let tot: f64 = g.values().filter_map(Value::as_f64).sum();
                        let gs = g.get(s).and_then(Value::as_f64).unwrap_or(0.0);
                        let ga = g.get(sa).and_then(Value::as_f64).unwrap_or(0.0);
                        d += (gs - ga) / tot;
                    }
                }
            }
        }
        d
    }
    /// 再変換：この書き方でいちばん多く確定した読み
    pub fn reading_of(&self, text: &str) -> Option<String> {
        let mut best: Option<(&String, f64)> = None;
        for (r, g) in &self.whole {
            if let Some(n) = g.get(text).and_then(Value::as_f64) {
                if best.is_none_or(|(_, b)| n > b) {
                    best = Some((r, n));
                }
            }
        }
        best.map(|(r, _)| r.clone())
    }
}

/// 学習のフォルダーの、作品・アプリの学習でない .json（拡張子の前の名前）
pub const NOT_LEARNED: [&str; 4] = ["もしかして_断り", "作品の番号", "殻の取り込み", "文章から覚えた"];

/// 作品・アプリごとの学習のファイル（番号へ移している途中の物も。残すと、消したあとに戻ってくる）
fn learned_files() -> std::io::Result<Vec<PathBuf>> {
    let rd = match fs::read_dir(paths::learn_dir()) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        r => r?,
    };
    let mut v = vec![];
    for e in rd {
        let p = e?.path();
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let stem = [".json", ".json.移し中", ".json.合わせた"].iter().find_map(|x| name.strip_suffix(x));
        if stem.is_some_and(|s| !NOT_LEARNED.contains(&s)) && p.is_file() {
            v.push(p);
        }
    }
    v.sort();
    Ok(v)
}
/// 作品・アプリごとに覚えた分の数：（ファイルの数, 覚えた書き方の種類。ほかの機械から届いた分も）
pub fn learned_count() -> anyhow::Result<(usize, usize)> {
    let files = learned_files()?;
    let own: usize = files
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| read_json(p))
        .filter_map(|v| v["whole"].as_object().map(|w| w.values().filter_map(Value::as_object).map(Map::len).sum::<usize>()))
        .sum();
    let other: std::collections::HashSet<String> =
        crate::record::cleared()?.chosen(crate::record::foreign()).iter().map(|v| format!("{}\n{}\n{}", v["作品"], v["読み"], v["書き方"])).collect();
    Ok((files.len(), own + other.len()))
}
/// 覚えた変換の一覧の1件（設定の「最近の学習」。D0221）
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Learned {
    /// 学習の鍵（ファイルの名前の形）。［削除］はこれで指す
    pub key: String,
    /// 作品の名前。アプリ・共通・名前の分からない作品は空
    pub work: String,
    pub reading: String,
    pub text: String,
    pub times: i64,
    /// 最後に選んだ時刻（ミリ秒）。記録に無ければ 0
    pub t: u64,
    /// 丸ごと1語として覚えている（分けて打った語をつないだ物）。［元に戻す］で同じ形に戻すため
    pub joined: bool,
}
/// 覚えた変換を、新しい順に。まだ取り込んでいない［削除］［元に戻す］も当てて出す（取り込むのは次に打ったとき）
pub fn learned_list() -> anyhow::Result<Vec<Learned>> {
    let gone = crate::record::cleared()?;
    let al = uid_aliases();
    let events = gone.chosen(crate::record::own().into_iter().chain(crate::record::foreign()).collect());
    // 記録の作品の欄は、ファイルの名前にできない字も持つ：名前の形 → 作品
    let mut works: std::collections::BTreeMap<String, String> = learned_files()?
        .iter()
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .map(|s| if s == safe_name("") { (s, String::new()) } else { (s.clone(), s) })
        .collect();
    let mut last: HashMap<(String, String, String), u64> = HashMap::new();
    for v in &events {
        let f = v["作品"].as_str().unwrap_or("");
        let work = al.get(f).map(String::as_str).unwrap_or(f);
        let key = safe_name(work);
        works.insert(key.clone(), work.to_string());
        let t = last.entry((key, v["読み"].as_str().unwrap_or("").into(), v["書き方"].as_str().unwrap_or("").into())).or_default();
        *t = (*t).max(v["t"].as_u64().unwrap_or(0));
    }
    let mut out = vec![];
    let mut once = std::collections::HashSet::new();
    for (key, work) in works.iter().filter(|(k, _)| !k.starts_with("test-")) {
        let l = Learn::load(work);
        for (reading, g) in &l.once {
            once.extend(g.as_object().into_iter().flatten().map(|(text, _)| (key.clone(), reading.clone(), text.clone())));
        }
        for (reading, g) in l.whole {
            let one = l.chosen_words.get(&format!("|{reading}"));
            for (text, n) in g.as_object().into_iter().flatten() {
                let t = last.get(&(key.clone(), reading.clone(), text.clone())).copied().unwrap_or(0);
                out.push(Learned { key: key.clone(), work: String::new(), reading: reading.clone(), text: text.clone(), times: n.as_f64().unwrap_or(0.0) as i64, t, joined: one.is_some_and(|m| m.get(text).is_some()) });
            }
        }
    }
    apply_pending(&mut out, &mut once, &unread_shell_choices(false)?.0);
    let mut names: Vec<(&String, &String)> = al.iter().collect();
    names.sort();
    for x in out.iter_mut().filter(|x| x.key != safe_name("") && !x.key.starts_with("app-")) {
        x.work = names.iter().find(|(_, u)| safe_name(u) == x.key).map(|(n, _)| n.to_string()).unwrap_or_default();
    }
    out.sort_by(|a, b| b.t.cmp(&a.t).then_with(|| (&a.key, &a.reading, &a.text).cmp(&(&b.key, &b.reading, &b.text))));
    Ok(out)
}
/// まだ取り込んでいない頼みを、一覧に当てる。鍵の無い行（どこへ足すかは、次に打つ所で決まる）は見送る
/// `once`：1回だけ選んである物（鍵, 読み, 書き方）
fn apply_pending(list: &mut Vec<Learned>, once: &mut std::collections::HashSet<(String, String, String)>, pending: &[ShellChoice]) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    for c in pending {
        let Some(key) = &c.key else { continue };
        let at = list.iter().position(|x| x.key == *key && x.reading == c.reading && x.text == c.text);
        let id = (key.clone(), c.reading.clone(), c.text.clone());
        let mut times = c.times;
        if c.forget {
            once.remove(&id);
        } else if c.once && at.is_none() {
            // 1回目は覚えない。2回目で2回分
            if !once.remove(&id) {
                once.insert(id);
                continue;
            }
            times = 2;
        }
        match (at, c.forget) {
            (Some(i), true) => {
                list.remove(i);
            }
            (None, true) => {}
            (Some(i), false) => {
                list[i].times += i64::from(c.times);
                list[i].t = now;
            }
            (None, false) => list.push(Learned { key: key.clone(), work: String::new(), reading: c.reading.clone(), text: c.text.clone(), times: i64::from(times), t: now, joined: c.joined || c.once && c.asked > 0 }),
        }
    }
}
/// 名前を替える。ほかのプロセスが一瞬つかんでいるだけのことがあるので、少し待ってやり直す
fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..4 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    fs::rename(from, to)
}
/// `p` を、前に読んだ中身へ戻す（無かったのなら消す）
fn put_back(p: &Path, was: &Option<Vec<u8>>) -> anyhow::Result<()> {
    match was {
        Some(b) => write_atomic(p, &String::from_utf8_lossy(b)),
        None if p.exists() => Ok(fs::remove_file(p)?),
        None => Ok(()),
    }
}
/// 作品・アプリごとの学習を消す（D0086「消すボタンを別に足す」）。消さずに `学習\消す前\<時刻>\` へ移すので、戻せる。
/// 登録した単語・文章から覚えた分・「もしかして」の断りは残す。1つでもできなければ、全部を元へ戻して Err。
/// 戻りは（移したファイルの数, 移した先, 消しているあいだに書き戻されて残った数）。動いているエンジンは、消した印（`record::cleared_stamp`）を見て覚えを捨てる
pub fn clear_learned() -> anyhow::Result<(usize, Option<PathBuf>, usize)> {
    let lock = write_lock();
    anyhow::ensure!(lock.held(), "学習のファイルは使用中です。しばらく待ってから、もう一度お試しください");
    let files = learned_files()?;
    let (gone, taken) = (crate::record::cleared_path(), shell_mark());
    let (gone_was, taken_was) = (read_bytes(&gone)?, read_bytes(&taken)?);
    let to = paths::learn_dir().join("消す前").join(chrono::Local::now().format("%Y%m%d-%H%M%S-%3f").to_string());
    let mut moved: Vec<(&PathBuf, PathBuf)> = vec![];
    let (mut late, mut left) = (0, 0);
    let done = (|| -> anyhow::Result<()> {
        // 印は前と後の2回：前の1回は、途中で落ちても消したことにするため。後の1回は、移しているあいだに読み直したエンジンに、もう一度読ませるため
        crate::record::mark_cleared()?;
        if !files.is_empty() {
            fs::create_dir_all(&to)?;
        }
        for f in &files {
            let t = to.join(f.file_name().unwrap_or_default());
            rename_patiently(f, &t)?;
            moved.push((f, t));
        }
        // フロントエンドの選び直しのうち、まだ取り込んでいない行は、読み終えたことにする（次の変換で足されて戻るため）
        let mark = unread_shell_choices(true)?.1;
        write_atomic(&taken, &mark.to_string())?;
        crate::record::mark_cleared()?;
        // 移しているあいだに、ロックを待ちきれなかったエンジンが、消す前の全部を書き戻していたら、それも移す。
        // このあとの書き込みは、印が替わったので `Learn::save` が断る
        let Ok(again) = learned_files() else {
            left = 1; // 残ったかが分からない
            return Ok(());
        };
        for f in again {
            let dir = to.join("あと");
            match fs::create_dir_all(&dir).and_then(|_| rename_patiently(&f, &dir.join(f.file_name().unwrap_or_default()))) {
                Ok(()) => late += 1,
                Err(e) => {
                    left += 1;
                    eprintln!("[novel-ime-core] 消しているあいだに書かれた学習を移せない：{e}");
                }
            }
        }
        Ok(())
    })();
    if let Err(e) = done {
        let stuck = moved.iter().filter(|(f, t)| rename_patiently(t, f).is_err()).count();
        let marks = [put_back(&taken, &taken_was), put_back(&gone, &gone_was)].into_iter().filter(Result::is_err).count();
        let _ = fs::remove_dir(&to); // 空のときだけ消える
        // 画面には1行だけ出る
        anyhow::ensure!(stuck == 0, "学習の削除が中断され、{stuck} 件のファイルを元に戻せませんでした（{} に残っています）：{e:#}", to.display());
        anyhow::ensure!(marks == 0, "学習の削除を中止し、学習のファイルは元に戻しましたが、削除した記録を元に戻せませんでした：{e:#}");
        anyhow::bail!("学習を削除できませんでした（学習は元のままです）：{e:#}");
    }
    Ok((files.len(), (files.len() + late > 0).then_some(to), left))
}

/// いまの作品・ジャンル・方言（`paths::state()` の JSON。無ければ空）
#[derive(Default, Clone, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct State {
    pub work: String,
    pub genre: String,
    pub dialect: String,
    /// 作者が手で作品を選んだ時刻（RFC 3339。`set-work` が書く）。統合の知らせより新しい間は、作者の手が勝つ（計画 4.2）
    pub work_at: String,
    /// 打っている途中（ライブ変換の打鍵ごと）にも zenz で並べ替えるか（既定は使わない。遅くなるため）
    pub zenz_live: bool,
}
pub fn state() -> State {
    read_json(&paths::state()).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
}
pub fn save_state(s: &State) -> anyhow::Result<()> {
    write_atomic(&paths::state(), &serde_json::to_string_pretty(s)?)
}

/// 殻の learning.jsonl の大きさ（どの置き場の分も足す。無ければ 0）。変わったときだけ `shell_choices` を読む
pub fn shell_learning_len() -> u64 {
    paths::shell_learnings_keyed().iter().filter_map(|(p, _)| fs::metadata(p).ok()).map(|m| m.len()).sum()
}

/// 殻の learning.jsonl のうち、まだ取り込んでいない行の（読み, 選んだ書き方）。
/// 置き場は `paths::shell_learnings`（本物の %APPDATA% と、Store 版のアプリの仮の置き場）。
/// どこまで読んだかは学習のフォルダーの `殻の取り込み.json` に置く（核を起こし直しても同じ行を2回足さない）。
/// `{"bytes": 本物の置き場の位置, "others": {仮の置き場の道: 位置}}`。ファイルが前より小さくなったら（消した・作り直した）、頭から読む（詰め直しなら、そのあとに足された行だけ）。
/// 3つ目は、作品・アプリごとのファイル（`paths::shell_learnings_keyed`）から読んだ行の鍵（共通のファイルの行は None）
///
/// 読むところから印を書くところまで、取り込みのロックの中で（エンジンが2つ起きていると、同じ行を両方が数える）。
/// ほかのエンジンが持っている・いま読めない・印を書けないときは None（何も取り込んでいない。呼ぶ側は次の頼みでやり直す）
pub fn shell_choices() -> Option<Vec<ShellChoice>> {
    let lock = take_in_lock();
    if lock.busy() {
        return None;
    }
    let (out, mark) = unread_shell_choices(false).ok()?;
    write_atomic(&shell_mark(), &mark.to_string()).ok()?;
    Some(out)
}
/// フロントエンドの学習の1行ぶんの頼み
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShellChoice {
    pub reading: String,
    pub text: String,
    /// 学習の鍵（ファイルの名前の形）。共通のファイルのふつうの行は None（いま打っている所へ足す）
    pub key: Option<String>,
    /// 忘れる（Ctrl+Delete・設定の一覧の［削除］）
    pub forget: bool,
    /// 2回目から数える選び（`once` の付いた行。前のフロントエンドの行には無く、1回で数える）
    pub once: bool,
    /// 足す回数（ふつうは1。設定の一覧の［元に戻す］は、消す前の回数）
    pub times: u32,
    /// 設定・Ctrl+Delete の頼みの時刻（マイクロ秒。ふつうの行は 0）
    pub asked: u64,
    /// 丸ごと1語として数える（つないで覚えた語を［元に戻す］とき）
    pub joined: bool,
    /// この読みと書き方だけを忘れる（設定の一覧の［削除］。中に含まれる、つないで覚えた語は残す）
    pub exact: bool,
}
/// ［元に戻す］で足し直す回数の上限（壊れた行で止まらないように）
const TIMES_MAX: u64 = 1000;
fn shell_mark() -> PathBuf {
    paths::learn_dir().join("殻の取り込み.json")
}
/// まだ取り込んでいない行と、取り込んだあとの印。印は呼ぶ側が書く。`all`：いま読めない置き場があれば Err（飛ばさない）
fn unread_shell_choices(all: bool) -> anyhow::Result<(Vec<ShellChoice>, Value)> {
    // 印が読めないまま頭から読むと、同じ選びを2回足す。いま読めないなら次に回し、壊れていたら、いまの終わりから続ける
    let (old, lost) = match read_strict(&shell_mark()) {
        Ok(v) => (v.unwrap_or(Value::Null), false),
        Err(e @ Unread::Busy(_)) => anyhow::bail!("取り込みの印が{e}"),
        Err(Unread::Broken) => (Value::Null, true),
    };
    let main = paths::shell_learning();
    let asked = old.get("asked").and_then(Value::as_u64).unwrap_or(0);
    let mut newest = asked;
    let mut others = Map::new();
    let mut main_at = old.get("bytes").and_then(Value::as_u64).unwrap_or(0);
    let mut out = vec![];
    for (p, learn_key) in paths::shell_learnings_keyed() {
        if all {
            read_bytes(&p)?;
        }
        let is_main = p == main;
        let key = p.to_string_lossy().to_string();
        let from = if is_main { main_at } else { old.get("others").and_then(|o| o.get(&key)).and_then(Value::as_u64).unwrap_or(0) };
        let mut got = vec![];
        let end = read_choices(&p, from as usize, asked, &mut got) as u64;
        // つないだ語の知らせでは進めない（同じ回にいま読めなかったファイルの［削除］を、あとで飛ばさないように）
        newest = got.iter().filter(|c| !c.once).map(|c| c.asked).fold(newest, u64::max);
        if !lost {
            out.extend(got.into_iter().map(|c| ShellChoice { key: c.key.or_else(|| learn_key.clone()), ..c }));
        }
        if is_main {
            main_at = end;
        } else {
            others.insert(key, Value::from(end));
        }
    }
    let mut mark = serde_json::json!({"bytes": main_at, "others": others});
    if newest > 0 {
        mark["asked"] = newest.into();
    }
    Ok((out, mark))
}

/// 1つの learning.jsonl の `from` バイトから、最後の改行までを読む。戻りは読み終えた位置
/// 3つ目は、忘れた行（Ctrl+Delete の `forget`）か。前は見ておらず、消すたびに「もう1回選んだ」と数えていた
///
/// 設定の一覧の［削除］［元に戻す］（D0221）は、エンジンへの頼みを `{"for_engine": {"t", "key", "reading", "text", "forget" か "times"}}` の1行で書く。
/// 同じときにフロントエンドの側の分を直した行には `not_for_engine` が付くので、ここでは数えない。
/// 頼みの行は、詰め直し・消去のあとも残る（読む前に無くならないように）。頭から読み直すときは、もう聞いた頼み（`t` が `asked` まで）を飛ばす
fn read_choices(p: &Path, from: usize, asked: u64, out: &mut Vec<ShellChoice>) -> usize {
    use std::io::{Read, Seek};
    let Ok(mut f) = fs::File::open(p) else { return from };
    // ふだんは前に読んだ所から後ろだけを読む（漢字の語を続けて確定するたびに来る）
    let at = if f.metadata().is_ok_and(|m| m.len() >= from as u64) { from } else { 0 };
    let mut bytes = vec![];
    if f.seek(std::io::SeekFrom::Start(at as u64)).and_then(|_| f.read_to_end(&mut bytes)).is_err() {
        return from;
    }
    // 短くなった：消して作り直したか、フロントエンドが詰め直した（1行目が {"compacted": …}）。詰め直した行（`no_words`・`word`）は
    // 前に取り込んだ選びなので、もう一度は足さない。そのあとに足された行だけを取る
    let shrunk = from > at;
    let packed = shrunk && bytes.starts_with(b"{\"compacted\"");
    // 書きかけの行は次に回す（最後の改行まで）
    let Some(end) = bytes.iter().rposition(|&b| b == b'\n').map(|i| i + 1) else { return at };
    for line in String::from_utf8_lossy(&bytes[..end]).lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if packed && v.get("no_words").and_then(Value::as_bool) == Some(true) || v.get("not_for_engine").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(e) = v.get("for_engine") {
            let s = |k: &str| e.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
            let on = |k: &str| e.get(k).and_then(Value::as_bool) == Some(true);
            let forget = on("forget");
            // 続けて確定した語をつないだ物（フロントエンドが書く。D0246）。2回で覚える
            let once = on("once");
            let times = if once { 1 } else { 0 }.max(e.get("times").and_then(Value::as_u64).unwrap_or(0).min(TIMES_MAX) as u32);
            let t = e.get("t").and_then(Value::as_u64).unwrap_or(0);
            if shrunk && t <= asked {
                continue;
            }
            if let (Some(reading), Some(text), Some(key), true) = (s("reading"), s("text"), s("key"), forget || times > 0) {
                out.push(ShellChoice { reading, text, key: Some(key), forget, once, times, asked: t, joined: on("joined"), exact: on("exact") });
            }
            continue;
        }
        if let (Some(r), Some(c)) = (v.get("reading").and_then(Value::as_str), v.get("chosen").and_then(Value::as_str)) {
            if !r.is_empty() && !c.is_empty() {
                out.push(ShellChoice { reading: r.to_string(), text: c.to_string(), key: None, forget: v.get("forget").and_then(Value::as_bool) == Some(true), once: v.get("once").and_then(Value::as_bool) == Some(true), times: 1, ..Default::default() });
            }
        }
    }
    at + end
}

/// 「もしかして」（打ち間違いを直した読みの候補）を、作者が元の読みのまま確定した回数。読みごと。
/// 置き場は学習のフォルダーの `もしかして_断り.json`（{"おもしいろ": 2}）。2回で、その読みでは出さない
fn typo_refusal_path() -> PathBuf {
    paths::learn_dir().join("もしかして_断り.json")
}
pub fn typo_refusals(reading: &str) -> i64 {
    read_json(&typo_refusal_path()).and_then(|v| v.get(reading).and_then(Value::as_i64)).unwrap_or(0)
}
pub fn bump_typo_refusal(reading: &str) -> anyhow::Result<()> {
    let p = typo_refusal_path();
    let _lock = write_lock();
    let (mut o, _) = read_map_to_write(&p)?;
    let n = o.get(reading).and_then(Value::as_i64).unwrap_or(0) + 1;
    o.insert(reading.to_string(), Value::from(n));
    write_atomic(&p, &serde_json::to_string(&Value::Object(o))?)
}

/// 作品の名前（フォルダーの名前）→ 作品の番号（workUid）の組（`学習\作品の番号.json`）。記録の古い出来事（作品の欄が名前）を読み替える
pub fn uid_aliases() -> HashMap<String, String> {
    match read_json(&paths::learn_dir().join("作品の番号.json")) {
        Some(Value::Object(m)) => m.into_iter().filter_map(|(k, v)| v.as_str().map(|s| (k, s.to_string()))).collect(),
        _ => HashMap::new(),
    }
}

/// 記録の出来事の作品の欄が、この鍵の作品か（名前で書いた古い出来事も、組で読み替える）
pub fn same_work(field: &Value, key: &str, aliases: &HashMap<String, String>) -> bool {
    // ファイルの名前の形（`safe_name`）で書かれた出来事も、同じ作品と見る（設定の一覧は、鍵をその形で渡す）
    let one = |w: &str| safe_name(aliases.get(w).map(String::as_str).unwrap_or(w));
    field.as_str().is_some_and(|f| f == key || one(f) == one(key))
}

/// 作品の名前と番号の組を初めて知ったとき：`学習\<名前>.json`・`単語\<名前>.json` を番号の名前へ移す（移す前の控えを `学習\移す前\` に残す）。
/// 番号の名前のファイルがもうあれば、名前のほうの分を合わせる（番号のほうを勝たせ、学習の数は足す）。
/// 1つでも移せなければ組を書かず、次に作品が決まったときにやり直す（組だけ書くと、名前のほうの学習が二度と使われない。点検）。
/// 戻りは移したファイルの数
pub fn adopt_uid(name: &str, uid: &str) -> usize {
    if name.is_empty() || uid.is_empty() || name == uid {
        return 0;
    }
    if uid_aliases().get(name).map(String::as_str) == Some(uid) {
        return 0;
    }
    // ここは変換の頼みのたびに呼ばれる。移せなかった組は、1分たつまでやり直さない
    static FAILED: std::sync::Mutex<Vec<(String, std::time::Instant)>> = std::sync::Mutex::new(vec![]);
    let pair = format!("{name}\n{uid}");
    {
        let mut f = FAILED.lock().unwrap_or_else(|e| e.into_inner());
        f.retain(|(_, t)| t.elapsed().as_secs() < 60);
        if f.iter().any(|(k, _)| *k == pair) {
            return 0;
        }
    }
    let lock = write_lock();
    if !lock.held() {
        return 0; // もう1つのエンジンが移している途中かもしれない。途中の物に手を出すと、数を二度足す
    }
    // いま読めないなら何もしない（次に作品が決まったときに、もう一度ここへ来る）
    let Ok((mut al, _)) = read_map_to_write(&paths::learn_dir().join("作品の番号.json")) else { return 0 };
    let (mut moved, mut left) = (0, false);
    let keep = paths::learn_dir().join("移す前");
    // 大文字小文字だけの違いや、`_` に替わって同じになる名前は、Windows では同じファイル。合わせると自分を消すので、組だけを書く
    let same = safe_name(name).to_lowercase() == safe_name(uid).to_lowercase();
    for (dir, tag) in [(paths::learn_dir(), "学習"), (paths::words_dir(), "単語"), (crate::textlearn::dir(), "文章")] {
        let from = dir.join(format!("{}.json", safe_name(name)));
        let to = dir.join(format!("{}.json", safe_name(uid)));
        if same || !(from.exists() || moving(&from).exists()) {
            continue;
        }
        match adopt_file(&from, &to, &keep.join(format!("{tag}_{}.json", safe_name(name))), if tag == "学習" { Join::Count } else if tag == "文章" { Join::Whole } else { Join::Keep }) {
            Ok(true) => moved += 1,
            Ok(false) => eprintln!("[novel-ime-core] 作品の名前の{tag}が壊れているので、合わせずに残した"),
            Err(e) => {
                eprintln!("[novel-ime-core] 作品の名前の{tag}を、番号へ移せない：{e:#}");
                left = true;
            }
        }
    }
    if left {
        FAILED.lock().unwrap_or_else(|e| e.into_inner()).push((pair, std::time::Instant::now()));
        return moved;
    }
    al.insert(name.to_string(), Value::from(uid));
    let _ = write_atomic(&paths::learn_dir().join("作品の番号.json"), &Value::Object(al).to_string());
    moved
}

/// 合わせるあいだ、どけておく `from` の名前（ここにあるあいだは、どこからも読まれない）
fn moving(from: &Path) -> PathBuf {
    from.with_extension("json.移し中")
}
/// 合わせた中身を、`to` に替える前に書いておく名前
fn joined(to: &Path) -> PathBuf {
    to.with_extension("json.合わせた")
}
/// `from` を `to` へ移す。写しを `keep` に残せたときだけ動かす。`to` がもうあれば中身を合わせる。
/// 順番：合わせた中身を書く → `from` をどける → 合わせた中身を `to` に替える → どけた物を消す。どこで落ちても、合わせるのは1回だけになる
/// （学習の数は足し算なので、やり直すと増える）。
/// 戻りは移したか。`from` の中身が壊れていれば、何も替えずに false（やり直しても直らない）。`to` だけが壊れていれば、脇へ残して `from` に替える
fn adopt_file(from: &Path, to: &Path, keep: &Path, how: Join) -> anyhow::Result<bool> {
    let (tmp, ready) = (moving(from), joined(to));
    if tmp.exists() {
        // 前の回が、どけたあとで落ちた：替えるのがまだなら替える。もう替えてあれば（合わせた中身が無い）、残りを消すだけ
        if ready.exists() {
            fs::rename(&ready, to)?;
        }
        fs::remove_file(&tmp)?;
        if !from.exists() {
            return Ok(true);
        }
    }
    if let Some(d) = keep.parent() {
        fs::create_dir_all(d)?;
    }
    // 前の写しは上書きしない
    let keep = if keep.exists() { keep.with_extension(format!("{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S-%3f"))) } else { keep.to_path_buf() };
    if !to.exists() {
        fs::copy(from, keep)?;
        fs::rename(from, to)?;
        return Ok(true);
    }
    let read = |p: &Path| match read_strict(p) {
        Ok(Some(v)) if v.is_object() => Ok(Some(v)),
        Ok(_) | Err(Unread::Broken) => Ok(None),
        Err(e) => Err(anyhow::anyhow!("{e}")),
    };
    let (all, Some(more)) = (read(to)?, read(from)?) else { return Ok(false) };
    let all = match all {
        Some(mut all) => {
            join(&mut all, &more, how);
            all
        }
        // 番号のほうだけが壊れている：脇へ残して、名前のほうをそのまま使う（組だけ書くと、読める学習が二度と使われない）
        None => {
            set_aside(to)?;
            more
        }
    };
    write_atomic(&ready, &serde_json::to_string(&all)?)?;
    let moved = fs::copy(from, &keep).and_then(|_| fs::rename(from, &tmp));
    if let Err(e) = moved {
        let _ = fs::remove_file(&ready);
        let _ = fs::remove_file(&keep);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(&ready, to) {
        // `to` を替えられない：元の形へ戻して、次に回す
        if fs::rename(&tmp, from).is_ok() {
            let _ = fs::remove_file(&ready);
        }
        return Err(e.into());
    }
    let _ = fs::remove_file(&tmp);
    Ok(true)
}
/// 両方にある物の合わせ方
#[derive(Clone, Copy, PartialEq)]
enum Join {
    /// 数を足す（選んだ回数）
    Count,
    /// 中まで見て、番号のほうを残す（登録した単語）
    Keep,
    /// 1件ごと番号のほうを残す（覚えた文章。中の語まで合わせると、直す前の文章の語が混ざる）
    Whole,
}
/// 組どうしを合わせる
fn join(into: &mut Value, more: &Value, how: Join) {
    match (into, more) {
        (Value::Object(a), Value::Object(b)) => {
            for (k, v) in b {
                match a.get_mut(k) {
                    Some(_) if how == Join::Whole => {}
                    Some(x) => join(x, v, how),
                    None => {
                        a.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (x, y) if how == Join::Count => {
            if let (Some(a), Some(b)) = (x.as_i64(), y.as_i64()) {
                *x = Value::from(a + b);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    fn at(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("novel-ime-adopt-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// フロントエンドが履歴を詰め直しても、前に取り込んだ選びをもう一度は足さない。消して作り直したときは、頭から読む
    #[test]
    fn repeat_marks_open_to_what_is_typed() {
        for (a, b) in [("かねこみすゞ", "かねこみすず"), ("いすゞ", "いすず"), ("こゝろ", "こころ"), ("ミスヾ", "みすず"), ("ばゝ", "ばは"), (" あかり ", "あかり"), ("ゝ", "ゝ")] {
            assert_eq!(typed_reading(a), b);
        }
    }
    #[test]
    fn a_compacted_history_is_not_taken_in_again() {
        let d = at("packed");
        let p = d.join("learning.jsonl");
        let one = "{\"reading\":\"かみ\",\"chosen\":\"神\",\"rejected\":\"紙\"}\n";
        fs::write(&p, one.repeat(50)).unwrap();
        let mut got = vec![];
        let end = read_choices(&p, 0, 0, &mut got);
        assert_eq!(got.len(), 50);
        let packed = "{\"compacted\":1}\n{\"reading\":\"かみ\",\"chosen\":\"神\",\"rejected\":\"紙\",\"count\":50,\"no_words\":true}\n{\"count\":2,\"word\":{\"x\":1}}\n";
        fs::write(&p, format!("{packed}{{\"reading\":\"はし\",\"chosen\":\"橋\",\"rejected\":\"箸\"}}\n")).unwrap();
        let mut got = vec![];
        let end = read_choices(&p, end, 0, &mut got);
        assert_eq!(got, [ShellChoice { reading: "はし".into(), text: "橋".into(), key: None, forget: false, once: false, times: 1, ..Default::default() }]);
        assert_eq!(end as u64, fs::metadata(&p).unwrap().len());
        fs::write(&p, one).unwrap();
        let mut got = vec![];
        read_choices(&p, end, 0, &mut got);
        assert_eq!(got.len(), 1, "作り直したファイルは頭から");
        let _ = fs::remove_dir_all(&d);
    }

    /// 設定の一覧の［削除］［元に戻す］の行は鍵つきで受け取り、フロントエンドだけの行は数えない
    #[test]
    fn the_settings_lines_are_taken_with_their_key() {
        let d = at("settings");
        let p = d.join("learning.jsonl");
        let lines = [
            r#"{"reading":"かさ","chosen":"笠","forget":true,"not_for_engine":true}"#,
            r#"{"for_engine":{"t":5,"key":"app-a.exe","reading":"かさ","text":"笠","forget":true}}"#,
            r#"{"for_engine":{"t":6,"key":"app-a.exe","reading":"かさ","text":"笠","times":3}}"#,
            r#"{"for_engine":{"key":"app-a.exe","reading":"かさ","text":"笠"}}"#,
            r#"{"for_engine":{"reading":"かさ","text":"笠","forget":true}}"#,
        ];
        fs::write(&p, lines.join("\n") + "\n").unwrap();
        let mut got = vec![];
        read_choices(&p, 0, 0, &mut got);
        let one = |forget, times, asked| ShellChoice { reading: "かさ".into(), text: "笠".into(), key: Some("app-a.exe".into()), forget, once: false, times, asked, ..Default::default() };
        assert_eq!(got, [one(true, 0, 5), one(false, 3, 6)]);
        // 詰め直しで短くなって頭から読むとき：もう聞いた頼みは飛ばし、まだの頼みは受け取る
        let mut got = vec![];
        read_choices(&p, 99999, 5, &mut got);
        assert_eq!(got, [one(false, 3, 6)]);
        let _ = fs::remove_dir_all(&d);
    }

    /// 作品の欄は、番号・前の名前・ファイルの名前の形のどれで書かれていても、同じ作品と見る
    #[test]
    fn a_work_is_the_same_under_its_number_its_name_and_its_file_name() {
        let al = HashMap::from([("春:上".to_string(), "c-1".to_string())]);
        let v = |s: &str| Value::from(s);
        assert!(same_work(&v("春:上"), "c-1", &al) && same_work(&v("c-1"), "春:上", &al));
        assert!(same_work(&v("夏:下"), "夏_下", &al) && same_work(&v("夏_下"), "夏:下", &al));
        assert!(!same_work(&v("夏:下"), "c-1", &al) && !same_work(&v("app-a.exe"), "app-b.exe", &al) && !same_work(&v(""), "c-1", &al));
    }

    /// 書くあいだに学習が消されたら、置き替えずに Err。仮のファイルも残さない
    #[test]
    fn a_write_whose_condition_changed_midway_replaces_nothing() {
        let d = at("if");
        let p = d.join("c-1.json");
        fs::write(&p, "前").unwrap();
        assert!(write_atomic_if(&p, "後", || false).is_err());
        assert_eq!((fs::read_to_string(&p).unwrap().as_str(), fs::read_dir(&d).unwrap().count()), ("前", 1));
        write_atomic_if(&p, "後", || true).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "後");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_learning_file_that_exists_on_both_sides_is_joined() {
        let d = at("both");
        let (from, to, keep) = (d.join("名前.json"), d.join("c-1.json"), d.join("移す前").join("学習_名前.json"));
        fs::write(&from, r#"{"whole":{"かみ":{"紙":2,"神":1},"あめ":{"雨":1}},"words":{}}"#).unwrap();
        fs::write(&to, r#"{"whole":{"かみ":{"紙":1}},"words":{"|かみ":{"紙":1}}}"#).unwrap();
        adopt_file(&from, &to, &keep, Join::Count).unwrap();
        let v = read_json(&to).unwrap();
        assert_eq!(v, serde_json::json!({"whole":{"かみ":{"紙":3,"神":1},"あめ":{"雨":1}},"words":{"|かみ":{"紙":1}}}));
        assert!(!from.exists() && keep.exists(), "名前のほうは片づき、写しは残る");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn registered_words_are_joined_without_changing_a_reading() {
        let d = at("words");
        let (from, to) = (d.join("名前.json"), d.join("c-1.json"));
        fs::write(&from, r#"{"灯璃":"あかり","刹那":"せつな"}"#).unwrap();
        fs::write(&to, r#"{"灯璃":"とうり"}"#).unwrap();
        adopt_file(&from, &to, &d.join("控え").join("a.json"), Join::Keep).unwrap();
        assert_eq!(read_json(&to).unwrap(), serde_json::json!({"灯璃":"とうり","刹那":"せつな"}));
        // 覚えた文章は、同じ文章なら番号のほうを丸ごと残す
        fs::write(&from, r#"{"a":{"words":{"古い":1}},"b":{"words":{"別":1}}}"#).unwrap();
        fs::write(&to, r#"{"a":{"words":{"新しい":1}}}"#).unwrap();
        adopt_file(&from, &to, &d.join("控え").join("b.json"), Join::Whole).unwrap();
        assert_eq!(read_json(&to).unwrap(), serde_json::json!({"a":{"words":{"新しい":1}},"b":{"words":{"別":1}}}));
        let _ = fs::remove_dir_all(&d);
    }

    /// 名前のほうを動かせない（ほかのアプリがつかんでいる）ときに、やり直しても数が足されない
    #[test]
    #[cfg(windows)]
    fn a_file_held_by_another_program_is_not_counted_again_and_again() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = at("held");
        let (from, to, keep) = (d.join("名前.json"), d.join("c-1.json"), d.join("控え").join("a.json"));
        fs::write(&from, r#"{"whole":{"かみ":{"紙":2}}}"#).unwrap();
        fs::write(&to, r#"{"whole":{"かみ":{"紙":1}}}"#).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(3).open(&from).unwrap(); // 読み書きは許し、消すのは許さない
        for _ in 0..3 {
            assert!(adopt_file(&from, &to, &keep, Join::Count).is_err());
        }
        assert_eq!(read_json(&to).unwrap(), serde_json::json!({"whole":{"かみ":{"紙":1}}}));
        drop(held);
        assert!(adopt_file(&from, &to, &keep, Join::Count).unwrap());
        assert_eq!(read_json(&to).unwrap(), serde_json::json!({"whole":{"かみ":{"紙":3}}}));
        let _ = fs::remove_dir_all(&d);
    }

    /// 移している途中のどこで落ちても、次の回で1回だけ合わさる
    #[test]
    fn a_move_that_died_halfway_is_finished_exactly_once() {
        let once = serde_json::json!({"whole":{"かみ":{"紙":3}}});
        for step in 0..3 {
            let d = at(&format!("died{step}"));
            let (from, to, keep) = (d.join("名前.json"), d.join("c-1.json"), d.join("控え").join("a.json"));
            fs::write(&from, r#"{"whole":{"かみ":{"紙":2}}}"#).unwrap();
            fs::write(&to, r#"{"whole":{"かみ":{"紙":1}}}"#).unwrap();
            fs::write(joined(&to), once.to_string()).unwrap(); // 合わせた中身を書いたところ
            if step > 0 {
                fs::rename(&from, moving(&from)).unwrap(); // どけたところ
            }
            if step > 1 {
                fs::rename(joined(&to), &to).unwrap(); // 替えたところ
            }
            assert!(adopt_file(&from, &to, &keep, Join::Count).unwrap());
            assert_eq!(read_json(&to).unwrap(), once, "{step}");
            assert!(!from.exists() && !moving(&from).exists() && !joined(&to).exists(), "{step}");
            // 落ちたあとで、名前のほうに新しい学習ができていても、どちらも残る
            fs::rename(&to, moving(&from)).unwrap();
            fs::write(joined(&to), once.to_string()).unwrap();
            fs::write(&from, r#"{"whole":{"かみ":{"紙":4}}}"#).unwrap();
            assert!(adopt_file(&from, &to, &keep, Join::Count).unwrap());
            assert_eq!(read_json(&to).unwrap(), serde_json::json!({"whole":{"かみ":{"紙":7}}}));
            let _ = fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn a_broken_file_does_not_hide_the_one_that_can_be_read() {
        let d = at("broken");
        let (from, to) = (d.join("名前.json"), d.join("c-1.json"));
        fs::write(&from, r#"{"whole":{"あめ":{"雨":1}}}"#).unwrap();
        // 名前のほうが壊れている：何も替えない
        fs::write(&to, r#"{"whole":{"かみ":{"紙":1}}}"#).unwrap();
        let good = fs::read_to_string(&from).unwrap();
        fs::write(&from, "壊れた").unwrap();
        assert!(!adopt_file(&from, &to, &d.join("控え").join("a.json"), Join::Count).unwrap());
        assert_eq!(fs::read_to_string(&from).unwrap(), "壊れた");
        assert_eq!(fs::read_to_string(&to).unwrap(), r#"{"whole":{"かみ":{"紙":1}}}"#);
        // 番号のほうが壊れている：脇へ残して、名前のほうを使う
        fs::write(&from, &good).unwrap();
        fs::write(&to, "壊れた").unwrap();
        assert!(adopt_file(&from, &to, &d.join("控え").join("a.json"), Join::Count).unwrap());
        assert!(!from.exists());
        assert_eq!(read_json(&to).unwrap(), serde_json::json!({"whole":{"あめ":{"雨":1}}}));
        let aside: Vec<_> = fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("壊れた-")).collect();
        assert_eq!(aside.len(), 1, "壊れていた物も残す");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn both_dictionary_heads_are_read() {
        assert!(super::dict_head("#novel-ime-dictionary v1"));
        assert!(super::dict_head("#ime-dictionary v1"), "ほかのアプリの手引きに書く名前");
        assert!(super::dict_head("#rittoku-dictionary v1\r"));
        assert!(!super::dict_head("#other v1"));
    }

    use super::*;

    /// 統合が「本文でよく使う語」（種類 frequent）を同じ辞書に足しても、設定資料の語には混ぜず、
    /// 弱い語として別に読む。同じ読みで別の表記が並ぶときは、回数（5列目）が6割以上の表記だけ。回数が無ければ、ほかと重ならない読みだけ
    #[test]
    fn frequent_words_are_kept_apart_from_the_setting_terms() {
        let p = std::env::temp_dir().join(format!("novel-ime-dict-{}.tsv", std::process::id()));
        fs::write(
            &p,
            "#novel-ime-dictionary v1\n柚葵\tゆずき\tcharacter\t\n思い\tおもい\tfrequent\t\t30\n重い\tおもい\tfrequent\t\t5\n見遣る\tみやる\tfrequent\t\t\n言う\tいう\tfrequent\t\t4\n云う\tいう\tfrequent\t\t4\n刹那\tせつな\tfrequent\t\n",
        )
        .unwrap();
        let (t, bad) = dict_terms(&p).unwrap();
        assert_eq!(t, vec![("柚葵".to_string(), "ゆずき".to_string())], "設定資料の語だけ");
        assert_eq!(bad, 0);
        let mut f = dict_frequent(&p);
        f.sort();
        assert_eq!(f, vec![("刹那".to_string(), "せつな".to_string()), ("思い".to_string(), "おもい".to_string()), ("見遣る".to_string(), "みやる".to_string())]);
        let _ = fs::remove_file(&p);
    }
}

/// フロントエンドの共通の学習（`learning.jsonl`）の行を、エンジンの学習と突き合わせて作品・アプリごとのファイル（`learning\<鍵>.jsonl`）へ振り分ける
/// エンジンはフロントエンドで選んだものを、そのとき打っていた作品・アプリの学習に足してきたので、読みと選んだ字がそこにあれば、そこで覚えたものと見る。
/// 2つ以上の所にあれば、回数がいちばん多い所（並ぶときは振り分けない）。読み・選んだ字の無い行（語の行・まとめた印）と、忘れた印のある選び方は共通に残す。
/// `dry`：数えるだけ。書くときは、前に `learning.jsonl.before-split-<時刻>` の控えを置き、エンジンの取り込みの印（殻の取り込み.json）を書き直した大きさへ合わせる
/// （合わせないと、短くなった共通のファイルを頭から読み直し、振り分けたファイルも初めから読んで、同じ選びを2回足す）
pub fn split_shell_learning(dry: bool) -> anyhow::Result<Value> {
    let common = paths::shell_learning();
    let text = match fs::read_to_string(&common) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(serde_json::json!({"lines": 0, "moved": 0, "kept": 0, "to": {}})),
        Err(e) => return Err(e.into()),
    };
    // 鍵 → 読み → {字: 回数}（自分の機械の学習のファイル）
    let mut learned: Vec<(String, Map<String, Value>)> = vec![];
    for e in fs::read_dir(paths::learn_dir()).into_iter().flatten().flatten() {
        let p = e.path();
        let Some(stem) = p.file_stem().map(|s| s.to_string_lossy().to_string()) else { continue };
        if p.extension().is_none_or(|x| x != "json") || NOT_LEARNED.contains(&stem.as_str()) {
            continue;
        }
        if let Some(Value::Object(mut o)) = read_json(&p) {
            if let Some(Value::Object(w)) = o.remove("whole") {
                learned.push((stem, w));
            }
        }
    }
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let parsed: Vec<Option<Value>> = lines.iter().map(|l| serde_json::from_str::<Value>(l).ok()).collect();
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let forgotten: std::collections::HashSet<(String, String)> =
        parsed.iter().flatten().filter(|v| v.get("forget").and_then(Value::as_bool) == Some(true)).map(|v| (s(v, "reading"), s(v, "chosen"))).collect();
    let mut keep: Vec<&str> = vec![];
    let mut to: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
    for (l, v) in lines.iter().zip(&parsed) {
        let Some(v) = v else {
            keep.push(l);
            continue;
        };
        let (r, c) = (s(v, "reading"), s(v, "chosen"));
        if r.is_empty() || c.is_empty() || v.get("forget").and_then(Value::as_bool) == Some(true) || forgotten.contains(&(r.clone(), c.clone())) {
            keep.push(l);
            continue;
        }
        let mut hits: Vec<(&String, f64)> = learned.iter().filter_map(|(k, w)| w.get(&r).and_then(|g| g.get(&c)).and_then(Value::as_f64).map(|n| (k, n))).collect();
        hits.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let key = match hits.as_slice() {
            [] => None,
            [one] => Some(one.0),
            [a, b, ..] if a.1 > b.1 => Some(a.0),
            _ => None,
        };
        match key.filter(|k| k.as_str() != safe_name("")) {
            Some(k) => to.entry(k.clone()).or_default().push(l),
            None => keep.push(l),
        }
    }
    let moved: usize = to.values().map(Vec::len).sum();
    let summary = serde_json::json!({"lines": lines.len(), "moved": moved, "kept": keep.len(), "to": to.iter().map(|(k, v)| (k.clone(), Value::from(v.len()))).collect::<Map<String, Value>>()});
    if dry || moved == 0 {
        return Ok(summary);
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let backup = common.with_file_name(format!("learning.jsonl.before-split-{stamp}"));
    fs::copy(&common, &backup)?;
    let dir = common.with_file_name("learning");
    fs::create_dir_all(&dir)?;
    let mark = paths::learn_dir().join("殻の取り込み.json");
    let mut m = read_strict(&mark).map_err(|e| anyhow::anyhow!("取り込みの印が{e}"))?.unwrap_or(serde_json::json!({}));
    if !m["others"].is_object() {
        m["others"] = serde_json::json!({});
    }
    for (k, ls) in &to {
        let p = dir.join(format!("{k}.jsonl"));
        let mut body = String::from_utf8(read_bytes(&p)?.unwrap_or_default())?;
        let was = body.len() as u64;
        // エンジンがまだ読んでいない行（前からあった分）は、読んでいない印のまま
        let read_before = m["others"].get(p.to_string_lossy().as_ref()).and_then(Value::as_u64).unwrap_or(0);
        for l in ls {
            body.push_str(l);
            body.push('\n');
        }
        let tmp = p.with_extension("jsonl.tmp");
        fs::write(&tmp, &body)?;
        fs::rename(&tmp, &p)?;
        // 振り分けた行はもう取り込んだもの（エンジンの学習にある）。前からあって読んでいない分だけ残す
        let at = if read_before >= was { body.len() as u64 } else { read_before };
        m["others"][p.to_string_lossy().as_ref()] = Value::from(at);
    }
    let mut rest = String::new();
    for l in &keep {
        rest.push_str(l);
        rest.push('\n');
    }
    let tmp = common.with_extension("jsonl.tmp");
    fs::write(&tmp, &rest)?;
    fs::rename(&tmp, &common)?;
    m["bytes"] = Value::from(rest.len() as u64);
    write_atomic(&mark, &m.to_string())?;
    let mut out = summary;
    out["backup"] = Value::from(backup.to_string_lossy().to_string());
    Ok(out)
}
