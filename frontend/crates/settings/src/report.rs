//! Rittoku IME：障害報告用の記録（0.9.0。dev の）。
//!
//! 統合小説執筆環境の「障害報告用の記録」（novel-ai-assistant の src/core/issueReport.ts、記録の形 1）と
//! 同じ見出し・同じ並びで、Discord の /不具合報告 に添える .md を組み立てる。**送る口は作らない**
//! （書き出した .md を、作者が手で添える）。
//!
//! ## いちばんの決まり：打った字は1字も外へ出ない
//!
//! - 記録に残してよい ASCII でない字は、製品が自分で書く決まった文だけ（下の [`TEMPLATES`]・[`WORDS`]・
//!   [`PATH_WORDS`] と、この記録の見出しや案内）。それ以外の ASCII でない字（日本語・かな・全角・絵文字・
//!   ハングルなど）が残った行は、行の頭（時刻・プロセスの番号・エンジンの名前）のあとを丸ごと〈字 n〉に置き換える
//!   （表に無い文に引用符なしで差し込まれた ASCII の値も残さない）。表に無い文が増えても、こぼれずに伏せる側に倒れる
//! - 決まった文に差し込まれる値（`{v}`）は、表に載っている文でも〈値 n字〉に置き換える
//! - 引用符の中（Rust の `{:?}` の形。`name="…"`・候補の並び・`context_tail="…"` など、
//!   `[diagnostics] log_typed_text` や試しの身なりのときに打った字が入る所）は、字の種類を問わず全部伏せる。
//!   `name="…"` は `name_len=n`、ほかは〈字 n〉。残すのはパスの形のもの（パスの伏せ方を通す）だけ
//! - パス：ホームは `~`、その下のフォルダーとファイルの名前は〈フォルダー〉〈ファイル〉。Rittoku の置き場・
//!   Program Files・Windows の下はそのまま。exe と dll はファイルの名前だけ残す
//! - Windows のユーザー名と PC の名前は〈名前〉、URL は〈URL〉、鍵らしき文字列は〈鍵らしき文字列〉
//! - 組み上げたあと、出来上がった文書をもう一度確かめる（[`guard`]。二重の守り）。決まった文・印・
//!   この記録の見出しのほかに ASCII でない字が1字でも残っていたら、またはユーザー名か PC の名前が
//!   残っていたら、ファイルを書かずに止める
//!
//! ## 読まないもの
//!
//! 学習（learning.jsonl・learning\）・予測（prediction.jsonl）・ユーザー辞書・作品の辞書・作品の一覧・
//! state.json・頼みの記録.tsv・クリップボード・ページやファイルの名前。config.toml は、環境に要る入り切りだけを読む
//! （中身そのものは入れない）。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{Duration as ChronoDuration, NaiveDateTime};
use regex::Regex;
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// ボットとの約束（統合の issueReport.ts と同じ値。変えるときは記録の形を上げ、先にボットへ知らせる）
// ---------------------------------------------------------------------------

/// 記録の形の版。見出しや欄を変えたら上げる
pub const FORMAT_LINE: &str = "記録の形 1";
/// 製品の名前（ボットの PRODUCT_TAGS の「Rittoku IME」と同じ字）
pub const PRODUCT_LINE: &str = "製品: Rittoku IME";
/// 報告ID の頭（ボットの REPORT_ID_SOURCE は `(?:NAI|RIT)-\d{8}-[a-z0-9]{4}`）
pub const ID_PREFIX: &str = "RIT";
/// 要約の上限（字）
pub const SUMMARY_MAX_CHARS: usize = 3000;
/// 環境の欄の上限（見出しの下。字）
pub const ENVIRONMENT_MAX_CHARS: usize = 1000;
/// 記録（任意）の欄の上限（見出しの下。字）
pub const RECORD_MAX_CHARS: usize = 4000;
/// ファイル全体の上限（UTF-8 のバイト数）
pub const MAX_BYTES: usize = 1_000_000;

/// 要約の見出し。**Discord の入力窓の欄と1字も違えない**。欄の順もこの順
pub const HEADINGS: [&str; 5] = [
    "## 環境",
    "## 何をしたら（再現手順）",
    "## 期待した動き",
    "## 実際の動き",
    "## 記録（任意）",
];

/// 作者が書く欄の案内。**「（ここに、」で始まり「）」で終わる1行**（ボットはこの行のままなら空とみなす）
pub const HINTS: [&str; 3] = [
    "（ここに、使っていたアプリと押したキーを順に書いてください。例：メモ帳で字を選んで Windows のキー＋/ を押した）",
    "（ここに、どうなるはずだったかを書いてください）",
    "（ここに、実際に起きたことを書いてください。出た知らせの文はそのまま写せます）",
];

/// Discord の招待（統合の src/core/community.ts の COMMUNITY_DISCORD_URL と同じ。リンクはここだけに置く）
pub const COMMUNITY_DISCORD_URL: &str = "https://discord.gg/6pcuUaCMax";
/// #不具合報告 のチャンネル（統合の BUG_REPORT_CHANNEL_URL と同じ）
pub const BUG_REPORT_CHANNEL_URL: &str =
    "https://discord.com/channels/1561045589142142976/1561059988237983790";

/// ［Discord 報告］のあとに出す手順（1行に1操作。統合の bugReportSteps の Windows の形）
pub const DISCORD_STEPS: [&str; 5] = [
    "1. #不具合報告 で /不具合報告 と入力する",
    "2. 「添付」の欄を押す",
    "3. ファイルを選ぶ画面で、名前の欄に Ctrl+V を押して Enter",
    "4. Enter で送り、［入力窓を開く］を押す",
    "5. 再現手順・期待した動き・実際の動きを書いて送る",
];

/// 範囲の選択肢（時間, 名前）。既定は24時間
pub const RANGES: [(u32, &str); 4] = [(24, "直近24時間"), (1, "直近1時間"), (72, "直近3日"), (168, "直近7日")];

// ---------------------------------------------------------------------------
// 決まった文の表
// ---------------------------------------------------------------------------

/// エンジン・中継・アプリ連動の口が記録に書く決まった文（dev の core/src。拾った）。
///
/// 穴：`{e}` は技の値（エラー・パス・数。ASCII は残し、ほかの字は網が伏せる）、`{v}` は作品や辞書の値
/// （中身を見ずに〈値 n字〉）、`{w}` は決まった語（[`WORDS`] にあれば残す。無ければ `{v}` と同じ）。
/// 文の頭を `{v}` にしない（頭の穴は前の字を全部のむ）
pub const TEMPLATES: &[&str] = &[
    "novel-ime-core 親",
    "novel-ime-core 中継",
    "ONNX Runtime：{e}（{e}）を使う",
    "ONNX Runtime が{w}にファイルとして無い：{e}",
    "ONNX Runtime が{w}で見えない：{e}（{e}・LOCALAPPDATA={e}）",
    "変換の核を読み込めない",
    "起きた：読み込み {e}s・zenz {w}",
    "[core] 読み込み {e}s・zenz {w}",
    "見つからない：{w}（{e}）。この分の働きなしで動く",
    "いまの作品が作品のフォルダーに見つからない（{v}）。作品辞書・台詞の語なしで動く。作品を選ぶ.ps1 で選び直す",
    "zenz を読み直した",
    "zenz を読み直せない：{e}。このあとは zenz なしで動く",
    "zenz を放した（{e}秒打たなかった）",
    "親が起きた場所：Store 版の仕組みの{w}・LOCALAPPDATA が{w}・省電力の扱いを{w}",
    "作業メモリ：優先度をふつうに{w}・下限の目安 600MB を{w}",
    "--pipe が無い",
    "--manifest が無い",
    "このプロセスのユーザー",
    "この exe の場所",
    "は別の利用者のもの（{e}）",
    "の親を確かめられない",
    "親の起こし役",
    "親（pid {e}）がパイプを作らずに止まった",
    "親のパイプ",
    "親が {e} のうちに起きない",
    "親（pid {e}）が {e}秒答えないので止めた。次の頼みで起こし直す",
    "中継：{e}",
    "親が返事の前に切れた",
    "親に届かない",
    "アプリ連動の口のパイプを開けない（{e}）。確定の知らせは送らない",
    "整合性 {e}",
    "客を見られない：{e}",
    "サンドボックスの客（{e}）の確定の知らせを {e} 件止めた",
    "zenz の字の表：{e}",
    "zenz の packed.onnx：{e}",
    "Aster の manifest {e}",
    "解析器 {e}",
    "[novel-ime-core] 作品の辞書で使わなかった行：{v}",
    "[novel-ime-core] 殻の選び直しを覚えられない：{e}",
    "[novel-ime-core] 「もしかして」の断りを書けない：{e}",
    "その作品は見つかりません：{v}",
    "登録できません：{v}",
    "頼みが読めない：{e}",
    // インストーラーの確かめ（本体の確かめ.txt）
    "（1分で打ち切った）",
];

/// `{w}` の穴に入ってよい決まった語（エンジンが自分で選んで書く語）
pub const WORDS: &[&str] = &[
    "あり", "なし", "中", "外", "見える", "見えない", "断った", "断れなかった", "した", "できなかった",
    "伝えた", "伝えられなかった", "殻が渡した道", "場所.json", "核の隣", "zenz のモデル", "作品のフォルダー",
    "学習の置き場", "ジャンル用語", "方言", "同音語の組", "カタカナ英語の表",
];

/// Rittoku の置き場の中で、残してよい ASCII でないフォルダーの名前（インストーラー・更新の係が作るもの）
pub const PATH_WORDS: &[&str] = &["前の版", "更新", "控え", "入れる途中", "外し役", "学習", "連携"];

/// Rittoku の置き場の名前（`%APPDATA%`・`%LOCALAPPDATA%` の下。この下はそのまま残す側に寄せる）
const PLACE_NAMES: &[&str] = &["rittoku-ime", "novel-ime", "setsuna-ime"];
/// 置き場の中で、子の名前（ASCII）まで残すフォルダー（モデルの名前を残す）
const PLACE_KEEP_CHILDREN: &[&str] = &["models", "analyzer", "mixed", "lexicon", "data"];
/// ホームのすぐ下で残してよい名前
const HOME_KEEP: &[&str] = &["AppData", "Documents", "Desktop", "Downloads", "Pictures", "Music", "Videos"];
/// AppData のすぐ下
const APPDATA_KEEP: &[&str] = &["Roaming", "Local", "LocalLow"];
/// ファイルの名前を残す拡張子
const KEEP_FILE_EXT: &[&str] = &[".exe", ".dll"];
/// 置き場の中で名前を残す拡張子
const PLACE_FILE_EXT: &[&str] = &[
    ".exe", ".dll", ".toml", ".json", ".jsonl", ".log", ".ps1", ".onnx", ".safetensors", ".lexicon", ".txt", ".lock",
    ".tmp", ".1",
];

// ---------------------------------------------------------------------------
// 網
// ---------------------------------------------------------------------------

/// 伏せたものの数（記録の詳細の冒頭と、確かめの画面に出す）
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    /// 打った字（引用符の中・`name="…"`・`'字'`）
    pub typed: usize,
    /// 決まった文に入っていた作品や辞書の値
    pub values: usize,
    /// そのほかの ASCII でない字の塊
    pub chars: usize,
    /// フォルダーとファイルの名前
    pub folders: usize,
    /// Windows のユーザー名・PC の名前
    pub names: usize,
    pub urls: usize,
    pub secrets: usize,
}

/// 印の始まりと終わり（作るあいだだけ。私用の字なので、入ってきた記録からは先に消す）
const MARK_OPEN: char = '\u{E000}';
const MARK_CLOSE: char = '\u{E001}';

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("regex"))
}

/// 印（網が書く置き換え）。ここに無い形の〈…〉は、文書の確かめで止まる
fn mark_pattern() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"〈(?:字 \d+|値 \d+字|フォルダー|ファイル|URL|手元のURL|鍵らしき文字列|名前|SID)〉")
}

/// 字数（サロゲートペアも1字）
fn chars(s: &str) -> usize {
    s.chars().count()
}

/// `{:?}` の中身の字数（`\"`・`\\`・`\u{…}` を1字に数える）
fn escaped_len(s: &str) -> usize {
    let mut n = 0;
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('u') if it.peek() == Some(&'{') => {
                    for d in it.by_ref() {
                        if d == '}' {
                            break;
                        }
                    }
                }
                Some('x') => {
                    it.next();
                    it.next();
                }
                _ => {}
            }
        }
        n += 1;
    }
    n
}

/// 1つの報告の中で伏せ方を通す係
pub struct Net {
    pub stats: Stats,
    /// Windows のユーザー名と PC の名前（3字以上のものだけ。短い名前は、ありふれた字まで潰すので見ない）。
    /// 行ごとに組み直すと、7.6万行の記録で20秒を超えたので、始めに1回だけ組む
    names: Vec<Regex>,
    marks: Vec<String>,
}

impl Net {
    pub fn new(names: &[String]) -> Self {
        let names = names
            .iter()
            .map(|n| n.trim().to_string())
            .filter(|n| n.chars().count() >= 3 && !n.chars().all(|c| c.is_ascii_digit()))
            .filter_map(|n| Regex::new(&format!("(?i){}", regex::escape(&n))).ok())
            .collect();
        Net { stats: Stats::default(), names, marks: Vec::new() }
    }

    fn put(&mut self, text: impl Into<String>) -> String {
        self.marks.push(text.into());
        format!("{MARK_OPEN}{}{MARK_CLOSE}", self.marks.len() - 1)
    }

    /// 1行を伏せる。改行を含む値は1行ずつ
    pub fn line(&mut self, input: &str) -> String {
        self.marks.clear();
        // 0. 私用の字（印の目じるしと同じ範囲）は入ってきた所で消す
        let mut s: String = input
            .chars()
            .map(|c| if ('\u{E000}'..='\u{F8FF}').contains(&c) || c == '\r' || c == '\n' { '?' } else { c })
            .collect();
        s = self.names(&s);
        s = self.quotes(&s);
        s = self.urls(&s);
        s = self.secrets(&s);
        s = self.paths(&s);
        s = self.templates(&s);
        s = self.rest(&s);
        self.expand(&s)
    }

    /// 1. Windows のユーザー名・PC の名前（大文字小文字を問わない）
    fn names(&mut self, s: &str) -> String {
        let mut out = s.to_string();
        for r in self.names.clone() {
            let found: Vec<_> = r.find_iter(&out).map(|m| m.range()).collect();
            if found.is_empty() {
                continue;
            }
            let mark = self.put("〈名前〉");
            let mut next = String::new();
            let mut last = 0;
            for range in found {
                next.push_str(&out[last..range.start]);
                next.push_str(&mark);
                last = range.end;
                self.stats.names += 1;
            }
            next.push_str(&out[last..]);
            out = next;
        }
        out
    }

    /// 2. 引用符の中（`{:?}` の形）と `'字'`
    fn quotes(&mut self, s: &str) -> String {
        static R: OnceLock<Regex> = OnceLock::new();
        let r = re(&R, r#"(?:([A-Za-z_][A-Za-z0-9_]*)=)?"((?:[^"\\]|\\.)*)""#);
        let mut out = String::new();
        let mut last = 0;
        let caps: Vec<_> = r.captures_iter(s).map(|c| (c.get(0).unwrap().range(), c.get(1).map(|m| m.as_str().to_string()), c.get(2).unwrap().as_str().to_string())).collect();
        for (range, key, content) in caps {
            out.push_str(&s[last..range.start]);
            last = range.end;
            if let Some(kept) = self.quoted_path(&content) {
                if let Some(k) = key {
                    out.push_str(&k);
                    out.push('=');
                }
                out.push('"');
                out.push_str(&kept);
                out.push('"');
                continue;
            }
            self.stats.typed += 1;
            let n = escaped_len(&content);
            match key {
                Some(k) => out.push_str(&format!("{k}_len={n}")),
                None => {
                    let m = self.put(format!("〈字 {n}〉"));
                    out.push_str(&m);
                }
            }
        }
        out.push_str(&s[last..]);
        // 'x'（char の {:?}）
        static C: OnceLock<Regex> = OnceLock::new();
        let c = re(&C, r"'(?:[^'\\]|\\[^']{1,10})'");
        let mut result = String::new();
        let mut last = 0;
        let found: Vec<_> = c.find_iter(&out).map(|m| m.range()).collect();
        for range in found {
            result.push_str(&out[last..range.start]);
            last = range.end;
            self.stats.typed += 1;
            let m = self.put("〈字 1〉");
            result.push_str(&m);
        }
        result.push_str(&out[last..]);
        result
    }

    /// 引用符の中がパス（`C:\…`・`C:/…`・`\\.\pipe\…`）なら、伏せたパスを返す
    fn quoted_path(&mut self, content: &str) -> Option<String> {
        static P: OnceLock<Regex> = OnceLock::new();
        let pipe = re(&P, r"^(?:\\\\){1,2}\.(?:\\\\){1,2}pipe(?:\\\\){1,2}[A-Za-z0-9._-]+$");
        if pipe.is_match(content) {
            let m = self.put(content.to_string());
            return Some(m);
        }
        static D: OnceLock<Regex> = OnceLock::new();
        let drive = re(&D, r"^[A-Za-z]:(?:\\\\|\\|/)");
        if drive.is_match(content) && !content.contains('"') {
            let p = self.path(content);
            return Some(p);
        }
        None
    }

    /// 3. URL
    fn urls(&mut self, s: &str) -> String {
        static R: OnceLock<Regex> = OnceLock::new();
        let r = re(&R, r#"(?i)\b[a-z][a-z0-9+.-]*://[^\s"'<>」』）)\]]+"#);
        static L: OnceLock<Regex> = OnceLock::new();
        let local = re(
            &L,
            r"(?i)^[a-z][a-z0-9+.-]*://(?:[^/@\s]*@)?(?:localhost|127\.\d+\.\d+\.\d+|\[::1\]|0\.0\.0\.0)(?::\d+)?(?:[/?#]|$)",
        );
        let found: Vec<_> = r.find_iter(s).map(|m| (m.range(), m.as_str().to_string())).collect();
        let mut out = String::new();
        let mut last = 0;
        for (range, url) in found {
            out.push_str(&s[last..range.start]);
            last = range.end;
            self.stats.urls += 1;
            let m = self.put(if local.is_match(&url) { "〈手元のURL〉" } else { "〈URL〉" });
            out.push_str(&m);
        }
        out.push_str(&s[last..]);
        out
    }

    /// 4. 鍵らしき文字列・ユーザーの SID
    fn secrets(&mut self, s: &str) -> String {
        let mut out = s.to_string();
        static B: OnceLock<Regex> = OnceLock::new();
        let bearer = re(&B, r"\bBearer\s+[A-Za-z0-9._~+/=-]{8,}");
        static K: OnceLock<Regex> = OnceLock::new();
        let assign = re(
            &K,
            r#"(?i)\b(api[-_]?key|apikey|token|secret|password|x-goog-api-key|authorization)(\s*[=:]\s*)([^\s"',;&]{8,})"#,
        );
        static L: OnceLock<Regex> = OnceLock::new();
        let long = re(&L, r"[A-Za-z0-9_-]{32,}");
        static S: OnceLock<Regex> = OnceLock::new();
        let sid = re(&S, r"\bS-1-5-21-\d+-\d+-\d+(?:-\d+)?\b");
        for (r, keep_head) in [(bearer, false), (assign, true)] {
            let found: Vec<_> = r.captures_iter(&out).map(|c| (c.get(0).unwrap().range(), c.get(1).map(|m| m.as_str().to_string()), c.get(2).map(|m| m.as_str().to_string()))).collect();
            if found.is_empty() {
                continue;
            }
            let mut next = String::new();
            let mut last = 0;
            for (range, name, sep) in found {
                next.push_str(&out[last..range.start]);
                last = range.end;
                self.stats.secrets += 1;
                if keep_head {
                    next.push_str(&name.unwrap_or_default());
                    next.push_str(&sep.unwrap_or_default());
                    next.push_str("***");
                } else {
                    next.push_str("Bearer ***");
                }
            }
            next.push_str(&out[last..]);
            out = next;
        }
        for (r, mark) in [(long, "〈鍵らしき文字列〉"), (sid, "〈SID〉")] {
            let found: Vec<_> = r.find_iter(&out).map(|m| (m.range(), m.as_str().to_string())).collect();
            let mut next = String::new();
            let mut last = 0;
            for (range, token) in found {
                // 鍵らしきもの：大文字・小文字・数字がそろった塊だけ（16進のハッシュ・パイプの名前は残す）
                if mark == "〈鍵らしき文字列〉"
                    && !(token.chars().any(|c| c.is_ascii_uppercase())
                        && token.chars().any(|c| c.is_ascii_lowercase())
                        && token.chars().any(|c| c.is_ascii_digit()))
                {
                    continue;
                }
                next.push_str(&out[last..range.start]);
                last = range.end;
                self.stats.secrets += 1;
                let m = self.put(mark);
                next.push_str(&m);
            }
            next.push_str(&out[last..]);
            out = next;
        }
        out
    }

    /// 5. 引用符の外のパス。どこで終わるかが分からない（名前に空白が入る）ので、
    /// Program Files・Windows・ProgramData の下は空白までをパスとし、ほかは exe・dll の名前で終わればそこまで、
    /// でなければ行の終わりまでをパスとして伏せる（空白のあとの名前の残りを、ふつうの記録の字として残さない）
    fn paths(&mut self, s: &str) -> String {
        static R: OnceLock<Regex> = OnceLock::new();
        let r = re(
            &R,
            r#"[A-Za-z]:(?:\\\\|\\|/)(?:[^\\/\r\n"'<>|*?:]*(?:\\\\|\\|/))*[^\s\\/"'<>|*?:,;)）]*"#,
        );
        static K: OnceLock<Regex> = OnceLock::new();
        let keep_root = re(&K, r"(?i)^[A-Za-z]:(?:\\\\|\\|/)(?:program files(?: \(x86\))?|windows|programdata)(?:\\\\|\\|/|$)");
        static X: OnceLock<Regex> = OnceLock::new();
        let exe = re(&X, r"(?i)\.(?:exe|dll)");
        let mut out = String::new();
        let mut at = 0;
        while at < s.len() {
            let Some(m) = r.find_at(s, at) else { break };
            let start = m.start();
            out.push_str(&s[at..start]);
            let rest = &s[start..];
            let end = if keep_root.is_match(rest) {
                m.end()
            } else {
                exe.find_iter(rest)
                    .find(|x| rest[x.end()..].chars().next().is_none_or(|c| c.is_whitespace() || "\"')）,;".contains(c)))
                    .map(|x| start + x.end())
                    .unwrap_or(s.len())
            };
            let p = s[start..end].to_string();
            let red = self.path(&p);
            out.push_str(&red);
            at = end;
        }
        if at < s.len() {
            out.push_str(&s[at..]);
        }
        out
    }

    /// パス1つを伏せる（区切りは `\\`・`\`・`/` のどれでも。区切りはそのまま残す）。返すのは印
    fn path(&mut self, p: &str) -> String {
        static SEP: OnceLock<Regex> = OnceLock::new();
        let sep = re(&SEP, r"\\\\|\\|/");
        let mut segs: Vec<String> = Vec::new();
        let mut seps: Vec<String> = Vec::new();
        let mut last = 0;
        for m in sep.find_iter(p) {
            segs.push(p[last..m.start()].to_string());
            seps.push(m.as_str().to_string());
            last = m.end();
        }
        segs.push(p[last..].to_string());
        // segs[0] はドライブ（"C:"）
        let mut out = String::new();
        let n = segs.len();
        let mut i;
        let mut mode = Mode::Other;
        let push_sep = |out: &mut String, i: usize| {
            if let Some(s) = seps.get(i) {
                out.push_str(s);
            }
        };
        if n >= 3 && segs[1].eq_ignore_ascii_case("Users") {
            out.push('~');
            push_sep(&mut out, 2);
            i = 3;
            mode = Mode::Home;
            if !segs[2].contains(MARK_OPEN) {
                self.stats.folders += 1;
            }
        } else {
            out.push_str(&segs[0]);
            push_sep(&mut out, 0);
            i = 1;
            if n >= 2 {
                let top = segs[1].to_ascii_lowercase();
                if ["program files", "program files (x86)", "windows", "programdata"].contains(&top.as_str()) {
                    mode = Mode::Keep;
                }
            }
        }
        let mut prev = String::new();
        while i < n {
            let seg = segs[i].clone();
            let is_last = i == n - 1;
            if seg.is_empty() {
                push_sep(&mut out, i);
                i += 1;
                continue;
            }
            let ascii = seg.chars().all(|c| c.is_ascii() && !c.is_ascii_control()) && !seg.contains(MARK_OPEN);
            let lower = seg.to_ascii_lowercase();
            let file_like = is_last && seg.contains('.');
            let keep_file = |exts: &[&str]| exts.iter().any(|e| lower.ends_with(e));
            let (kept, next_mode) = match mode {
                Mode::Keep => (ascii || PATH_WORDS.contains(&seg.as_str()), Mode::Keep),
                Mode::Home => {
                    if seg == "AppData" {
                        (true, Mode::AppData)
                    } else if HOME_KEEP.contains(&seg.as_str()) {
                        (true, Mode::Other)
                    } else {
                        (file_like && ascii && keep_file(KEEP_FILE_EXT), Mode::Other)
                    }
                }
                Mode::AppData => {
                    if APPDATA_KEEP.contains(&seg.as_str()) {
                        (true, Mode::AppDataChild)
                    } else {
                        (file_like && ascii && keep_file(KEEP_FILE_EXT), Mode::Other)
                    }
                }
                Mode::AppDataChild => {
                    if PLACE_NAMES.contains(&lower.as_str()) {
                        (true, Mode::Place)
                    } else if seg == "Packages" || seg == "Temp" || seg == "Programs" {
                        (true, if seg == "Packages" { Mode::Package } else { Mode::Other })
                    } else {
                        (file_like && ascii && keep_file(KEEP_FILE_EXT), Mode::Other)
                    }
                }
                Mode::Package => {
                    // パッケージの名前（Claude_pzs8sxrjxfjjc の形。人の名前は入らない）
                    static PK: OnceLock<Regex> = OnceLock::new();
                    let pk = re(&PK, r"^[A-Za-z0-9.]+_[a-z0-9]{13}$");
                    (pk.is_match(&seg), Mode::PackageInner)
                }
                Mode::PackageInner => {
                    if ["LocalCache", "Local", "Roaming", "LocalState", "RoamingState"].contains(&seg.as_str()) {
                        (true, Mode::AppDataChild)
                    } else {
                        (false, Mode::Other)
                    }
                }
                Mode::Place => {
                    let keep = (ascii
                        && (PLACE_KEEP_CHILDREN.contains(&lower.as_str())
                            || PLACE_KEEP_CHILDREN.contains(&prev.to_ascii_lowercase().as_str())
                            || (file_like && keep_file(PLACE_FILE_EXT))))
                        || PATH_WORDS.contains(&seg.as_str());
                    (keep, Mode::Place)
                }
                Mode::Other => (file_like && ascii && keep_file(KEEP_FILE_EXT), Mode::Other),
            };
            if kept {
                out.push_str(&seg);
            } else {
                self.stats.folders += 1;
                out.push_str(if file_like { "〈ファイル〉" } else { "〈フォルダー〉" });
            }
            mode = if kept { next_mode } else { Mode::Other };
            push_sep(&mut out, i);
            prev = seg;
            i += 1;
        }
        // 印の中に、前に置いた印（〈名前〉）が入っていたら戻してから包む
        let out = self.expand(&out);
        self.put(out)
    }

    /// 6. 決まった文
    fn templates(&mut self, s: &str) -> String {
        let mut out = s.to_string();
        for t in compiled_templates() {
            for _ in 0..50 {
                let Some(c) = t.regex.captures(&out) else { break };
                let whole = c.get(0).unwrap().range();
                let mut piece = String::new();
                let mut hole = 1;
                for part in &t.parts {
                    match part {
                        Part::Lit(l) => piece.push_str(&self.put(l.clone())),
                        Part::Hole(kind) => {
                            let v = c.get(hole).map(|m| m.as_str().to_string()).unwrap_or_default();
                            hole += 1;
                            match kind {
                                Hole::E => piece.push_str(&v),
                                Hole::W if WORDS.contains(&v.trim()) => piece.push_str(&self.put(v)),
                                Hole::W | Hole::V => {
                                    if v.trim().is_empty() {
                                        piece.push_str(&v);
                                    } else {
                                        self.stats.values += 1;
                                        let n = chars(&self.expand(&v));
                                        let m = self.put(format!("〈値 {n}字〉"));
                                        piece.push_str(&m);
                                    }
                                }
                            }
                        }
                    }
                }
                out.replace_range(whole, &piece);
            }
        }
        out
    }

    /// 7. 表に無い文（印の外に ASCII でない字が残った行）は、行の頭（時刻・プロセスの番号・エンジンの名前）の
    /// あとを丸ごと〈字 n〉にする。表に無い文に引用符なしで差し込まれた値は、ASCII でも見分けられないため
    fn rest(&mut self, s: &str) -> String {
        static R: OnceLock<Regex> = OnceLock::new();
        let r = re(&R, r"[^\x00-\x7F\x{E000}-\x{F8FF}]");
        let s: String = s.chars().map(|c| if c.is_ascii_control() && c != '\t' { '?' } else { c }).collect();
        if !r.is_match(&s) {
            return s;
        }
        static P: OnceLock<Regex> = OnceLock::new();
        let head = re(
            &P,
            r"^(?:\d{4}-\d\d-\d\d \d\d:\d\d:\d\d(?:\.\d+)? \[\d+\] )?(?:\x{E000}\d+\x{E001} pid=\d+: )?(?:\s*\d+: )?",
        );
        let cut = head.find(&s).map_or(0, |m| m.end());
        let n = chars(&self.expand(&s[cut..]));
        self.stats.chars += 1;
        let m = self.put(format!("〈字 {n}〉"));
        format!("{}{m}", &s[..cut])
    }

    /// 印を戻す（印の中の印も）
    fn expand(&self, s: &str) -> String {
        let mut out = s.to_string();
        for _ in 0..4 {
            if !out.contains(MARK_OPEN) {
                break;
            }
            let mut next = String::new();
            let mut it = out.char_indices().peekable();
            while let Some((_, c)) = it.next() {
                if c == MARK_OPEN {
                    let mut num = String::new();
                    for (_, d) in it.by_ref() {
                        if d == MARK_CLOSE {
                            break;
                        }
                        num.push(d);
                    }
                    match num.parse::<usize>().ok().and_then(|i| self.marks.get(i)) {
                        Some(m) => next.push_str(m),
                        None => next.push('?'),
                    }
                } else {
                    next.push(c);
                }
            }
            out = next;
        }
        out
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Keep,
    Home,
    AppData,
    AppDataChild,
    Package,
    PackageInner,
    Place,
    Other,
}

#[derive(Clone, Copy, Debug)]
enum Hole {
    E,
    V,
    W,
}

#[derive(Clone, Debug)]
enum Part {
    Lit(String),
    Hole(Hole),
}

struct Template {
    regex: Regex,
    parts: Vec<Part>,
}

fn split_template(t: &str) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut lit = String::new();
    let mut rest = t;
    while !rest.is_empty() {
        let hole = ["{e}", "{v}", "{w}"].iter().find(|h| rest.starts_with(**h));
        if let Some(h) = hole {
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(&mut lit)));
            }
            parts.push(Part::Hole(match *h {
                "{e}" => Hole::E,
                "{v}" => Hole::V,
                _ => Hole::W,
            }));
            rest = &rest[h.len()..];
        } else {
            let c = rest.chars().next().unwrap();
            lit.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    if !lit.is_empty() {
        parts.push(Part::Lit(lit));
    }
    parts
}

/// 表の文を正規表現に。字の多い文から当てる（短い文が長い文の一部をとらないように）
fn compiled_templates() -> &'static [Template] {
    static T: OnceLock<Vec<Template>> = OnceLock::new();
    T.get_or_init(|| {
        let mut list: Vec<&str> = TEMPLATES.to_vec();
        list.sort_by_key(|t| std::cmp::Reverse(chars(t)));
        list.into_iter()
            .map(|t| {
                let parts = split_template(t);
                let mut pattern = String::new();
                let count = parts.len();
                for (i, p) in parts.iter().enumerate() {
                    match p {
                        Part::Lit(l) => pattern.push_str(&regex::escape(l)),
                        Part::Hole(_) if i == count - 1 => pattern.push_str("(.*)"),
                        Part::Hole(_) => pattern.push_str("(.*?)"),
                    }
                }
                Template { regex: Regex::new(&pattern).expect("template"), parts }
            })
            .collect()
    })
}

/// 表の文の字の部分（文書の確かめで、残ってよい字として数える）
fn template_literals() -> Vec<String> {
    TEMPLATES
        .iter()
        .flat_map(|t| split_template(t))
        .filter_map(|p| match p {
            Part::Lit(l) => Some(l),
            Part::Hole(_) => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 文書と、最後の関門
// ---------------------------------------------------------------------------

/// 組み立てる文書。製品が書く字は `'static` の文だけを `own` で入れ、値は `ascii`（ASCII でない字は ?）か、
/// 網を通した `net` で入れる。最後の関門は、`own` で入れた文と表の文と印のほかの字が残っていないかを見る
#[derive(Default)]
struct Doc {
    text: String,
    own: Vec<&'static str>,
}

impl Doc {
    fn own(&mut self, s: &'static str) -> &mut Self {
        self.own.push(s);
        self.text.push_str(s);
        self
    }
    fn ascii(&mut self, s: &str) -> &mut Self {
        self.text.extend(s.chars().map(|c| if c.is_ascii() && (!c.is_ascii_control() || c == '\n') { c } else { '?' }));
        self
    }
    /// 網を通したあとの字（網の外から来た字はここに入れない）
    fn net(&mut self, s: &str) -> &mut Self {
        self.text.push_str(s);
        self
    }
    fn nl(&mut self) -> &mut Self {
        self.text.push('\n');
        self
    }
}

/// 最後の関門：残ってはいけない字が残っていれば、その数を返す（中身は返さない）
fn guard(doc: &str, own: &[&'static str], names: &[String]) -> Result<(), String> {
    let rest = leftover(doc, own);
    let left = rest.chars().filter(|c| !c.is_ascii()).count();
    if left > 0 {
        return Err(format!("伏せられない文字が {left} 文字残ったため、書き出しを中止しました"));
    }
    let lower = doc.to_lowercase();
    for n in names.iter().map(|n| n.trim()).filter(|n| n.chars().count() >= 3) {
        if lower.contains(&n.to_lowercase()) {
            return Err("ユーザー名または PC 名が残ったため、書き出しを中止しました".into());
        }
    }
    if doc.len() > MAX_BYTES {
        return Err("記録が 1MB を超えたため、書き出しを中止しました".into());
    }
    Ok(())
}

/// 許した字（自分の文・表の文・語・印）を抜いた残り
fn leftover(doc: &str, own: &[&'static str]) -> String {
    // 許した文（自分の文・表の文・語）を長い順に抜き、印は最後に抜く（自分の文の中に印の形が入っているもの
    // 「〈フォルダー〉・〈ファイル〉」がある。短い文を先に抜くと、長い文が割れて合わなくなる）
    let mut allowed: Vec<String> = own.iter().map(|s| s.to_string()).collect();
    allowed.extend(template_literals());
    allowed.extend(WORDS.iter().map(|s| s.to_string()));
    allowed.extend(PATH_WORDS.iter().map(|s| s.to_string()));
    allowed.extend([COLLAPSE_HEAD, COLLAPSE_TAIL, COLLAPSE2_HEAD, COLLAPSE2_TAIL, CUT_MARK].iter().map(|s| s.to_string()));
    allowed.retain(|s| !s.is_ascii());
    allowed.sort_by_key(|s| std::cmp::Reverse(s.len()));
    allowed.dedup();
    let mut rest = doc.to_string();
    for a in &allowed {
        if rest.contains(a.as_str()) {
            rest = rest.replace(a.as_str(), " ");
        }
    }
    mark_pattern().replace_all(&rest, " ").to_string()
}

/// ユーザー名と PC の名前（環境の値から）
pub fn machine_names() -> Vec<String> {
    ["USERNAME", "COMPUTERNAME", "USERDOMAIN"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .filter(|v| !v.trim().is_empty())
        .collect()
}

// ---------------------------------------------------------------------------
// 記録を読む
// ---------------------------------------------------------------------------

/// 行の頭の時刻（`02:07:41.333 [45076] …`。tsf.log・shim.log）
fn line_time(line: &str) -> Option<NaiveDateTime> {
    let head = line.get(..19)?;
    NaiveDateTime::parse_from_str(head, "%Y-%m-%d %H:%M:%S").ok()
}

/// 時刻つきの記録の、範囲の中の行（`.1` が先）。時刻の無い行は直前の行に付いていく
fn timed_lines(paths: &[PathBuf], from: NaiveDateTime, to: NaiveDateTime) -> Vec<String> {
    let mut out = Vec::new();
    for p in paths {
        let Ok(bytes) = std::fs::read(p) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let mut inside = false;
        for line in text.lines() {
            match line_time(line) {
                Some(t) => inside = t >= from && t <= to,
                None if line.trim().is_empty() => continue,
                None => {}
            }
            if inside {
                out.push(line.to_string());
            }
        }
    }
    out
}

/// 時刻の無い記録（engine-stderr.log）。ファイルが範囲の中で書かれていれば、末尾から `max` 行
fn untimed_tail(path: &Path, from: NaiveDateTime, max: usize) -> Option<Vec<String>> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let modified: chrono::DateTime<chrono::Local> = modified.into();
    if modified.naive_local() < from {
        return Some(Vec::new());
    }
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<String> = text.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect();
    let start = lines.len().saturating_sub(max);
    Some(lines[start..].to_vec())
}

/// 畳んだ行の印（網を通したあとに足す字。最後の関門で許す）
const COLLAPSE_HEAD: &str = "（同じ形の行があと ";
const COLLAPSE_TAIL: &str = " 行）";
const COLLAPSE2_HEAD: &str = "（同じ形の2行の組があと ";
const COLLAPSE2_TAIL: &str = " 組）";
/// 切った行の終わりの印
const CUT_MARK: &str = "…";

/// 同じ形（数字を除いて同じ）の行が続いたら、1行と「あと n 行」に畳む
fn collapse(lines: Vec<String>) -> Vec<String> {
    let shape = |s: &str| s.chars().map(|c| if c.is_ascii_digit() { 'N' } else { c }).collect::<String>();
    let mut out: Vec<String> = Vec::new();
    let mut run = 0usize;
    let mut last_shape = String::new();
    for line in lines {
        let sh = shape(&line);
        if !out.is_empty() && sh == last_shape {
            run += 1;
            continue;
        }
        if run > 0 {
            out.push(format!("  {COLLAPSE_HEAD}{run}{COLLAPSE_TAIL}"));
        }
        run = 0;
        last_shape = sh;
        out.push(line);
    }
    if run > 0 {
        out.push(format!("  {COLLAPSE_HEAD}{run}{COLLAPSE_TAIL}"));
    }
    collapse_pairs(out)
}

/// 2行の組がくり返したら、最初の組と「あと n 組」に畳む（エンジンは、起きるたびに2行を書く）
fn collapse_pairs(lines: Vec<String>) -> Vec<String> {
    let shape = |s: &str| s.chars().map(|c| if c.is_ascii_digit() { 'N' } else { c }).collect::<String>();
    let shapes: Vec<String> = lines.iter().map(|l| shape(l)).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let mut k = 0;
        if i + 1 < lines.len() && shapes[i] != shapes[i + 1] {
            while i + 2 * (k + 1) + 1 < lines.len()
                && shapes[i + 2 * (k + 1)] == shapes[i]
                && shapes[i + 2 * (k + 1) + 1] == shapes[i + 1]
            {
                k += 1;
            }
        }
        if k > 0 {
            out.push(lines[i].clone());
            out.push(lines[i + 1].clone());
            out.push(format!("  {COLLAPSE2_HEAD}{k}{COLLAPSE2_TAIL}"));
            i += 2 * (k + 1);
        } else {
            out.push(lines[i].clone());
            i += 1;
        }
    }
    out
}

/// 失敗の行の種類（統合の「失敗の種類」と同じ考え。先に当たったもの1つに数える）
const FAILURE_KINDS: &[(&str, &str)] = &[
    ("panic", "panic"),
    ("apply failed", "apply failed"),
    ("did not start", "did not start"),
    ("not applied", "not applied"),
    ("failed", "failed"),
    ("error", "error"),
];

#[derive(Debug, Clone)]
struct FailureGroup {
    kind: &'static str,
    count: usize,
    last: String,
    last_line: String,
}

fn failures(lines: &[String]) -> Vec<FailureGroup> {
    let mut groups: Vec<FailureGroup> = Vec::new();
    for line in lines {
        let lower = line.to_ascii_lowercase();
        // 「error=…」は答えの欄の名前（reader response … error=None）。欄でない error だけを数える
        let hit = |p: &str| {
            lower.match_indices(p).any(|(i, _)| p != "error" || !lower[i + p.len()..].starts_with('='))
        };
        let Some((_, kind)) = FAILURE_KINDS.iter().find(|(p, _)| hit(p)) else { continue };
        let time = line.get(5..19).filter(|_| line_time(line).is_some()).unwrap_or("").to_string();
        match groups.iter_mut().find(|g| g.kind == *kind) {
            Some(g) => {
                g.count += 1;
                g.last = time;
                g.last_line = line.clone();
            }
            None => groups.push(FailureGroup { kind, count: 1, last: time, last_line: line.clone() }),
        }
    }
    groups.sort_by(|a, b| b.last.cmp(&a.last));
    groups
}

/// 落ちた記録（Windows の「Application」の 1000・1001 のうち、Rittoku の部品か textinputframework.dll のもの）
#[derive(Debug, Clone, PartialEq)]
pub struct Crash {
    pub time: String,
    pub id: u32,
    pub app: String,
    pub module: String,
    pub code: String,
}

/// wevtutil の XML（`/f:xml`）から読む。入れるのは exe と部品の名前・例外の番号・時刻だけ
pub fn parse_crashes(xml: &str) -> Vec<Crash> {
    static EV: OnceLock<Regex> = OnceLock::new();
    let ev = re(&EV, r"(?s)<Event[ >].*?</Event>");
    static ID: OnceLock<Regex> = OnceLock::new();
    let id = re(&ID, r"<EventID[^>]*>(\d+)</EventID>");
    static TM: OnceLock<Regex> = OnceLock::new();
    let tm = re(&TM, r#"<TimeCreated SystemTime=['"]([^'"]+)['"]"#);
    static DA: OnceLock<Regex> = OnceLock::new();
    let da = re(&DA, r"(?s)<Data(?: [^>]*)?>(.*?)</Data>|<Data(?: [^>]*)?/>");
    let mut out = Vec::new();
    for e in ev.find_iter(xml) {
        let e = e.as_str();
        let Some(n) = id.captures(e).and_then(|c| c[1].parse::<u32>().ok()) else { continue };
        if n != 1000 && n != 1001 {
            continue;
        }
        let data: Vec<String> = da.captures_iter(e).map(|c| c.get(1).map(|m| xml_text(m.as_str())).unwrap_or_default()).collect();
        let (app, module, code) = if n == 1000 {
            (data.first().cloned(), data.get(3).cloned(), data.get(6).cloned())
        } else {
            // 1001（Windows エラー報告）：P1 が exe、P4 が部品、P7 が例外の番号
            (data.get(5).cloned(), data.get(8).cloned(), data.get(11).cloned())
        };
        let (Some(app), Some(module)) = (app, module) else { continue };
        let ours = |s: &str| {
            let l = s.to_ascii_lowercase();
            l.contains("rittoku") || l.contains("textinputframework.dll") || l.contains("setsuna")
        };
        if !(ours(&app) || ours(&module)) {
            continue;
        }
        let time = tm
            .captures(e)
            .and_then(|c| chrono::DateTime::parse_from_rfc3339(&c[1]).ok())
            .map(|t| t.with_timezone(&chrono::Local).format("%m-%d %H:%M:%S").to_string())
            .unwrap_or_default();
        let file_name = |s: &str| s.rsplit(['\\', '/']).next().unwrap_or(s).to_string();
        out.push(Crash { time, id: n, app: file_name(&app), module: file_name(&module), code: code.unwrap_or_default() });
    }
    out
}

fn xml_text(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// 範囲の中の落ちた記録（wevtutil。読むだけ）
#[cfg(windows)]
fn read_crashes(hours: u32) -> Vec<Crash> {
    use std::os::windows::process::CommandExt;
    let ms = u64::from(hours) * 3_600_000;
    let query = format!("*[System[(EventID=1000 or EventID=1001) and TimeCreated[timediff(@SystemTime) <= {ms}]]]");
    let exe = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("wevtutil.exe");
    let out = std::process::Command::new(exe)
        .args(["qe", "Application", &format!("/q:{query}"), "/f:xml", "/rd:true", "/c:300"])
        .creation_flags(0x0800_0000)
        .output();
    match out {
        Ok(o) => parse_crashes(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => Vec::new(),
    }
}

#[cfg(not(windows))]
fn read_crashes(_hours: u32) -> Vec<Crash> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// 環境
// ---------------------------------------------------------------------------

/// 読む所（試しは %TEMP% の下へ向ける）
#[derive(Debug, Clone)]
pub struct Places {
    /// 記録の置き場（%APPDATA%\rittoku-ime）
    pub logs: PathBuf,
    /// 入れた所（Program Files\rittoku-ime。設定のアプリの exe の隣）
    pub install: PathBuf,
    /// エンジンの置き場（%LOCALAPPDATA%\rittoku-ime）。版・先読みの設定
    pub state: Option<PathBuf>,
    /// config.toml
    pub config: Option<PathBuf>,
    /// 書き出し先（%APPDATA%\rittoku-ime\reports）
    pub out: PathBuf,
    /// Windows の「Application」の記録を読むか（試しでは切る）
    pub read_events: bool,
}

impl Places {
    /// 本物の置き場。`RITTOKU_REPORT_LOGS`・`RITTOKU_REPORT_INSTALL`・`RITTOKU_REPORT_OUT` で替えられる（試しの台本から）
    pub fn real(state: Option<PathBuf>) -> Option<Places> {
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
        let logs = env("RITTOKU_REPORT_LOGS").or_else(|| env("APPDATA").map(|a| a.join("rittoku-ime")))?;
        let install = env("RITTOKU_REPORT_INSTALL")
            .or_else(|| std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)))?;
        let out = env("RITTOKU_REPORT_OUT").unwrap_or_else(|| logs.join("reports"));
        let config = if env("RITTOKU_REPORT_LOGS").is_some() {
            Some(logs.join("config.toml"))
        } else {
            setsuna_core::config::config_dir().map(|d| d.join("config.toml"))
        };
        let read_events = std::env::var_os("RITTOKU_REPORT_NO_EVENTS").is_none();
        Some(Places { logs, install, state, config, out, read_events })
    }
}

fn read_text(p: &Path) -> Option<String> {
    let s = std::fs::read_to_string(p).ok()?;
    Some(s.trim_start_matches('\u{feff}').trim().to_string())
}

/// ASCII の名前の字だけ（版・モデルの名前。ほかの字が入れば「（読めない）」）
fn plain(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))).then(|| s.to_string())
}

fn sha12(p: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(p).ok()?;
    let d = Sha256::digest(&bytes);
    Some(d.iter().take(6).map(|b| format!("{b:02x}")).collect())
}

/// installed.toml の `key = "…"` の値（読むのはパスだけ）
fn installed_value(install: &Path, key: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(install.join("installed.toml")).ok()?;
    text.lines().find_map(|l| {
        let (k, v) = l.split_once('=')?;
        (k.trim() == key).then(|| PathBuf::from(v.trim().trim_matches('"')))
    })
}

/// 環境の欄の行（見出しは除く）。値は ASCII だけ、名前は `own` で
fn environment(doc: &mut Doc, id: &str, places: &Places) {
    doc.own("報告ID: ").ascii(id).nl();
    doc.own(FORMAT_LINE).nl();
    doc.own(PRODUCT_LINE).nl();
    let version = read_text(&places.install.join("版.txt"))
        .or_else(|| places.state.as_ref().and_then(|s| read_text(&s.join("版.txt"))))
        .and_then(|v| plain(&v));
    let previous = read_text(&places.install.join("前の版").join("版.txt"))
        .or_else(|| places.state.as_ref().and_then(|s| read_text(&s.join("前の版").join("版.txt"))))
        .and_then(|v| plain(&v));
    doc.own("版: ");
    match version {
        Some(v) => doc.ascii(&v),
        None => doc.own("（読めない）"),
    };
    if let Some(p) = previous {
        doc.own("（前の版 ").ascii(&p).own("）");
    }
    doc.nl();
    // 部品の頭12字（いま入っているファイルの SHA-256）
    let tsf = std::fs::read_to_string(places.install.join("core.txt"))
        .ok()
        .map(|s| s.trim_start_matches('\u{feff}').trim().to_string())
        .filter(|n| plain(n).is_some())
        .map(|n| places.install.join(n));
    let engine = installed_value(&places.install, "engine_exe").unwrap_or_else(|| places.install.join("rittoku-ime-core.exe"));
    let parts: [(&'static str, Option<PathBuf>); 5] = [
        ("TSF ", tsf),
        ("殻 ", Some(places.install.join("rittoku_ime_tsf_shim.dll"))),
        ("エンジン ", Some(engine)),
        ("先読み ", Some(places.install.join("rittoku-ime-sakiyomi.exe"))),
        ("設定のアプリ ", Some(places.install.join("rittoku-ime-settings.exe"))),
    ];
    doc.own("部品: ");
    for (i, (name, path)) in parts.iter().enumerate() {
        if i > 0 {
            doc.own("・");
        }
        doc.own(*name);
        match path.as_deref().and_then(sha12) {
            Some(h) => doc.ascii(&h),
            None => doc.own("（無い）"),
        };
    }
    doc.nl();
    // Windows・CPU・メモリー
    doc.own("Windows: ").ascii(&windows_version()).nl();
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    doc.own("CPU の論理コア: ").ascii(&cores.to_string()).nl();
    doc.own("メモリー: ").ascii(&memory_gb()).ascii(" GB").nl();
    // モデルと入り切り（config.toml は、この欄に要るものだけを読む）
    let cfg = places
        .config
        .as_ref()
        .and_then(|p| setsuna_core::config::Config::load_from_path(p).ok())
        .unwrap_or_default();
    let model = cfg
        .engine
        .model_manifest
        .clone()
        .or_else(|| installed_value(&places.install, "model_manifest"))
        .and_then(|p| p.file_name().map(|f| f.to_string_lossy().to_string()))
        .map(|f| f.trim_end_matches(".manifest.json").to_string())
        .and_then(|f| plain(&f));
    doc.own("変換のモデル: ");
    match model {
        Some(m) => doc.ascii(&m),
        None => doc.own("（既定）"),
    };
    doc.nl();
    let corrector = cfg.engine.corrector_manifest.is_some() || installed_value(&places.install, "corrector_manifest").is_some();
    let saki = places
        .state
        .as_ref()
        .and_then(|s| std::fs::read_to_string(s.join("先読み.json")).ok())
        .and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok())
        .and_then(|v| v["enabled"].as_bool())
        .unwrap_or(false);
    let switches: [(&'static str, bool); 7] = [
        ("先読み", saki),
        ("読みの直し役", corrector),
        // 元の 11365a6 で並べ直し（LM 再ランク）が消えたので、代わりに新しく入った迷う区切りの下線の入り切りを書く
        ("下線", cfg.frontend.mark_uncertain),
        ("ライブ変換", cfg.frontend.live_conversion.unwrap_or(false)),
        ("書き直し", cfg.rewriter.enabled),
        ("学習", cfg.learning.enabled),
        ("打った字の記録", cfg.diagnostics.log_typed_text),
    ];
    doc.own("入り切り: ");
    for (i, (name, on)) in switches.iter().enumerate() {
        if i > 0 {
            doc.own("・");
        }
        doc.own(*name).own(if *on { " 入" } else { " 切" });
    }
    doc.nl();
    doc.own("キーの並び: ");
    if cfg.frontend.romaji_table.contains("kana") {
        doc.own("かな");
    } else {
        doc.own("ローマ字");
    }
    match plain(&cfg.frontend.romaji_table) {
        Some(t) => doc.ascii(&format!(" ({t})")),
        None => doc.own("（自分の表）"),
    };
    doc.nl();
}

#[cfg(windows)]
fn windows_version() -> String {
    use std::os::windows::process::CommandExt;
    let exe = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
        .join("reg.exe");
    let get = |name: &str| -> Option<String> {
        let o = std::process::Command::new(&exe)
            .args(["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "/v", name])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&o.stdout).to_string();
        let line = text.lines().find(|l| l.trim_start().starts_with(name))?;
        let value = line.split_whitespace().last()?.to_string();
        Some(if let Some(h) = value.strip_prefix("0x") { u64::from_str_radix(h, 16).map(|n| n.to_string()).unwrap_or(value) } else { value })
    };
    let build = get("CurrentBuild").unwrap_or_default();
    let ubr = get("UBR").unwrap_or_default();
    let display = get("DisplayVersion").unwrap_or_default();
    let major = if build.parse::<u32>().unwrap_or(0) >= 22000 { "11" } else { "10" };
    format!("{major} {display} (build {build}.{ubr})")
}

#[cfg(not(windows))]
fn windows_version() -> String {
    "-".into()
}

#[cfg(windows)]
fn memory_gb() -> String {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
        format!("{:.0}", m.ullTotalPhys as f64 / (1u64 << 30) as f64)
    } else {
        "?".into()
    }
}

#[cfg(not(windows))]
fn memory_gb() -> String {
    "?".into()
}

// ---------------------------------------------------------------------------
// 組み立てる
// ---------------------------------------------------------------------------

/// 組み上げた記録
#[derive(Debug, Clone)]
pub struct Report {
    pub id: String,
    pub file_name: String,
    /// 前半（入力窓へ貼る分）。［要約コピー］で写すのはこれ
    pub summary: String,
    /// ファイル全体。［保存］で書くのはこの字のまま（組み直さない）
    pub document: String,
    pub stats: Stats,
    /// 記録ごとの、入れた行と省いた行
    pub sections: Vec<(String, usize, usize)>,
    pub crashes: usize,
}

/// 報告ID（`RIT-YYYYMMDD-xxxx`）。書き出すたびに作る
pub fn make_id(now: NaiveDateTime) -> String {
    const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; 4];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes);
    let tail: String = bytes.iter().map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect();
    format!("{ID_PREFIX}-{}-{tail}", now.format("%Y%m%d"))
}

/// 報告ID の形
pub fn valid_id(id: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^RIT-\d{8}-[a-z0-9]{4}$").is_match(id)
}

/// 範囲の名前（own で入れるため 'static）
fn range_label(hours: u32) -> &'static str {
    RANGES.iter().find(|(h, _)| *h == hours).map(|(_, l)| *l).unwrap_or("直近24時間")
}

/// 詳細に入れる記録1つ
struct Section {
    label: &'static str,
    lines: Vec<String>,
}

/// 要約の「記録（任意）」の欄の中身（見出しの下）
#[allow(clippy::too_many_arguments)]
fn record_section(
    summary: &mut Doc,
    id: &str,
    from: NaiveDateTime,
    now: NaiveDateTime,
    hours: u32,
    crashes: &[String],
    crash_total: usize,
    failure_groups: &[FailureGroup],
    shown_failures: usize,
) {
    summary.own("報告ID ").ascii(id).own(" の記録ファイル（").ascii(&format!("{id}.md")).own("）を添付").nl();
    summary
        .own("範囲: ")
        .ascii(&from.format("%Y-%m-%d %H:%M:%S").to_string())
        .own(" 〜 ")
        .ascii(&now.format("%Y-%m-%d %H:%M:%S").to_string())
        .own("（")
        .own(range_label(hours))
        .own("）")
        .nl();
    if crash_total == 0 {
        summary.own("落ちた記録: なし").nl();
    } else {
        summary.own("落ちた記録: ").ascii(&crash_total.to_string()).own("件（新しい順。時刻・番号・exe・部品・例外）").nl();
        for l in crashes {
            summary.own("- ").net(&cut(l, 160)).nl();
        }
        if crashes.len() < crash_total {
            summary.own("- ほかは添付の記録に").nl();
        }
    }
    if failure_groups.is_empty() {
        summary.own("失敗の行: 記録なし").nl();
        return;
    }
    let total: usize = failure_groups.iter().map(|g| g.count).sum();
    summary
        .own("失敗の行: ")
        .ascii(&failure_groups.len().to_string())
        .own("種類・計")
        .ascii(&total.to_string())
        .own("回（新しい順）")
        .nl();
    for g in &failure_groups[..shown_failures] {
        summary.own("- ").ascii(g.kind).own("：").ascii(&g.count.to_string()).own("回・最後 ").ascii(&g.last).nl();
        summary.own("  ").net(&cut(&g.last_line, 200)).nl();
    }
    if shown_failures < failure_groups.len() {
        summary.own("- ほかの種類は添付の記録に").nl();
    }
}

/// 記録を組み立てる（書かない）。`names` はユーザー名と PC の名前（網と最後の関門に）
pub fn build(places: &Places, hours: u32, now: NaiveDateTime, id: &str, names: &[String]) -> Result<Report, String> {
    if !valid_id(id) {
        return Err("報告ID の形が違います".into());
    }
    let hours = RANGES.iter().find(|(h, _)| *h == hours).map(|(h, _)| *h).unwrap_or(24);
    let from = now - ChronoDuration::hours(i64::from(hours));
    let mut net = Net::new(names);

    // 記録（範囲の中だけ）
    let logs = &places.logs;
    let mut sections: Vec<Section> = Vec::new();
    let tsf = timed_lines(&[logs.join("tsf.log.1"), logs.join("tsf.log")], from, now);
    let shim = timed_lines(&[logs.join("shim.log.1"), logs.join("shim.log")], from, now);
    let tsf: Vec<String> = tsf.iter().map(|l| net.line(l)).collect();
    let shim: Vec<String> = shim.iter().map(|l| net.line(l)).collect();
    let engine = untimed_tail(&logs.join("engine-stderr.log"), from, 3000)
        .unwrap_or_default()
        .iter()
        .map(|l| net.line(l))
        .collect::<Vec<_>>();
    let engine = collapse(engine);
    let check = places.install.join("本体の確かめ.txt");
    let check_lines = untimed_tail(&check, from, 80).unwrap_or_default().iter().map(|l| net.line(l)).collect::<Vec<_>>();
    let swap_log = places.state.as_ref().map(|s| s.join("殻の入れ替え.log"));
    let swap = swap_log
        .as_deref()
        .map(|p| timed_or_tail(p, from, now))
        .unwrap_or_default()
        .iter()
        .map(|l| net.line(l))
        .collect::<Vec<_>>();
    let failure_groups = failures(&[tsf.clone(), shim.clone()].concat());
    sections.push(Section { label: "### 入力の記録（tsf.log）", lines: tsf });
    sections.push(Section { label: "### 殻の記録（shim.log）", lines: shim });
    sections.push(Section {
        label: "### エンジンの記録（engine-stderr.log。行に時刻が無いので、範囲で切らずに新しい行から）",
        lines: engine,
    });
    sections.push(Section { label: "### 入れたときの確かめ（本体の確かめ.txt。範囲の中で書かれたときだけ）", lines: check_lines });
    sections.push(Section { label: "### 殻の入れ替えの記録（殻の入れ替え.log）", lines: swap });

    // 落ちた記録
    let crashes: Vec<Crash> = if places.read_events { read_crashes(hours) } else { Vec::new() };
    let crash_lines: Vec<String> = crashes
        .iter()
        .map(|c| net.line(&format!("{} {} {} {} {}", c.time, c.id, c.app, c.module, c.code)))
        .collect();

    // --- 要約 ---
    let mut summary = Doc::default();
    summary.own(HEADINGS[0]).nl();
    let env_start = summary.text.len();
    environment(&mut summary, id, places);
    if chars(&summary.text[env_start..]) > ENVIRONMENT_MAX_CHARS {
        return Err("環境の欄が上限を超えました".into());
    }
    summary.nl();
    for (h, hint) in HEADINGS[1..4].iter().zip(HINTS.iter()) {
        summary.own(*h).nl().own(*hint).nl().nl();
    }
    summary.own(HEADINGS[4]).nl();
    let record_start = summary.text.len();
    let own_start = summary.own.len();
    // 入りきらなければ、失敗の種類と落ちた記録を後ろ（古いほう）から減らす（統合と同じく、書き出しは止めない）
    let mut shown_failures = failure_groups.len();
    let mut shown_crashes = crash_lines.len().min(8);
    loop {
        summary.text.truncate(record_start);
        summary.own.truncate(own_start);
        record_section(&mut summary, id, from, now, hours, &crash_lines[..shown_crashes], crash_lines.len(), &failure_groups, shown_failures);
        let fits = chars(&summary.text[record_start..]) <= RECORD_MAX_CHARS && chars(&summary.text) <= SUMMARY_MAX_CHARS;
        if fits {
            break;
        }
        if shown_failures > 0 {
            shown_failures -= 1;
        } else if shown_crashes > 0 {
            shown_crashes -= 1;
        } else {
            return Err("要約が上限を超えました".into());
        }
    }
    let summary_text = summary.text.trim_end().to_string();

    // --- 文書 ---
    let mut doc = Doc::default();
    doc.own("# 障害報告用の記録 ").ascii(id).nl().nl();
    doc.own("- このファイル：Discord の /不具合報告 の「添付」に付けると、前半の「要約」で入力窓が埋まる（後半が詳細）").nl();
    doc.own("- 添付しないとき：前半の「要約」を入力窓へ、欄ごとに貼る").nl();
    doc.own("- 入れていないもの：打った字・学習・予測・辞書・作品の名前・設定の中身・クリップボード・ページやファイルの名前").nl();
    doc.nl().own("---").nl().nl().own("# 要約").nl().nl();
    doc.own.extend(summary.own.iter().copied());
    doc.net(&summary_text).nl();
    doc.nl().own("---").nl().nl().own("# 詳細").nl().nl();
    let s = net.stats.clone();
    doc.own("### 伏せたもの").nl();
    doc.own("- 打った字（引用符の中・name=\"…\"）: ").ascii(&s.typed.to_string()).own("か所 → 〈字 n〉・name_len=n").nl();
    doc.own("- 決まった文に入っていた作品や辞書の値: ").ascii(&s.values.to_string()).own("か所 → 〈値 n字〉").nl();
    doc.own("- そのほかの日本語などの字: ").ascii(&s.chars.to_string()).own("か所 → 〈字 n〉").nl();
    doc.own("- フォルダーとファイルの名前: ").ascii(&s.folders.to_string()).own("か所 → ~・〈フォルダー〉・〈ファイル〉").nl();
    doc.own("- Windows のユーザー名・PC の名前: ").ascii(&s.names.to_string()).own("か所 → 〈名前〉").nl();
    doc.own("- URL: ").ascii(&s.urls.to_string()).own("か所 → 〈URL〉・〈手元のURL〉").nl();
    doc.own("- 鍵らしき文字列: ").ascii(&s.secrets.to_string()).own("か所 → 〈鍵らしき文字列〉・〈SID〉").nl();
    doc.nl();
    if !crash_lines.is_empty() {
        doc.own("### 落ちた記録（Windows の Application の 1000・1001 のうち、Rittoku の部品か textinputframework.dll のもの）").nl().nl();
        doc.own("~~~text").nl();
        for l in &crash_lines {
            doc.net(l).nl();
        }
        doc.own("~~~").nl().nl();
    }

    // 上限：小さい記録から順に、残りを等分して割り当てる（新しい行を残す。統合と同じ）
    let overhead = doc.text.len() + 512 * (sections.len() + 1);
    let mut budget = MAX_BYTES.saturating_sub(overhead);
    let mut order: Vec<(usize, usize)> = sections
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.lines.iter().map(|l| l.len() + 1).sum()))
        .collect();
    order.sort_by_key(|(_, size)| *size);
    let mut fitted: Vec<(usize, usize)> = vec![(0, 0); sections.len()];
    for (pos, (i, _)) in order.iter().enumerate() {
        let share = budget / (order.len() - pos);
        let lines = &sections[*i].lines;
        let mut used = 0;
        let mut start = lines.len();
        while start > 0 && used + lines[start - 1].len() + 1 <= share {
            used += lines[start - 1].len() + 1;
            start -= 1;
        }
        fitted[*i] = (start, lines.len() - start);
        budget = budget.saturating_sub(used);
    }
    let mut counts = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        let (start, kept) = fitted[i];
        doc.own(section.label).nl().nl();
        if start > 0 {
            doc.own("（大きさの上限のため、古い").ascii(&start.to_string()).own("行を省きました）").nl().nl();
        }
        if kept == 0 {
            doc.own("（この範囲の記録はありません）").nl();
        } else {
            doc.own("~~~text").nl();
            for l in &section.lines[start..] {
                doc.net(l).nl();
            }
            doc.own("~~~").nl();
        }
        doc.nl();
        counts.push((section.label.trim_start_matches("### ").to_string(), kept, start));
    }

    #[cfg(test)]
    LAST_DOC.with(|d| *d.borrow_mut() = Some((doc.text.clone(), doc.own.clone())));
    guard(&doc.text, &doc.own, names)?;
    guard(&summary_text, &summary.own, names)?;
    Ok(Report {
        id: id.to_string(),
        file_name: format!("{id}.md"),
        summary: summary_text,
        document: doc.text,
        stats: net.stats.clone(),
        sections: counts,
        crashes: crash_lines.len(),
    })
}

/// 時刻つきの行があれば範囲で、無ければ（範囲の中で書かれたときだけ）末尾から
fn timed_or_tail(p: &Path, from: NaiveDateTime, to: NaiveDateTime) -> Vec<String> {
    let text = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    if text.lines().any(|l| line_time(l).is_some()) {
        timed_lines(&[p.to_path_buf()], from, to)
    } else {
        untimed_tail(p, from, 80).unwrap_or_default()
    }
}

/// 行を字数で切る（網を通したあとの行。印の途中で切らないよう、印の終わりまで含める）
fn cut(s: &str, max: usize) -> String {
    if chars(s) <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max).collect();
    if let Some(open) = out.rfind('〈') {
        if !out[open..].contains('〉') {
            out.truncate(open);
        }
    }
    out.push_str(CUT_MARK);
    out
}

/// 書き出す（`report.document` をそのまま。組み直さない）。返すのは書いたファイル
pub fn save(places: &Places, report: &Report) -> std::io::Result<PathBuf> {
    if !valid_id(&report.id) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "id"));
    }
    std::fs::create_dir_all(&places.out)?;
    let path = places.out.join(&report.file_name);
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, report.document.as_bytes())?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// 画面との受け渡し
// ---------------------------------------------------------------------------

/// 画面に見せた記録（［保存］で書くのはこれ）と、保存したファイル
#[derive(Default)]
pub struct Session {
    pub shown: Option<Report>,
    pub saved: Option<PathBuf>,
    /// クリップボードの持ち主にする窓（設定のアプリの窓。窓なしで開くと、写すのに落ちることがある）
    pub hwnd: isize,
}

impl Session {
    /// `report_*` の頼み。重い組み立ては呼ぶ側がスレッドで（`report_make`）
    pub fn handle(&mut self, places: Option<&Places>, action: &str, message: &Value) -> Option<Value> {
        let Some(places) = places else {
            return Some(json!({"type": "report", "available": false}));
        };
        match action {
            "report_load" => Some(json!({
                "type": "report",
                "available": true,
                "ranges": RANGES.iter().map(|(h, l)| json!({"hours": h, "label": l})).collect::<Vec<_>>(),
            })),
            "report_save" => {
                let Some(r) = self.shown.as_ref().filter(|r| message["id"].as_str() == Some(r.id.as_str())) else {
                    return Some(json!({"type": "report_saved", "ok": false, "status": "表示中の記録がありません。もう一度［記録書き出し］を押してください"}));
                };
                Some(match save(places, r) {
                    Ok(p) => {
                        self.saved = Some(p.clone());
                        json!({"type": "report_saved", "ok": true, "id": r.id, "file": r.file_name, "path": p.display().to_string(),
                               "status": format!("{} を保存しました", r.file_name)})
                    }
                    Err(e) => json!({"type": "report_saved", "ok": false, "status": format!("保存できませんでした: {e}")}),
                })
            }
            "report_discord" | "report_copy_path" => {
                let Some(p) = self.saved.clone() else {
                    return Some(json!({"type": "report_steps", "ok": false, "status": "先に［保存］を押してください"}));
                };
                let copied = clipboard::set(self.hwnd, &p.display().to_string());
                if action == "report_discord" {
                    let _ = open_https(BUG_REPORT_CHANNEL_URL);
                }
                Some(json!({
                    "type": "report_steps",
                    "ok": copied,
                    "steps": DISCORD_STEPS,
                    "status": if copied { "記録ファイルの場所をコピーしました" } else { "場所をコピーできませんでした" },
                }))
            }
            "report_join" => {
                let _ = open_https(COMMUNITY_DISCORD_URL);
                None
            }
            "report_copy_summary" => {
                let Some(r) = self.shown.as_ref() else { return None };
                let ok = clipboard::set(self.hwnd, &r.summary);
                Some(json!({"type": "report_status", "ok": ok, "status": if ok { "要約をコピーしました" } else { "コピーできませんでした" }}))
            }
            "report_folder" => {
                let _ = std::fs::create_dir_all(&places.out);
                open_folder(&places.out);
                None
            }
            _ => None,
        }
    }

    /// 組み上げた記録を画面へ（中身はそのまま見せる）
    pub fn shown_reply(&mut self, result: Result<Report, String>) -> Value {
        match result {
            Ok(r) => {
                let v = json!({
                    "type": "report_built",
                    "ok": true,
                    "id": r.id,
                    "file": r.file_name,
                    "document": r.document,
                    "stats": stats_json(&r.stats),
                });
                self.shown = Some(r);
                self.saved = None;
                v
            }
            Err(e) => {
                self.shown = None;
                json!({"type": "report_built", "ok": false, "status": e})
            }
        }
    }
}

fn stats_json(s: &Stats) -> Value {
    json!({"typed": s.typed, "values": s.values, "chars": s.chars, "folders": s.folders, "names": s.names, "urls": s.urls, "secrets": s.secrets})
}

/// 画面なしで書き出す（試しの台本から。`--write-report [--hours N] --out <結果の JSON>`）
pub fn headless(places: Option<Places>, hours: u32) -> Value {
    let Some(places) = places else {
        return json!({"ok": false, "error": "置き場が分からない"});
    };
    let now = chrono::Local::now().naive_local();
    let id = make_id(now);
    match build(&places, hours, now, &id, &machine_names()) {
        Ok(r) => match save(&places, &r) {
            Ok(p) => json!({"ok": true, "id": r.id, "path": p.display().to_string(), "bytes": r.document.len(),
                            "stats": stats_json(&r.stats), "crashes": r.crashes,
                            "sections": r.sections.iter().map(|(l, k, d)| json!({"label": l, "lines": k, "dropped": d})).collect::<Vec<_>>()}),
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        },
        Err(e) => json!({"ok": false, "error": e}),
    }
}

fn open_https(url: &str) -> std::io::Result<()> {
    if url != BUG_REPORT_CHANNEL_URL && url != COMMUNITY_DISCORD_URL {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "url"));
    }
    #[cfg(feature = "gui")]
    {
        setsuna_rewrite::open_browser(url)
    }
    #[cfg(not(feature = "gui"))]
    {
        Ok(())
    }
}

fn open_folder(p: &Path) {
    #[cfg(windows)]
    {
        let explorer = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("explorer.exe");
        let _ = std::process::Command::new(explorer).arg(p).spawn();
    }
    #[cfg(not(windows))]
    let _ = p;
}

pub mod clipboard {
    /// 字をクリップボードへ（Windows の CF_UNICODETEXT）
    #[cfg(windows)]
    pub fn set(hwnd: isize, text: &str) -> bool {
        use windows::Win32::Foundation::{HANDLE, HWND};
        use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
        use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
        use windows::Win32::System::Ole::CF_UNICODETEXT;
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            if hwnd == 0 || OpenClipboard(HWND(hwnd as *mut core::ffi::c_void)).is_err() {
                return false;
            }
            let ok = (|| -> Option<()> {
                EmptyClipboard().ok()?;
                let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
                let ptr = GlobalLock(mem) as *mut u16;
                if ptr.is_null() {
                    return None;
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                let _ = GlobalUnlock(mem);
                SetClipboardData(u32::from(CF_UNICODETEXT.0), HANDLE(mem.0)).ok()?;
                Some(())
            })()
            .is_some();
            let _ = CloseClipboard();
            ok
        }
    }

    #[cfg(not(windows))]
    pub fn set(_hwnd: isize, _text: &str) -> bool {
        false
    }
}

#[cfg(test)]
thread_local! {
    static LAST_DOC: std::cell::RefCell<Option<(String, Vec<&'static str>)>> = const { std::cell::RefCell::new(None) };
}

/// 試しだけ：関門で止まった文書の、残った字のまわり（作り物の記録でだけ呼ぶ）
#[cfg(test)]
fn leftover_for_test(places: &Places, id: &str, names: &[String]) -> String {
    let _ = build(places, 24, chrono::NaiveDateTime::parse_from_str("2026-11-28 12:00:00", "%Y-%m-%d %H:%M:%S").unwrap(), id, names);
    LAST_DOC.with(|d| {
        let Some((doc, own)) = d.borrow().clone() else { return String::new() };
        let rest = leftover(&doc, &own);
        rest.lines().filter(|l| !l.is_ascii()).map(|l| l.trim().to_string()).collect::<Vec<_>>().join(" | ")
    })
}

#[cfg(test)]
mod tests;
