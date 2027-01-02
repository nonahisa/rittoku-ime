//! 変換の流れ（試しの画面の server.py の convert・commit・guess_reading・check_homophones と同じ決まり）。
//!
//! 1. Aster の候補 → 読みと食い違うものを後ろへ（照らし合わせ）
//! 2. 作品辞書・登録した語（台詞の中では一人称と口癖も）を、読み全体なら先頭、一部なら上位3候補の語の境目に差し込む
//! 3. 学習した語を同じく差し込む
//! 4. zenz で上位10件を並べ替え（Aster の順位を 0.5 ずつ重んじる）、学習の語ごとの書き分けを 3 倍で足す
//! 5. 同じ読みで前に確定した書き方を先頭へ
//! 6. 台詞の外の一人称・口癖は4番目、方言は2番目（台詞）か4番目、ジャンルの語は4番目、英語は2番目、日付・時刻は5番目から（その読みのふつうの語〔昨日・今日…〕より上には置かない。place_extra）に足す

use crate::data::{self, Learn, Terms};
use crate::text::{all_hira, clen, has_term, passes, substitute};
use crate::zenz::Zenz;
use crate::{hira, kata, Base, Word};
use anyhow::Result;
use chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ConvertReq {
    pub reading: String,
    pub context: String,
    pub work: String,
    pub genre: String,
    pub dialect: String,
    pub dialogue: bool,
    #[serde(default = "yes")]
    pub zenz: bool,
    #[serde(default = "yes")]
    pub learn: bool,
    /// 打ち間違いを直した読みの変換を「もしかして」として足すか（IME の殻からは、打っている途中でないときだけ）
    #[serde(default = "yes")]
    pub typo: bool,
    /// 前に出ている原稿エディターが縦書きか（統合の知らせの vertical。VS Code で打つときだけ。分からなければ None）
    #[serde(default)]
    pub vertical: Option<bool>,
    /// 日付・時刻の候補を足さない（設定「日付・時刻の変換候補」が切のとき）
    #[serde(default)]
    pub no_dates: bool,
}
fn yes() -> bool {
    true
}

#[derive(Serialize)]
pub struct Cand {
    pub text: String,
    pub src: String,
}
#[derive(Serialize)]
pub struct ConvertOut {
    pub cands: Vec<Cand>,
    pub ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pref_n: Option<i64>,
}

pub struct Core {
    pub base: Base,
    pub zenz: Option<Zenz>,
    /// いちばん新しい答えの、打った読みと直し役（Nandina）の直した読み。返事の `corrected_reading` に書く（元の setsuna-engine と同じ欄）。
    /// フロントエンドは、この読みを綴る候補も読みに合う候補として扱う（無いと、直した読みの候補を後ろへ回す）
    pub shown_corrected: Option<(String, String)>,
    terms: HashMap<String, Terms>,
    speech: HashMap<String, Terms>,
    learns: HashMap<String, Learn>,
    /// 最後に見た「作品・アプリの学習を消去」の印（`record::cleared_stamp`。まだ一度も読めていなければ None）
    cleared_seen: Option<u64>,
    /// まだ学習のファイルへ書けていない確定（読み, 字, 作品）。次の確定のときに書く
    unsaved: Vec<(String, String, String, Change)>,
    homo: Vec<Vec<(String, String)>>,
    kata_en: HashMap<String, Vec<String>>,
    /// zenz で並べ替える候補の数（試しの画面との比べは10、IME の殻からは5）
    pub zenz_top: usize,
    /// IME の殻から来た前の頼み（読みと時刻）。打っている途中かを見る
    last_req: Option<(String, Instant)>,
    /// 殻の learning.jsonl を前に見たときの大きさ（変わったら取り込む）
    shell_seen: u64,
    /// もう1つのエンジンがロックを持っているのを、見始めた時刻と最後に見た時刻／最後に書き直しを試した時刻
    other_writes: Option<(Instant, Instant)>,
    unsaved_tried: Option<Instant>,
    /// ほかの機械の記録（受け渡しで足したもの）の大きさ。変わったら学習を読み直す
    foreign_seen: u64,
    /// 文脈をくれないアプリのための、直前に確定した字（`heard`）
    recent: Recent,
    /// 直前の頼みで、zenz で並べ替えたか（記録に書く）
    pub zenz_used: bool,
    /// 直前の頼みの文脈の出どころと字数（記録に書く。中身は書かない）
    pub ctx_from: &'static str,
    pub ctx_len: usize,
    /// 作品とアプリの辞書の選び方（計画 4.2）と、統合が知らせた作品の読み先（鍵ごと）
    picker: crate::pick::Picker,
    srcs: HashMap<String, crate::pick::WorkRef>,
    /// 直前の頼みで、辞書と学習が何で決まったか（記録に書く。作品やアプリの名前は書かない）
    pub pick_why: &'static str,
    /// 前の頼みで決まった学習の鍵（作品の番号か app-<プロセス>）。確定の知らせで、試しの作品（test-）を見分ける
    pub last_work: String,
    /// 直前の頼みで使った縦書きの印（頼みの記録に書く）
    pub pick_vertical: Option<bool>,
    /// 直前の答えの候補ごとの、エンジンが位置を決めた印（`pins_of`。殻へ candidate_pinned で渡す）
    pub last_pinned: Vec<bool>,
    /// 直前に変換した読みの、変換モデルの点（読み、字 → 点）。同じ読みでも文脈ごとに測り直した物だけを持つ（`unfit_of`）
    last_model: Option<(String, HashMap<String, f32>)>,
    /// 判断2：直前の読みの核の候補の点（読み、字 → Aster の点）。殻へ candidate_scores で渡す
    last_scores: Option<(String, HashMap<String, f32>)>,
    /// 直前の変換で足した「もしかして」（読みと、直した字）。作者が元の読みのまま確定したかを見る
    typo_shown: Option<(String, String)>,
    /// 直前の convert で、作品の辞書の語が先頭に無かったか（「もしかして」を出してよいか）
    head_empty: bool,
    /// 「もしかして」の判定を読みごとに覚える（文脈なしなので同じ読みなら同じ答え）
    typo_seen: HashMap<String, Option<String>>,
    /// 前の答え（並べ直しの頼みで、同じ読みを zenz でもう一度並べずに返す）
    last_ans: Option<LastAns>,
    /// 読みを推した用語（作品ごと。D0246）
    guessed: HashMap<String, Guessed>,
    /// 作品の本文（別のスレッドが読む）
    bodies: HashMap<std::path::PathBuf, Body>,
    /// 直前の頼みで、前の答えをそのまま返したか（記録に書く）
    pub reused: bool,
}

/// 文脈をくれないアプリ（記録で、文脈が空の変換のあと次も空だったのが 40 回）で、前に確定した字を文脈の代わりにする。
/// 使うのは、フロントエンドが確定の知らせ（compat.rs の notice）で渡した字だけ。前は、読みが替わったら1位を確定したと見込んでいて、
/// 打ちかけのローマ字（「ことw」→「ことわ」）や消した字まで積み、次の変換がそれに引きずられた
#[derive(Default)]
struct Recent {
    /// いまの変換の読みと1位（「もしかして」を断ったかを見る）
    pending: Option<(String, String)>,
    /// 前の変換のアプリ（小文字）と、そのアプリが文脈をくれなかったか
    app: String,
    no_context: bool,
    /// 文脈をくれないアプリで確定した字（後ろ 80 字まで）
    text: String,
    at: Option<Instant>,
    /// すぐ前の確定の番号・読み・字（字は Backspace で消した分を引いた残り）
    last: Option<(u64, String, String)>,
    /// 文脈の代わりに使う文脈（同じ変換の continue_beam でも同じものを使う）
    used: String,
}

impl Recent {
    fn forget(&mut self) {
        self.text.clear();
        self.last = None;
        self.at = None;
    }

    /// 変換の頼みが来た。アプリが替わったか、アプリが文脈をくれたら、覚えた字は使わない
    fn asked(&mut self, app: &str, no_context: bool) {
        let app = app.to_lowercase();
        if app != self.app || !no_context {
            self.forget();
        }
        self.app = app;
        self.no_context = no_context;
    }

    fn fresh(&self, now: Instant) -> bool {
        self.at.is_some_and(|t| now.saturating_duration_since(t).as_secs() < RECENT_SECS)
    }

    /// 確定の知らせ。文脈をくれないアプリの分だけ覚える
    fn committed(&mut self, app: &str, id: u64, reading: &str, text: &str, now: Instant) {
        if !self.no_context || app.to_lowercase() != self.app {
            self.forget();
            return;
        }
        if !self.fresh(now) {
            self.text.clear();
        }
        // 同じ読みを打ち直して確定した。前の字は消された物なので、残すと次の変換が引きずられる
        if clen(reading) >= 3 && self.retyping(reading) {
            self.text = self.without_last().to_string();
        }
        self.text = tail(&format!("{}{text}", self.text), 80);
        self.last = Some((id, reading.to_string(), text.to_string()));
        self.at = Some(now);
    }

    /// 確定した字を Backspace で消した知らせ。`left` は残った字
    fn retracted(&mut self, id: u64, left: &str) {
        let Some((_, _, text)) = self.last.as_mut().filter(|(last, _, _)| *last == id) else { return };
        match self.text.strip_suffix(text.as_str()) {
            Some(head) => {
                self.text = format!("{head}{left}");
                *text = left.to_string();
            }
            // 80 字で切れて合わないとき
            None => self.forget(),
        }
    }

    /// アプリへ通したキーで、カーソルの前の字が消えた知らせ（前の字を見せないアプリの分）。`chars` が無ければ、もう分からないので全部捨てる
    fn erased(&mut self, app: &str, chars: Option<usize>) {
        if app.to_lowercase() != self.app {
            return;
        }
        let Some(n) = chars else { return self.forget() };
        for _ in 0..n {
            // 「…」は3字にして覚えている（context_form）
            let cut = if self.text.ends_with("...") { 3 } else { 1 };
            let Some(gone) = self.text.chars().next_back() else { break };
            // いくつかの字で1つに見える字（絵文字・結合文字）は、何字消えたか分からない
            if gone >= '\u{1F000}' || matches!(gone, '\u{200D}' | '\u{3099}' | '\u{309A}' | '\u{FE00}'..='\u{FE0F}' | '\u{0300}'..='\u{036F}') {
                return self.forget();
            }
            for _ in 0..cut {
                self.text.pop();
                if let Some((_, _, t)) = self.last.as_mut() {
                    t.pop();
                }
            }
        }
    }

    /// すぐ前の確定と同じ読みを打っているか（続きまで・途中までも）。短い読み（助詞など）は見ない
    fn retyping(&self, reading: &str) -> bool {
        let typed = reading.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        self.last.as_ref().is_some_and(|(_, r, _)| clen(r) >= 3 && !typed.is_empty() && (typed.starts_with(r.as_str()) || r.starts_with(typed)))
    }

    /// 覚えた字から、すぐ前の確定を除いた物
    fn without_last(&self) -> &str {
        self.last.as_ref().map_or(self.text.as_str(), |(_, _, t)| self.text.strip_suffix(t.as_str()).unwrap_or(""))
    }

    /// `reading` を変換するときの、文脈の代わり。すぐ前の確定と同じ読みを打っているときは、その確定を除く：
    /// 消したことを教えてくれないアプリで、誤って確定した字を消して打ち直すと、誤った字に引きずられるため
    fn context_for(&self, reading: &str, now: Instant) -> String {
        if !self.fresh(now) {
            return String::new();
        }
        let text = if self.retyping(reading) { self.without_last() } else { &self.text };
        tail(text, RECENT_CHARS)
    }
}

/// 全角の英数字・記号と空白を半角に。フロントエンドは頼みの読みと文脈を NFKC にして送るが、確定の知らせの字は打ったままなので、形をそろえる
fn half_width(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .collect()
}

/// 確定した字を、フロントエンドが送る文脈と同じ形に。読みと違い、「…」も「...」になる（読みは打ったまま残す。postprocess.rs の engine_nfkc）
fn context_form(s: &str) -> String {
    half_width(s).replace('…', "...").replace('‥', "..").replace('￥', "¥")
}

/// 前に確定した字を文脈の代わりに使う長さと、使える間（これより前のものは別の欄のものかもしれないので使わない）
const RECENT_CHARS: usize = 40;
const RECENT_SECS: u64 = 60;
/// 書けずに待たせておく確定の数の上限
const UNSAVED_MAX: usize = 200;
/// 学習への1件の直し
#[derive(Clone, Copy)]
enum Change {
    /// 忘れる（Ctrl+Delete・設定の一覧の［削除］）。true：この読みと書き方だけ（一覧から）
    Forget(bool),
    /// 1回選んだ（2回目から数える。D0233）
    Pick,
    /// 続けて確定した語をつないだ物を1回（「雲」「歩」→「雲歩」。丸ごと1語として数える。D0246）
    Joined,
    /// この回数を足す。true：丸ごと1語として（つないで覚えた語を戻すとき）
    Add(u32, bool),
}
/// 判断2：核の答えに無い1番目の候補（作品辞書の語など）に、核のいちばん良い点より足す点（フロントエンドの下線の幅 3.0 を越える）
const UNSEEN_TOP_LEAD: f32 = 4.0;
/// 前の文で決まる同音語（`homonyms.tsv`）で、覚えた語を2番目へ下げる点の差（作品と会話の文 8,710 件の測り ：
/// 3 なら、覚えた別の語で外れていた分の 63% が直り、覚えた語が正しかった文を外すのは 1.7%）
const HOMONYM_LEAD: f32 = 3.0;
/// 読みの全体が同じ物を覚えているときの境（D0233「どの変換も2回で覚える」を優先して、広く取る）
const HOMONYM_LEAD_WHOLE: f32 = 4.0;
/// 「きのう」だけの読みで、「昨日」を「機能」の先に出す点の差（前の字なし 1.1・「、」のあと 1.8。「新しい」のあとは 3.3、「変換の」のあとは 6.7）
const KINOU_LEAD: f32 = 2.5;
/// 「もしかして」を出すか（元の読みの1位の点 `s0`、直した読みの1位の点 `s1`）。どちらかに合うとき（測って決めた）：
/// - 元がとても悪く（−2.0 以下）、差が大きい（1.5 以上）。直した読みは −2.0 以上でよい（もろちん −3.12 → 勿論 −1.53）
/// - 直した読みがほぼ満点（−0.05 以上）で、差が 1.0 以上（がっうこ −1.22 → 学校 −0.00）
/// 外す例：あかんて −1.85 → 赤点 −0.68、うめえ −1.96 → 目上 −0.21、ばかやろう −1.53 → 早かろう −0.11、なんでやねん −1.36 → −0.65（方言・崩した台詞）
/// `s0`・`s1` は `Core::typo_natural`（もっともらしさ）。直した読みのほうが 1.0 以上よく、-0.3 より悪くないときだけ
/// 「おもしいろ → おもしろい」は出ない（1番目「重し色」−0.53、直した「面白い」−0.14）。差を 0.5 まで緩めても出ず、わざとの書き方 4 つに誤って出た。
/// 数字は動かさない
pub fn typo_gate(s0: f32, s1: f32) -> bool {
    s1 - s0 >= 1.0 && s1 >= -0.3
}
/// 「もしかして」を置く順位（0 から数えて 4 = 5番目）
const TYPO_SLOT: usize = 1;

/// 新しい変換の読みか（前の読みに字を足した・消したのでない。消して1〜2字に戻ったときも新しい変換とみる）
pub fn new_composition(prev: &str, r: &str) -> bool {
    !(r.starts_with(prev) || prev.starts_with(r)) || (clen(r) <= 2 && clen(prev) >= clen(r) + 2)
}
fn tail(s: &str, n: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    c[c.len().saturating_sub(n)..].iter().collect()
}

/// 候補の中の「なん」＋（で・だ・の・と）を「何」にした形（1か所ずつ。前の字が「な」「ん」「み」のときは「みんな」「なんなん」などなので替えない）
pub fn nan_to_nani(c: &str) -> Vec<String> {
    let ch: Vec<char> = c.chars().collect();
    let mut out = vec![];
    for i in 0..ch.len().saturating_sub(2) {
        if ch[i] == 'な' && ch[i + 1] == 'ん' && matches!(ch[i + 2], 'で' | 'だ' | 'の' | 'と') && !(i > 0 && matches!(ch[i - 1], 'な' | 'ん' | 'み')) {
            let s: String = ch[..i].iter().chain(['何'].iter()).chain(ch[i + 2..].iter()).collect();
            out.push(s);
        }
    }
    out
}

/// 候補の中の「なに」「ナニ」を「何」にした形（作者の報告「なにしましょうか が 何しましょうか にならない」。
/// Diphylleia は「なに」のあとに「し」「て」が続くと「何」の形を作らない）。
/// 替えるのは、「なに」の前が語の切れ目（文の頭・漢字・カタカナ・記号・助詞の1字）で、
/// 後ろが文の終わりか、助詞・「し」「す」「さ」「せ」・「やって」の「や」などの1字のときだけ。「みなに」「なにわ」「なにげない」は替えない
pub fn nani_to_nani(c: &str) -> Vec<String> {
    let ch: Vec<char> = c.chars().collect();
    let mut out = vec![];
    let n = ch.len();
    for i in 0..n.saturating_sub(1) {
        let kana = (ch[i] == 'な' && ch[i + 1] == 'に') || (ch[i] == 'ナ' && ch[i + 1] == 'ニ');
        if !kana {
            continue;
        }
        // 前：文の頭・助詞の1字・記号や空白（漢字やカタカナのすぐあとは、その語の続きのことが多いので替えない：見なに→見何 にしない）
        let before_ok = i == 0 || {
            let p = ch[i - 1];
            matches!(p, 'は' | 'が' | 'を' | 'に' | 'で' | 'も' | 'と' | 'の' | 'へ' | 'や' | 'か' | 'ね' | 'よ' | 'て' | 'っ')
                || !(('ぁ'..='ゖ').contains(&p) || ('ァ'..='ヺ').contains(&p) || ('一'..='鿿').contains(&p) || p == '々')
        };
        // 後ろ：文の終わり・助詞や「し」「す」などのかな1字・記号（漢字が続くとき〔はなに水〕は替えない）
        let after_ok = i + 2 == n || {
            let a = ch[i + 2];
            matches!(a, 'し' | 'す' | 'さ' | 'せ' | 'を' | 'が' | 'も' | 'か' | 'に' | 'で' | 'と' | 'や' | 'よ' | 'ゆ' | 'ひ' | 'ご' | 'っ' | 'そ' | 'こ' | 'ぞ' | 'ら' | 'け' | 'ー' | 'ぃ' | 'ぉ')
                || !(('ぁ'..='ゖ').contains(&a) || ('ァ'..='ヺ').contains(&a) || ('一'..='鿿').contains(&a) || a == '々')
        };
        // 「なにげ（ない）」「なにわ」「なにとぞ」は替えない（何気ない・浪速・何卒は辞書が出す）
        let rest: String = ch[i + 2..].iter().collect();
        let word = rest.starts_with('げ') || rest.starts_with('わ') || rest.starts_with("とぞ");
        if before_ok && after_ok && !word {
            let s: String = ch[..i].iter().chain(['何'].iter()).chain(ch[i + 2..].iter()).collect();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

/// 中点（・）だけの読みを、三点リーダー（…）・二点リーダー（‥）にした形。中点3つで「…」1つ、2つで「‥」1つ
pub fn dot_leaders(reading: &str) -> Vec<String> {
    let n = reading.chars().count();
    if n < 2 || !reading.chars().all(|c| c == '・') {
        return vec![];
    }
    let mut out = vec![];
    if n % 3 == 0 {
        out.push("…".repeat(n / 3));
    }
    if n % 2 == 0 {
        out.push("‥".repeat(n / 2));
    }
    out
}

/// 読みから出す記号の表（MS-IME などで読みから出るもののうち、文章でよく使うもの）
pub fn symbols_of(reading: &str) -> &'static [&'static str] {
    match reading {
        "みぎ" => &["→"],
        "ひだり" => &["←"],
        "うえ" => &["↑"],
        "した" => &["↓"],
        "やじるし" => &["→", "←", "↑", "↓", "⇒", "⇔", "↔"],
        "ならば" => &["⇒"],
        "まる" => &["○", "●", "◎", "〇"],
        "しかく" => &["□", "■", "◇", "◆"],
        "さんかく" => &["△", "▲", "▽", "▼"],
        "ほし" => &["☆", "★"],
        "こめ" | "こめじるし" => &["※"],
        "おんぷ" => &["♪", "♫"],
        "はーと" => &["♡", "♥"],
        "ばつ" | "かける" => &["×"],
        "わる" => &["÷"],
        "から" => &["〜"],
        "てん" => &["…", "‥", "・"],
        "さんてん" | "さんてんりーだー" => &["…"],
        "だっしゅ" => &["―"],
        "おなじ" | "どう" => &["々", "〃"],
        "ゆうびん" => &["〒"],
        "ど" => &["°"],
        "ぷらすまいなす" => &["±"],
        "かっこ" => &["「」", "『』", "（）", "【】", "〈〉", "《》"],
        _ => &[],
    }
}

/// 打ち間違いを直した読みの見込み（読みから1か所だけ違うもの）：隣り合うかなの入れ替わり（おもしいろ→おもしろい）と、
/// 同じかなの1字の重ね（ここころ→こころ）。ひらがなだけの3〜12字の読みのときだけ
pub fn typo_variants(reading: &str) -> Vec<String> {
    let r: Vec<char> = reading.chars().collect();
    let n = r.len();
    if !(3..=12).contains(&n) || !r.iter().all(|c| ('ぁ'..='ゖ').contains(c) || *c == 'ー') {
        return vec![];
    }
    let mut out: Vec<String> = vec![];
    let mut push = |v: Vec<char>| {
        let s: String = v.into_iter().collect();
        if s != reading && !out.contains(&s) {
            out.push(s);
        }
    };
    for i in 0..n - 1 {
        // 小さいかな・ー・っ・ん は前の字と組むので、入れ替えると読めない形になりやすい。前へは動かさない
        let bad = |c: char| "ぁぃぅぇぉゃゅょゎっーん".contains(c);
        if r[i] != r[i + 1] && !bad(r[i + 1]) {
            let mut v = r.clone();
            v.swap(i, i + 1);
            push(v);
        }
    }
    for i in 1..n {
        // 3つ以上の並び（ああああ・ーーー）はわざと伸ばした形なので触らない
        let run3 = (i >= 2 && r[i - 2] == r[i]) || (i + 1 < n && r[i + 1] == r[i]);
        if r[i] == r[i - 1] && !run3 {
            let mut v = r.clone();
            v.remove(i);
            push(v);
        }
    }
    out
}

/// 記号1字の読みの仲間（このリポジトリで作った表）。
/// 1つ目の組の頭が読みと同じか、読みの半角・全角の片割れと同じ組を使い、無ければその字を含む最初の組を使う。
/// 括弧は、殻が確定した字の開き括弧に合わせて閉じ括弧を足すので、『 を選べば 』 も付く
const SYMBOL_GROUPS: &[&[&str]] = &[
    &["「", "『", "（", "(", "【", "〈", "《", "〔", "［", "[", "｛", "{", "“", "‘", "〝"],
    &["」", "』", "）", ")", "】", "〉", "》", "〕", "］", "]", "｝", "}", "”", "’", "〟"],
    &["！", "!", "‼", "⁉", "¡"],
    &["？", "?", "⁇", "⁈", "⁉", "¿"],
    &["＂", "\"", "“", "”", "〝", "〟", "″"],
    &["＇", "'", "‘", "’", "′"],
    &["＃", "#", "♯", "№"],
    &["￥", "¥", "\\", "＼", "＄", "$"],
    &["＄", "$", "￠", "￡", "€", "￥"],
    &["％", "%", "‰"],
    &["＆", "&"],
    &["＊", "*", "※", "×", "★", "☆", "♪"],
    &["＋", "+", "±", "∓"],
    &["、", "，", ",", "､"],
    &["。", "．", ".", "｡"],
    &["ー", "－", "-", "―", "‐", "−", "—", "〜", "～"],
    &["・", "･", "…", "‥", "／", "/"],
    &["／", "/", "・", "÷", "＼"],
    &["：", ":", "∵", "∴"],
    &["；", ";"],
    &["＜", "<", "〈", "《", "≪", "≦", "←"],
    &["＞", ">", "〉", "》", "≫", "≧", "→"],
    &["＝", "=", "≒", "≠", "≡", "≦", "≧"],
    &["＠", "@"],
    &["＼", "\\", "￥", "¥"],
    &["＾", "^"],
    &["＿", "_", "―"],
    &["｀", "`"],
    &["｜", "|", "‖", "¦"],
    &["～", "~", "〜", "ー"],
    &["〜", "～", "~", "ー"],
    &["…", "‥", "⋯"],
    &["‥", "…"],
];

/// 「 で始まる2字以上の読みで、候補 `top` の頭の 「 を 『 にした形（「かれは → 『彼は）。当てはまらなければ None
pub fn double_quote_form(reading: &str, top: &str) -> Option<String> {
    let rest = top.strip_prefix('「')?;
    (reading.starts_with('「') && reading.chars().count() >= 2 && !rest.is_empty()).then(|| format!("『{rest}"))
}

/// 半角の記号なら全角の、全角なら半角の片割れ（無ければ None）
fn width_twin(c: char) -> Option<char> {
    match c {
        '!'..='~' => char::from_u32(c as u32 - 0x21 + 0xFF01),
        '！'..='～' => char::from_u32(c as u32 - 0xFF01 + 0x21),
        _ => None,
    }
}

/// 記号1字の読み（記号のキーを押してスペース）の候補：打った字を先に、半角・全角の片割れ、仲間の記号。記号でなければ空
pub fn one_symbol(reading: &str) -> Vec<String> {
    let mut it = reading.chars();
    let (Some(c), None) = (it.next(), it.next()) else { return vec![] };
    // 英字・数字は記号でない（「ー」は Unicode では字の仲間なので、is_alphanumeric では見ない。表に無い字は下で空になる）
    if c.is_ascii_alphanumeric() {
        return vec![];
    }
    let twin = width_twin(c).filter(|t| !t.is_ascii_alphanumeric());
    let tw = twin.map(|t| t.to_string());
    let g = SYMBOL_GROUPS
        .iter()
        .find(|g| g[0] == reading || tw.as_deref() == Some(g[0]))
        .or_else(|| SYMBOL_GROUPS.iter().find(|g| g.contains(&reading)));
    let Some(g) = g else { return vec![] };
    let mut out = vec![reading.to_string()];
    for s in tw.iter().map(String::as_str).chain(g.iter().copied()) {
        if !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    }
    out
}

fn cut<T: Clone>(v: &[T], a: usize, b: usize) -> Vec<T> {
    v[a.min(v.len())..b.min(v.len())].to_vec()
}
fn any_in(reading: &str, t: &Terms) -> bool {
    t.iter().any(|(_, r)| reading.contains(r.as_str()))
}

/// 待たせてある選びを、終わる前に書き切る（強制の終わりでは動かない）
impl Drop for Core {
    fn drop(&mut self) {
        if !self.unsaved.is_empty() {
            let _lock = data::write_lock();
            self.see_cleared();
            let _ = self.write_unsaved();
        }
    }
}

impl Core {
    pub fn new(base: Base, zenz: Option<Zenz>) -> Self {
        Self { base, zenz, shown_corrected: None, last_model: None, terms: HashMap::new(), speech: HashMap::new(), learns: HashMap::new(), cleared_seen: None, unsaved: vec![], other_writes: None, unsaved_tried: None, homo: data::homophones(), kata_en: data::kata_en(), zenz_top: 10, last_req: None, shell_seen: 0, foreign_seen: 0, recent: Recent::default(), zenz_used: false, ctx_from: "", ctx_len: 0, picker: Default::default(), srcs: HashMap::new(), pick_why: "", last_work: String::new(), pick_vertical: None, last_pinned: vec![], last_scores: None, typo_shown: None, head_empty: true, typo_seen: HashMap::new(), last_ans: None, guessed: HashMap::new(), bodies: HashMap::new(), reused: false }
    }
    /// 作品の手がかり（統合の作品辞書・フォルダー）を、IME の頼みと同じように持たせる（辞書チューニングの③④が本文を変換するとき）
    pub fn set_src(&mut self, key: &str, w: crate::pick::WorkRef) {
        self.srcs.insert(key.to_string(), w);
    }
    /// 作品の語。統合が知らせた作品なら、核向けの辞書（無ければその作品のフォルダーの設定資料）。アプリの鍵なら無し。
    /// ほかは前の形（作品のフォルダーの名前）
    fn work_terms(&mut self, work: &str) -> Terms {
        if work.starts_with("app-") {
            return vec![];
        }
        let src = self.srcs.get(work).cloned();
        let ck = format!("{work}|{}", src.as_ref().map_or("", |w| w.hash.as_str()));
        if let Some(t) = self.terms.get(&ck) {
            return t.clone();
        }
        let t = match &src {
            Some(w) => match w.dict.as_ref().and_then(|p| data::dict_terms(p)) {
                Some((t, bad)) => {
                    if bad > 0 {
                        eprintln!("[novel-ime-core] 作品の辞書で使わなかった行：{bad}");
                    }
                    t
                }
                None => w.dir.as_ref().map(|d| data::work_terms_in(d)).unwrap_or_default(),
            },
            None => data::work_terms(work),
        };
        // 同じ作品の前の版（ハッシュの違う辞書）の分は捨てる（統合は保存のたびに回数が替わり、ハッシュも替わる）
        let pre = format!("{work}|");
        self.terms.retain(|k, _| !k.starts_with(&pre));
        self.terms.insert(ck, t.clone());
        t
    }
    /// 統合の辞書の「本文でよく使う語」（`data::dict_frequent`）。統合が知らせた作品だけ
    fn work_frequent(&mut self, work: &str) -> Terms {
        let Some(w) = self.srcs.get(work).cloned() else { return vec![] };
        let Some(p) = w.dict.as_ref() else { return vec![] };
        let ck = format!("よく使う語|{work}|{}", w.hash);
        if let Some(t) = self.terms.get(&ck) {
            return t.clone();
        }
        let t = data::dict_frequent(p);
        let pre = format!("よく使う語|{work}|");
        self.terms.retain(|k, _| !k.starts_with(&pre));
        self.terms.insert(ck, t.clone());
        t
    }
    /// 読みの無い用語の、推した読み（表記, 読み, 本文に出る回数）。設定資料には書かない。
    /// 1回の頼みで使うのは数ミリ秒まで（語が数百あるので、残りは次の頼みで続ける）。推した読みは、辞書が替わっても持ち越す
    fn guessed_terms(&mut self, work: &str) -> Vec<(String, String, u64)> {
        let Some(w) = self.srcs.get(work).cloned() else { return vec![] };
        let Some(p) = w.dict.as_ref() else { return vec![] };
        if self.guessed.get(work).is_none_or(|g| g.hash != w.hash) {
            let known = self.work_terms(work);
            // いま読めなければ、前の辞書の分をそのまま使い、次の頼みでもう一度読む
            if let Some((names, people)) = data::dict_noreading(p) {
                let old = self.guessed.remove(work).unwrap_or_default();
                let mut g = Guessed { hash: w.hash.clone(), people, ..Default::default() };
                for (name, n) in names {
                    if known.iter().any(|(k, _)| *k == name) {
                        continue;
                    }
                    let was = old.done.iter().find(|d| d.0 == name);
                    if let Some(d) = was {
                        g.done.push((name.clone(), d.1.clone(), n));
                    }
                    // 人物の行が替わったら推し直す（済むまでは前の読みを使う）
                    if was.is_none() || old.people != g.people || old.todo.iter().any(|t| t.0 == name) {
                        g.todo.push((name, n));
                    }
                }
                // 本文に多く出る語から
                g.todo.sort_by_key(|(_, n)| *n);
                self.guessed.insert(work.to_string(), g);
            }
        }
        let t0 = Instant::now();
        let base = &self.base;
        let Some(g) = self.guessed.get_mut(work) else { return vec![] };
        while let Some((name, n)) = g.todo.pop() {
            let r = guess_term(&name, &g.people, &|t| base.analyze(t));
            match g.done.iter_mut().find(|d| d.0 == name) {
                Some(d) => d.1 = r,
                None => g.done.push((name, r, n)),
            }
            if t0.elapsed().as_millis() >= 5 {
                break;
            }
        }
        g.done.iter().filter(|(_, r, _)| !r.is_empty()).cloned().collect()
    }
    /// 作品の本文に `word` が出る回数。まだ読めていないときは None。1時間ごとに読み直す（読み終わるまでは前の物で数える）
    fn count_in_body(&mut self, work: &str, word: &str) -> Option<u64> {
        let dir = self.srcs.get(work)?.dir.clone()?;
        let b = self.bodies.entry(dir.clone()).or_default();
        if b.at.is_none_or(|t| t.elapsed().as_secs() > 3600) {
            let cell = std::sync::Arc::new(std::sync::OnceLock::new());
            b.next = Some(cell.clone());
            b.at = Some(Instant::now());
            std::thread::spawn(move || {
                let _ = cell.set(data::body_text(&dir));
            });
        }
        if b.next.as_ref().is_some_and(|n| n.get().is_some()) {
            b.text = b.next.take();
            b.counts.clear();
        }
        let text = b.text.as_ref()?.get()?;
        Some(*b.counts.entry(word.to_string()).or_insert_with(|| data::count_word(text, word)))
    }
    /// 推した用語を並びに当てる。本文に3回以上出る語は1番目に、ほかは2番目に。
    /// 作者が選んだ・登録した・設定資料に読みのある語は替えない。同じ読みの別の漢字の語が本文にもよく出る（用語の5分の1以上）ときも2番目まで
    fn apply_guessed(&mut self, q: &ConvertReq, order: &mut Vec<String>, src: &mut HashMap<String, String>, known: &Terms) {
        const STRONG: u64 = 3;
        const RIVAL: u64 = 5;
        if q.work.is_empty() || order.is_empty() {
            return;
        }
        let all = self.guessed_terms(&q.work);
        let near: Vec<(String, String, u64)> = all.into_iter().filter(|(_, r, _)| q.reading.contains(r.as_str())).collect();
        if near.is_empty() {
            return;
        }
        let (chosen, near) = {
            let l = self.learner(&q.work);
            // 作者が別の読みで打って覚えた・登録した語は、推しを捨てる
            let near: Vec<_> = near.into_iter().filter(|(w, r, _)| l.reading_of(w).is_none_or(|k| k == *r) && !known.iter().any(|(k, kr)| k == w && kr != r)).collect();
            let mut chosen = if q.learn { l.words_dict() } else { vec![] };
            if q.learn {
                chosen.extend(l.ruby_dict());
            }
            (chosen, near)
        };
        let mut words = self.base.analyze(&order[0]);
        // 打った読みの全体が用語なら、いまの1番目を丸ごと1語と見て比べる。解析器は1番目の字を、打った読みと違う読みに
        // 読むことがあり（氷結刃 → ひょうけつやいば）、読みの突き合わせでは外れる
        if near.iter().any(|(_, r, _)| *r == q.reading) && words.iter().map(|w| w.r.as_str()).collect::<String>() != q.reading {
            words = vec![Word { s: order[0].clone(), r: q.reading.clone() }];
        }
        let (mut strong, mut weak): (Terms, Terms) = (vec![], vec![]);
        for (w, r, n) in &near {
            if *n >= STRONG { &mut strong } else { &mut weak }.push((w.clone(), r.clone()));
        }
        // 替える前の語が本文によく出るかは、先に数えておく（下の閉じた所からは self を触れない）
        let mut rivals: HashMap<String, Option<u64>> = HashMap::new();
        for i in 0..words.len() {
            let (mut acc, mut surf) = (String::new(), String::new());
            for w in &words[i..words.len().min(i + 6)] {
                acc.push_str(&w.r);
                surf.push_str(&w.s);
                if !rivals.contains_key(&surf) && strong.iter().any(|(t, r)| *r == acc && *t != surf) {
                    let n = self.count_in_body(&q.work, &surf);
                    rivals.insert(surf.clone(), n);
                }
            }
        }
        let mut ok = |surf: &str, term: &str, mid: bool| {
            let n = near.iter().find(|(w, _, _)| w == term).map_or(0, |x| x.2);
            // 替える所に、作者が選んだ・示した語が入っていて、用語にはその語が無いなら替えない
            let keeps = |w: &str| w == surf || clen(w) >= 2 && surf.contains(w) && !term.contains(w);
            !mid && !chosen.iter().chain(known).any(|(w, _)| keeps(w)) && rivals.get(surf).copied().flatten().is_some_and(|c| c.saturating_mul(RIVAL) < n)
        };
        let top = crate::text::put_guessed(&words, &strong, &mut ok, &mut weak);
        let base_words = match &top {
            Some(v) => self.base.analyze(v),
            None => words,
        };
        if let Some(v) = top {
            order.retain(|c| *c != v);
            order.insert(0, v.clone());
            src.insert(v, GUESSED.into());
        }
        if let Some(v) = crate::text::put_guessed(&base_words, &weak, &mut |_, _, _| true, &mut vec![]) {
            if !cut(order, 0, 2).contains(&v) {
                order.retain(|c| *c != v);
                // 2番目が作者の学習・作品辞書・よく使う語なら、その次
                let at = if order.get(1).is_some_and(|c| src.get(c).is_some_and(|s| s != "核")) { 2 } else { 1 };
                order.insert(at.min(order.len()), v.clone());
                src.insert(v, GUESSED.into());
            }
        }
    }
    fn speech_terms(&mut self, work: &str) -> Terms {
        if work.starts_with("app-") {
            return vec![];
        }
        let dir = self.srcs.get(work).and_then(|w| w.dir.clone());
        self.speech
            .entry(work.to_string())
            .or_insert_with(|| match &dir {
                Some(d) => data::speech_terms_in(d),
                None => data::speech_terms(work),
            })
            .clone()
    }
    /// 設定のアプリで作品・アプリの学習が消されていたら、持っている分も捨てる（まだ書けていない確定も、消す前の物なので書かない）
    fn see_cleared(&mut self) {
        let Some(stamp) = crate::record::cleared_stamp() else { return };
        if self.cleared_seen != Some(stamp) {
            // 初めて読めただけなら、消されたのではない
            if self.cleared_seen.is_some() {
                self.unsaved.clear();
            }
            self.cleared_seen = Some(stamp);
            self.learns.clear();
            self.last_ans = None;
        }
    }
    fn learner(&mut self, work: &str) -> &mut Learn {
        self.see_cleared();
        // ほかの機械の学習を受け取っていたら、読み直す（核を起こし直さなくてよい）
        let fs = crate::record::foreign_stamp();
        if fs != self.foreign_seen {
            self.foreign_seen = fs;
            self.learns.clear();
        }
        // 渡した文章から覚えたものが増えた・消えたら、その作品の学習を読み直す
        if self.learns.get(work).is_some_and(|l| l.text_stamp != crate::textlearn::stamp(work)) {
            self.learns.remove(work);
        }
        self.learns.entry(work.to_string()).or_insert_with(|| Learn::load(work))
    }
    fn texts(&mut self, reading: &str, context: &str) -> Result<Vec<String>> {
        Ok(self.base.candidates(reading, context)?.into_iter().map(|c| c.text).collect())
    }
    fn analyze_many(&self, texts: &[String]) -> Vec<Vec<Word>> {
        texts.iter().map(|t| self.base.analyze(t)).collect()
    }

    pub fn convert(&mut self, q: &ConvertReq) -> Result<ConvertOut> {
        let t0 = Instant::now();
        let reading = q.reading.as_str();
        let perf = crate::paths::var_os("NOVEL_IME_PERF").is_some();
        let mut marks: Vec<(&str, f64)> = vec![];
        let mut mark = |name: &'static str, marks: &mut Vec<(&str, f64)>| if perf { marks.push((name, t0.elapsed().as_secs_f64() * 1000.0)) };
        let raw_c = self.base.candidates(reading, &q.context)?;
        // 直し役（Nandina）が読みを直したときは、直した読みに合う候補も、読みに合うものとして扱う
        let corrected = self.base.last_corrected.clone();
        self.shown_corrected = corrected.clone().map(|c| (reading.to_string(), c));
        let fits = |c: &str| passes(c, reading) || corrected.as_deref().is_some_and(|r| passes(c, r));
        let top_score = raw_c.iter().find(|c| passes(&c.text, reading)).or(raw_c.first()).map(|c| c.score);
        let mut model: HashMap<String, f32> = HashMap::new();
        for c in raw_c.iter().filter(|c| c.score.is_finite()) {
            let e = model.entry(c.text.clone()).or_insert(c.score);
            *e = e.max(c.score);
        }
        // 変換モデルの点で、`a` が `b` をどれだけ上回るか（答えに無い候補は、いちばん低い点より 1 低く見る。`scores_for` と同じ）
        let low = model.values().copied().fold(f32::INFINITY, f32::min) - 1.0;
        let lead = |a: &str, b: &str| model.get(a).copied().unwrap_or(low) - model.get(b).copied().unwrap_or(low);
        self.last_model = Some((reading.to_string(), model.clone()));
        let raw: Vec<String> = raw_c.into_iter().map(|c| c.text).collect();
        mark("aster", &mut marks);
        let fix = if q.typo { self.typo_fix(reading, &q.context, top_score, &q.work)? } else { None };
        mark("typo", &mut marks);
        let ok: Vec<String> = raw.iter().filter(|c| fits(c)).cloned().collect();
        let mut cands = ok.clone();
        cands.extend(raw.iter().filter(|c| !ok.contains(c)).cloned());
        let mut src: HashMap<String, String> = cands.iter().map(|c| (c.clone(), "核".to_string())).collect();
        let mut head: Vec<String> = vec![];

        // 上の候補がもう辞書や学習の書き方なら、差し替えた下の候補より先に置く（NOVEL_IME_KEEP_TERM_CAND=0 で前の形）
        let keep = crate::paths::var("NOVEL_IME_KEEP_TERM_CAND").map_or(true, |v| v != "0");
        let mut terms: Terms = if q.work.is_empty() { vec![] } else { self.work_terms(&q.work) };
        for (w, r) in data::user_words(&q.work) {
            data::put(&mut terms, &w, &r);
        }
        let sp: Terms = if q.work.is_empty() { vec![] } else { self.speech_terms(&q.work) };
        let in_sp = |w: &str| sp.iter().any(|(a, _)| a == w);
        if q.dialogue {
            for (w, r) in &sp {
                data::put(&mut terms, w, r);
            }
        }
        if !terms.is_empty() {
            for (w, r) in &terms {
                if r == reading {
                    head.push(w.clone());
                    src.insert(w.clone(), if in_sp(w) { "台詞の語" } else { "作品辞書" }.into());
                }
            }
        }
        mark("dict", &mut marks);
        let not_head: Vec<String> = cands.iter().filter(|c| !head.contains(c)).cloned().collect();
        // zenz で並べ替える数（多いほど遅い。打鍵ごとに呼ばれるので既定は5。NOVEL_IME_ZENZ_TOP で替えられる）
        let top = crate::paths::var("NOVEL_IME_ZENZ_TOP").ok().and_then(|v| v.parse().ok()).unwrap_or(self.zenz_top);
        let mut body = cut(&not_head, 0, top);
        let rest = cut(&not_head, top, not_head.len());
        let mut zs: Option<HashMap<String, f64>> = None;
        self.zenz_used = false;
        if q.zenz && !body.is_empty() {
            if let Some(z) = self.zenz.as_mut() {
                self.zenz_used = true;
                let s = z.scores(reading, &q.context, &body)?;
                zs = Some(body.iter().enumerate().map(|(j, c)| (c.clone(), s[j] as f64 - 0.5 * j as f64)).collect());
            }
        }
        mark("zenz", &mut marks);
        // 前の文で決まる同音語（感じ／漢字 など）は、覚えた語でも、変換モデルが1番目の語をはっきり良いと見るなら2番目へ（D0301：
        // 「漢字に」を覚えたあと、「接続する感じかもしれない」が「漢字かもしれない」になった）
        let mut held: Option<String> = None;
        if q.learn && !body.is_empty() {
            let an = self.analyze_many(&body);
            if !an.is_empty() && an.len() == body.len() {
                let base: HashMap<String, f64> = zs.clone().unwrap_or_else(|| body.iter().enumerate().map(|(j, c)| (c.clone(), -0.5 * j as f64)).collect());
                let lr = self.learner(&q.work);
                // 前の文に合わない同音語は、覚えた分を足さない（D0301。下の `held`）
                let off = |j: usize| lead(&body[0], &body[j]) > HOMONYM_LEAD && crate::text::homonyms_differ(&an[0], &an[j]);
                zs = Some(
                    body.iter()
                        .enumerate()
                        .map(|(j, c)| {
                            let d = lr.delta(&an[0], &an[j]);
                            if d > 0.0 && off(j) {
                                held.get_or_insert_with(|| c.clone());
                                return (c.clone(), base[c]);
                            }
                            (c.clone(), base[c] + 3.0 * d)
                        })
                        .collect(),
                );
            }
        }
        if let Some(z) = &zs {
            if !z.is_empty() {
                body.sort_by(|a, b| z[b].partial_cmp(&z[a]).unwrap_or(std::cmp::Ordering::Equal));
            }
        }
        mark("learn", &mut marks);
        // 作品辞書・学習・よく使う語の差し替えは、zenz と学習で並べたあとの上から3つに当てる（
        // 並べる前の上から3つに当てると、差し替えた候補が zenz を通らずに先頭へ出て、zenz が下げた候補（採集→最終 など）が1位になった）
        let text_head = crate::paths::var("NOVEL_IME_TEXT_HEAD").is_ok_and(|v| v == "1");
        let sorted: Vec<String> = body.iter().chain(&rest).cloned().collect();
        let cands = sorted.clone();
        let head0 = head.len();
        if !terms.is_empty() {
            if any_in(reading, &terms) && !cands.is_empty() {
                let top3 = cut(&cands, 0, 3);
                for (c, ws) in top3.iter().zip(self.analyze_many(&top3)) {
                    // 辞書の語を全部いっしょに差し替えた候補を、いちばん先に（1つの変換に語が2つあると、1つずつの差し替えでは片方しか当たらない。
                    // 上の候補が片方だけもう合っていると、その候補が先に出て、もう片方が外れたままだった）
                    if let Some(v) = crate::text::substitute_all(&ws, &terms) {
                        if !head.contains(&v) {
                            let tag = if q.dialogue && sp.iter().any(|(x, _)| v.contains(x.as_str())) { "作品辞書（台詞）" } else { "作品辞書" };
                            src.insert(v.clone(), tag.into());
                            head.push(v);
                        }
                    }
                    // 上の候補がもう作品辞書の語の書き方なら、その候補を先に（下の候補を差し替えたものが、その上へ出ないように）
                    if keep && has_term(&ws, &terms) && !head.contains(c) {
                        src.insert(c.clone(), "作品辞書".into());
                        head.push(c.clone());
                    }
                    for v in substitute(&ws, reading, &terms) {
                        if !head.contains(&v) {
                            let tag = if q.dialogue && sp.iter().any(|(x, _)| v.contains(x.as_str())) { "作品辞書（台詞）" } else { "作品辞書" };
                            src.insert(v.clone(), tag.into());
                            head.push(v);
                        }
                    }
                }
            }
        }
        // かな2字の読みの学習は、読みの全体が同じときだけ先頭へ。ほかの言葉の中では2番目へ（下の `weak`。
        // 「した→下」が「でした→で下」「りました→リマ下」のように、別の言葉の中まで1位で差し替わっていた）
        let mut weak: Terms = vec![];
        if q.learn && !cands.is_empty() {
            // 句読点やかぎ括弧が付いただけの読み（「おれ。」）も、読みの全体と見る
            let bare = reading.trim_matches(|c: char| "、。，．！？!?「」『』（）()…・".contains(c));
            let (short, mut lw): (Terms, Terms) = self.learner(&q.work).words_dict().into_iter().partition(|(_, r)| clen(r) <= 2 && r != bare);
            weak = short;
            for (w, r) in self.learner(&q.work).ruby_dict() {
                if !lw.iter().any(|(a, _)| *a == w) {
                    lw.push((w, r));
                }
            }
            if text_head {
                for (w, r) in self.learner(&q.work).text_dict() {
                    if !lw.iter().any(|(a, _)| *a == w) {
                        lw.push((w, r));
                    }
                }
            }
            if !lw.is_empty() && any_in(reading, &lw) {
                let top3 = cut(&cands, 0, 3);
                let (homo, other): (Terms, Terms) = lw.iter().cloned().partition(|(w, r)| crate::text::is_homonym(w, r));
                let an = self.analyze_many(&top3);
                let first = (!homo.is_empty()).then(|| an[0].clone());
                // `v` は、ほかに覚えた語を含まず、1番目と同音語だけが違い、点がはっきり低い
                let off = |v: &str, ws: &[Word]| first.as_ref().is_some_and(|f| lead(&cands[0], v) > HOMONYM_LEAD && crate::text::homonyms_differ(f, ws) && !has_term(ws, &other));
                for (c, ws) in top3.iter().zip(an.iter().cloned()) {
                    if keep && has_term(&ws, &lw) && !head.contains(c) {
                        if off(c, &ws) {
                            held.get_or_insert_with(|| c.clone());
                            continue;
                        }
                        src.insert(c.clone(), "学習".into());
                        head.push(c.clone());
                    }
                    for v in substitute(&ws, reading, &lw) {
                        if first.is_some() && off(&v, &self.base.analyze(&v)) {
                            held.get_or_insert(v);
                            continue;
                        }
                        if !head.contains(&v) {
                            src.insert(v.clone(), "学習".into());
                            head.push(v);
                        }
                    }
                }
            }
        }
        // 本文でよく使う語（統合の辞書の種類 frequent）：設定資料の語より弱い。1位は動かさず、2番目へ差し込む（
        // 先頭へ置くと「重い荷物」が「思い荷物」になるように、文脈で決まる1位を崩すため）
        let mut freq_add: Vec<String> = vec![];
        // 渡した文章から覚えた語（文章から覚える）も同じく2番目へ（1位は作者が選んだ学習と zenz に任せる。試算：
        // 先頭へ置くと、別の話の 1位が下がった。NOVEL_IME_TEXT_HEAD=1 で前の形）
        let text_terms: Terms = if q.learn && !text_head { self.learner(&q.work).text_dict() } else { vec![] };
        if !cands.is_empty() {
            let mut fw = self.work_frequent(&q.work);
            for (w, r) in &text_terms {
                if !fw.iter().any(|(a, _)| a == w) {
                    fw.push((w.clone(), r.clone()));
                }
            }
            if !fw.is_empty() && any_in(reading, &fw) {
                for ws in self.analyze_many(&cut(&cands, 0, 3)) {
                    for v in substitute(&ws, reading, &fw) {
                        if !head.contains(&v) && !freq_add.contains(&v) {
                            freq_add.push(v);
                        }
                    }
                }
            }
        }
        // 差し替えた候補が2つ以上なら、それどうしも zenz で並べる（並べたあとの1位に差し替えると、その1位の別の所の選び方〔は／派 など〕まで
        // 持ち込むため。前の変換の字を文脈の代わりにしたときに「柚葵派」が「柚葵は」より先に出た）
        if head.len() >= head0 + 2 && q.zenz && self.zenz_used {
            if let Some(z) = self.zenz.as_mut() {
                let subs: Vec<String> = head[head0..].to_vec();
                if let Ok(s) = z.scores(reading, &q.context, &subs) {
                    let mut idx: Vec<usize> = (0..subs.len()).collect();
                    idx.sort_by(|&a, &b| (s[b] as f64 - 0.5 * b as f64).partial_cmp(&(s[a] as f64 - 0.5 * a as f64)).unwrap_or(std::cmp::Ordering::Equal));
                    head.truncate(head0);
                    head.extend(idx.into_iter().map(|i| subs[i].clone()));
                }
            }
        }
        let mut order: Vec<String> = head.iter().chain(&body).chain(&rest).cloned().collect();
        let mut seen = HashSet::new();
        order.retain(|c| seen.insert(c.clone()));
        if let Some(v) = freq_add.into_iter().find(|v| !cut(&order, 0, 2).contains(v)) {
            if !order.is_empty() {
                order.retain(|c| *c != v);
                order.insert(1, v.clone());
                // 出どころを「よく使う語」に（エンジンが位置を決めた印が付き、フロントエンドの辞書の並べ直しで動かない）
                let from_text = text_terms.iter().any(|(w, _)| v.contains(w.as_str())) && !self.work_frequent(&q.work).iter().any(|(w, _)| v.contains(w.as_str()));
                src.insert(v, if from_text { "文章から覚えた" } else { "よく使う語" }.into());
            }
        }
        // かな2字の読みの学習：1位は動かさず2番目へ（よく使う語より先。作者が選んだ書き方なので）。1位がもうその書き方なら足さない
        if !weak.is_empty() && any_in(reading, &weak) && !order.is_empty() {
            let top = self.analyze_many(&cut(&order, 0, 1));
            weak.retain(|t| !top.iter().any(|ws| has_term(ws, std::slice::from_ref(t))));
            // 1位（作品辞書などを当てたあとの形）に当てたものを先に。当たらなければ、モデルの上の3つから
            let below = self.analyze_many(&cut(&cands, 0, 3));
            let found = top.iter().chain(&below).flat_map(|ws| substitute(ws, reading, &weak)).find(|v| order.first() != Some(v));
            if let Some(v) = found {
                order.retain(|c| *c != v);
                order.insert(1, v.clone());
                src.insert(v, "学習".into());
            }
        }
        if let Some(v) = held.filter(|v| !order.is_empty() && order[0] != *v) {
            order.retain(|c| *c != v);
            order.insert(1, v.clone());
            src.insert(v, "学習".into());
        }
        self.apply_guessed(q, &mut order, &mut src, &terms);
        // 中点だけの読み（「・・・」など）は、三点リーダーを先に、打ったままを次に出し、Aster の崩れた形は出さない
        let dots = dot_leaders(reading);
        if !dots.is_empty() {
            for d in &dots {
                src.insert(d.clone(), "三点リーダー".into());
            }
            src.insert(reading.to_string(), "核".into());
            order = dots;
            order.push(reading.to_string());
        }
        // 記号1字の読みは、その記号の仲間だけを出す（Aster の「「 」「〓「」「① ② F」のような崩れた形は出さない）
        let one = one_symbol(reading);
        if !one.is_empty() {
            for b in &one {
                src.insert(b.clone(), "記号".into());
            }
            order = one;
        }
        // 読みから出す記号（「みぎ」→「→」など。MS-IME と同じく、ふつうの語のあと、3位から）
        let syms = symbols_of(reading);
        if !syms.is_empty() && !order.is_empty() {
            let add: Vec<String> = syms.iter().map(|s| s.to_string()).filter(|s| !cut(&order, 0, 2).contains(s)).collect();
            for s in &add {
                src.insert(s.clone(), "記号".into());
            }
            let rest: Vec<String> = cut(&order, 2, order.len()).into_iter().filter(|c| !add.contains(c)).collect();
            order = [cut(&order, 0, 2), add, rest].concat();
        }
        let pref = if q.learn { self.learner(&q.work).whole_of(reading) } else { None };
        let mut lowered = false;
        // 「もしかして」を選んだことがあっても、1位へは上げない（勝手に替えない）
        if let Some((w, _)) = pref.as_ref().filter(|(w, _)| Some(w) != fix.as_ref()) {
            // 読みの全体を覚えた物も同じ。ただし「2回で覚える」（D0233）を優先して、もっと開いたときだけ2番目に
            lowered = order.first().is_some_and(|t| t != w && lead(t, w) > HOMONYM_LEAD_WHOLE && crate::text::homonyms_differ(&self.base.analyze(t), &self.base.analyze(w)));
            order.retain(|c| c != w);
            order.insert(usize::from(lowered), w.clone());
            src.insert(w.clone(), "学習".into());
        }
        // 「きのう」だけの読みは、変換モデルが迷っていれば「昨日」を先に（D0302。v1.1 のモデルは、前の字が無いと「機能」を先に出す）。
        // 前の字から「機能」がはっきり良いとき（新しい機能・変換の機能）と、作者が「機能」を覚えさせたときは替えない
        if pref.is_none() && reading.trim_end_matches(['、', '。', '？', '！', '?', '!']) == "きのう" {
            // 候補の「？」「！」は全角、読みは半角で届くので、1番目の字から作る
            let day = order.first().map(|t| t.replacen("機能", "昨日", 1)).unwrap_or_default();
            if let Some(t) = order.first().filter(|t| t.starts_with("機能") && src.get(*t).is_none_or(|s| s == "核") && order.contains(&day) && lead(t, &day) < KINOU_LEAD).cloned() {
                order.retain(|c| *c != day);
                order.insert(0, day.clone());
                src.insert(day, "昨日".into());
                debug_assert!(order[1] == t);
            }
        }
        // 辞書チューニングの②（作者が認めた上げる・下げる）：上げる字は、学習で1位が決まっていれば2番目、無ければ1番目へ。
        // 下げる字は1ページ目の終わり（9番目）へ（一覧のいちばん後ろへ回すと、あとで候補の数で切られて消えるので。下げるのは消すことではない）。
        // 候補に無い字は足さない（並べ替えるだけ）
        let (up, down) = crate::tune::priorities(&q.work, reading);
        if !up.is_empty() || !down.is_empty() {
            let at = usize::from(pref.is_some() && !lowered && !order.is_empty());
            for w in up.iter().rev() {
                if order.contains(w) && pref.as_ref().map(|(p, _)| p) != Some(w) {
                    order.retain(|c| c != w);
                    order.insert(at.min(order.len()), w.clone());
                    src.insert(w.clone(), "優先".into());
                }
            }
            const LOWER_AT: usize = 8;
            for w in &down {
                if let Some(i) = order.iter().position(|c| c == w).filter(|&i| i < LOWER_AT && order.len() > 1) {
                    order.remove(i);
                    order.insert(LOWER_AT.min(order.len()), w.clone());
                    // 位置の印（`pins_of`）を付ける。付けないと、フロントエンドが辞書の重さで1番目へ戻していた
                    src.insert(w.clone(), "下げる".into());
                }
            }
        }
        // 「なん（で／だ／の／と）」を「何」で書いた形を、1位のすぐ後ろに足す。
        // 長い読みでは Aster が「な何」「何ん」のような崩れた形しか出さず、正しい形を選べなかった
        if !order.is_empty() && reading.contains("なん") {
            let mut add: Vec<String> = vec![];
            for c in cut(&order, 0, 3) {
                for v in nan_to_nani(&c) {
                    // もう候補にあっても、下のほうにあれば上げる（1位のときはそのまま）
                    if order.first() != Some(&v) && !add.contains(&v) {
                        add.push(v);
                    }
                }
            }
            add.truncate(2);
            for v in &add {
                src.entry(v.clone()).or_insert_with(|| "何の形".into());
            }
            let rest: Vec<String> = cut(&order, 1, order.len()).into_iter().filter(|c| !add.contains(c)).collect();
            order = [cut(&order, 0, 1), add, rest].concat();
        }
        // 「なに」を「何」で書いた形を1位に（学習で選び直せば、次からそちらが1位）。
        // 1位が学習で決まっているときは2番目に。位置の印を付けて、フロントエンドが辞書の重さで下げないように
        if !order.is_empty() && (reading.contains("なに")) {
            let mut add: Vec<String> = vec![];
            // 1位に「なに」「ナニ」が残っているときだけ（1位が「花に水」「皆に」なら、読みの「なに」は別の語）
            for c in cut(&order, 0, 1) {
                for v in nani_to_nani(&c) {
                    if !add.contains(&v) {
                        add.push(v);
                    }
                }
            }
            add.truncate(1);
            if let Some(v) = add.first().cloned() {
                if order.first() != Some(&v) {
                    let learned = order.first().and_then(|f| src.get(f)).is_some_and(|s| s == "学習");
                    order.retain(|c| c != &v);
                    let at = if learned { 1 } else { 0 };
                    order.insert(at.min(order.len()), v.clone());
                }
                src.insert(v, "何の形".into());
            }
        }
        // 台詞の外の一人称・口癖
        if !sp.is_empty() && !q.dialogue && !order.is_empty() {
            let mut add: Vec<String> = sp.iter().filter(|(w, r)| r == reading && !order.contains(w)).map(|(w, _)| w.clone()).collect();
            if any_in(reading, &sp) {
                for ws in self.analyze_many(&cut(&order, 0, 1)) {
                    for v in substitute(&ws, reading, &sp) {
                        if !order.contains(&v) && !add.contains(&v) {
                            add.push(v);
                        }
                    }
                }
            }
            for v in &add {
                src.entry(v.clone()).or_insert_with(|| "台詞の語".into());
            }
            order = [cut(&order, 0, 3), cut(&add, 0, 2), cut(&order, 3, order.len())].concat();
        }
        // 方言
        let (dw, de) = data::dialect_terms(&q.dialect);
        if (!dw.is_empty() || !de.is_empty()) && !order.is_empty() {
            let mut add: Vec<String> = vec![];
            for (e, ew) in &de {
                if reading.ends_with(e.as_str()) && clen(reading) > clen(e) {
                    let stem = &reading[..reading.len() - e.len()];
                    let sc: Vec<String> = self.texts(stem, &q.context)?.into_iter().filter(|c| passes(c, stem)).collect();
                    if let Some(s0) = sc.first() {
                        add.push(format!("{s0}{ew}"));
                    }
                    break;
                }
            }
            if any_in(reading, &dw) {
                for (w, r) in &dw {
                    if r == reading {
                        add.push(w.clone());
                    }
                }
                for ws in self.analyze_many(&cut(&order, 0, 1)) {
                    add.extend(substitute(&ws, reading, &dw));
                }
            }
            let first = order[0].clone();
            let mut uniq: Vec<String> = vec![];
            for v in add {
                if !uniq.contains(&v) && v != first {
                    uniq.push(v);
                }
            }
            for v in &uniq {
                src.insert(v.clone(), "方言".into());
            }
            let pos = if q.dialogue { 1 } else { 3 };
            let top3 = cut(&uniq, 0, 3);
            order = [cut(&order, 0, pos), top3.clone(), cut(&order, pos, order.len()).into_iter().filter(|c| !top3.contains(c)).collect()].concat();
        }
        // ジャンルの語（足すだけ、4番目から）
        let gt = data::genre_terms(&q.genre);
        let mut extra_g: Vec<String> = vec![];
        if !gt.is_empty() && !order.is_empty() {
            for (w, r) in &gt {
                if r == reading && !order.contains(w) {
                    extra_g.push(w.clone());
                    src.insert(w.clone(), "ジャンル".into());
                }
            }
            if any_in(reading, &gt) {
                for ws in self.analyze_many(&cut(&order, 0, 2)) {
                    for v in substitute(&ws, reading, &gt) {
                        if !order.contains(&v) && !extra_g.contains(&v) {
                            src.insert(v.clone(), "ジャンル".into());
                            extra_g.push(v);
                        }
                    }
                }
            }
        }
        order = [cut(&order, 0, 3), cut(&extra_g, 0, 3), cut(&order, 3, order.len())].concat();
        // 日付・時刻（ふつうの語の後ろ・5番目から）と英語（2番目から）。置き場は place_extra
        let dates = if q.no_dates { vec![] } else { datetime_cands(reading) };
        for c in &dates {
            src.insert(c.clone(), "日付・時刻".into());
        }
        let mut extra: Vec<String> = vec![];
        let en = self.english_cands(reading);
        if !en.is_empty() {
            let k = kata(reading);
            if !order.contains(&k) {
                src.insert(k.clone(), "核".into());
                extra.push(k);
            }
            for e in en {
                src.insert(e.clone(), "英語".into());
                extra.push(e);
            }
        }
        order = place_extra(reading, order, &dates, &extra);
        let mut seen = HashSet::new();
        let mut fin: Vec<String> = number_cleanup(reading, order.into_iter().filter(|c| seen.insert(c.clone())).collect());
        // 数字を打った読みは、1位を漢数字にした形を2番目に。縦書きの原稿では1番目に（学習で1位が決まっている読みは動かさない）
        if let Some(v) = fin.first().and_then(|t| kansuji_form(reading, t)) {
            let at = kansuji_slot(q.vertical, pref.is_some());
            if !cut(&fin, 0, at + 1).contains(&v) {
                fin.retain(|c| *c != v);
                fin.insert(at.min(fin.len()), v.clone());
                src.entry(v).or_insert_with(|| "漢数字".into());
            }
        }
        // 「 で始まる読みは、1位の頭の 「 を 『 にした形を2番目に（殻は確定した字の 『 に合わせて 』 を足す）
        if let Some(v) = fin.first().and_then(|t| double_quote_form(reading, t)) {
            fin.retain(|c| *c != v);
            fin.insert(1.min(fin.len()), v.clone());
            src.insert(v, "『』の形".into());
        }
        // 「もしかして」は5番目に（候補の窓の1枚目の下のほう。もう上にあれば動かさない）
        self.typo_shown = None;
        self.head_empty = head.is_empty();
        if let Some(f) = fix.filter(|_| !fin.is_empty() && head.is_empty()) {
            let at = TYPO_SLOT.min(fin.len());
            if !cut(&fin, 0, at).contains(&f) {
                fin.retain(|c| *c != f);
                fin.insert(at.min(fin.len()), f.clone());
                src.insert(f.clone(), "もしかして".into());
            }
            self.typo_shown = Some((reading.to_string(), f));
        }
        if !gt.is_empty() && !fin.is_empty() {
            for c in &fin[1..] {
                if src.get(c).map(String::as_str).unwrap_or("核") == "核" && gt.iter().any(|(w, _)| c.contains(w.as_str()) && !fin[0].contains(w.as_str())) {
                    src.insert(c.clone(), "核（ジャンルの語）".into());
                }
            }
        }
        mark("rest", &mut marks);
        if perf {
            // 読みは書かない（字数だけ。engine-stderr.log に入るので）
            eprintln!("[perf] len={} {}", reading.chars().count(), marks.iter().map(|(n, t)| format!("{n}={t:.1}")).collect::<Vec<_>>().join(" "));
        }
        let ms = (t0.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
        // 旧字の形は、ほかの全部を並べたあとで、いちばん後ろに
        if let Some(k) = fin.first().and_then(|t| kyuji_form(t)) {
            src.entry(k).or_insert_with(|| "旧字".into());
        }
        let fin = with_kyuji(fin);
        let cands = fin.iter().take(MAX_CANDS).map(|c| Cand { text: c.clone(), src: src.get(c).cloned().unwrap_or_else(|| "核".into()) }).collect();
        let (pref, pref_n) = match pref {
            Some((w, n)) => (Some(w), Some(n)),
            None => (None, None),
        };
        Ok(ConvertOut { cands, ms, pref, pref_n })
    }

    /// 打ち間違いを直した読み（`typo_variants`）のうち、Aster の1位の点が元の読みよりはっきり良いものの1位。
    /// 決まりは `typo_gate`（`typo-probe` で測り、打ち違いの例を拾うよう測り直した）。
    /// （おもしいろ −2.11 → 面白い −0.01、すしこ −2.21 → 少し −0.01。なんでやねん −1.36 → 最良 −0.65、ぐるぐる・そうっすね・しらんけど は元が −0.5 より良い）
    /// 作者が元の読みのまま2回確定した読みと、元の読みで別の字を選び直したことがある読みでは出さない
    /// 点は文脈なしで測る：Aster の点は文脈で大きく変わり（もろちん −3.12 が、文脈「彼はそう言った。」で −1.25）、決まりが合わなくなる
    /// （アプリが前の字 13字を渡していた）
    /// 出すのは、直した読みのひらがな（もろちん → もちろん）。
    /// 判定は読みごとに覚える（文脈なしなので、同じ読みなら同じ答え）
    fn typo_fix(&mut self, reading: &str, _context: &str, _top_score: Option<f32>, work: &str) -> Result<Option<String>> {
        let vs = typo_variants(reading);
        if vs.is_empty() || data::typo_refusals(reading) >= 2 {
            return Ok(None);
        }
        let found = match self.typo_seen.get(reading) {
            Some(f) => f.clone(),
            None => {
                let f = self.typo_find(reading, &vs)?;
                if self.typo_seen.len() > 4000 {
                    self.typo_seen.clear();
                }
                self.typo_seen.insert(reading.to_string(), f.clone());
                f
            }
        };
        let Some(f) = found else { return Ok(None) };
        if let Some((w, _)) = self.learner(work).whole_of(reading) {
            if w != f {
                return Ok(None);
            }
        }
        Ok(Some(f))
    }

    /// 打ち間違いを直した読みのうち、決まり（`typo_gate`）に合う、いちばん点の良い読み（ひらがな）
    fn typo_find(&mut self, reading: &str, vs: &[String]) -> Result<Option<String>> {
        let c0 = self.base.candidates(reading, "")?;
        let Some(t0) = c0.iter().find(|c| passes(&c.text, reading)).or(c0.first()) else { return Ok(None) };
        let s0 = self.typo_natural(&t0.text, t0.score);
        let mut best: Option<(String, f32)> = None;
        for v in vs {
            let c = self.base.candidates(v, "")?;
            if let Some(t) = c.iter().find(|c| passes(&c.text, v)) {
                let s1 = self.typo_natural(&t.text, t.score);
                if typo_gate(s0, s1) && best.as_ref().is_none_or(|(_, b)| s1 > *b) {
                    best = Some((v.clone(), s1));
                }
            }
        }
        Ok(best.map(|(v, _)| v))
    }

    /// 「もしかして」で比べる、読みの1位のもっともらしさ：モデルの点から、語に切れる数（1つ増えるごとに 0.5）とカタカナだけの答え（1.0）を割り引く
    /// （0.3.0 の作りのモデルは、意味の無いかなの並びもカタカナにして高い点を付け、もろちん に「ろもちん」を出した。
    /// 打ち間違い6・わざとの書き方20で、当たり 5・出てしまう 0 になる形を選んだ。前の形は当たり 0）
    fn typo_natural(&self, text: &str, score: f32) -> f32 {
        let words = self.base.tokens(text).map_or(1, |t| t.len().max(1));
        let kata = !text.is_empty() && text.chars().all(|c| ('ァ'..='ヶ').contains(&c) || c == 'ー');
        score - 0.5 * (words as f32 - 1.0) - if kata { 1.0 } else { 0.0 }
    }

    /// setsuna-engine と同じ形で答えるとき（IME の殻から呼ばれるとき）：候補の字と、Aster の候補なら字ごとの読みの位置。
    /// 作品・ジャンル・方言は `data::state()` から、台詞の中かは左の文脈から決める。`continue_beam` > 0 は Aster の候補をもっと出すだけ
    /// 打っている途中か（前の頼みの読みに字を足しただけで、間が 400ms より短い）。このときは zenz を使わない
    pub fn typing(&self, reading: &str) -> bool {
        typing_at(self.last_req.as_ref(), reading, Instant::now())
    }

    /// 前の頼みと同じ読みか（殻はスペースで同じ読みをもう一度頼んでくる）
    pub fn same_as_last(&self, reading: &str) -> bool {
        self.last_req.as_ref().is_some_and(|(r, _)| r == reading)
    }

    /// 前の頼みの読み
    pub fn last_reading(&self) -> Option<&str> {
        self.last_req.as_ref().map(|(r, _)| r.as_str())
    }

    pub fn engine_answer(&mut self, reading: &str, context: &str, continue_beam: usize) -> Result<(Vec<String>, Vec<Vec<u32>>)> {
        self.engine_answer_in(reading, context, continue_beam, None, None)
    }

    /// 殻がアプリの名前と窓の題名を知らせたとき（計画 4.1）。題名は辞書と学習を選ぶのに照らすだけで、どこにも書かない
    pub fn engine_answer_in(&mut self, reading: &str, context: &str, continue_beam: usize, app: Option<&str>, title: Option<&str>) -> Result<(Vec<String>, Vec<Vec<u32>>)> {
        self.engine_answer_full(reading, context, continue_beam, app, title, Ask::default())
    }

    /// フロントエンドの確定の知らせ（`{"commit":{"text","reading","app","id"}}`・`{"retract":{"id","left"}}`・`{"erased":{"app","chars" か "all"}}`）を、文脈の代わりに使うために覚える。
    /// メモリーに置くだけで、どこにも書かない。試しの身なりの分は、呼ぶ側が渡さない
    pub fn heard(&mut self, n: &serde_json::Value) {
        let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
        let id = |v: &serde_json::Value| v.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        if let Some(c) = n.get("commit") {
            if c.get("private").and_then(|p| p.as_bool()) == Some(true) {
                return self.recent.forget();
            }
            self.recent.committed(&s(c, "app"), id(c), &half_width(&s(c, "reading")), &context_form(&s(c, "text")), Instant::now());
        } else if let Some(r) = n.get("retract") {
            self.recent.retracted(id(r), &context_form(&s(r, "left")));
        } else if let Some(e) = n.get("erased") {
            self.recent.erased(&s(e, "app"), e.get("chars").and_then(|x| x.as_u64()).map(|n| n.min(80) as usize));
        }
    }

    /// 確定の知らせを送る口（crate::pick::Picker::commit_targets）
    pub fn commit_targets(&mut self, app: &str) -> Vec<String> {
        self.picker.commit_targets(app)
    }

    /// 判断2：候補の点。元のエンジンと同じ尺度
    /// （核〔Aster〕の点。大きいほうが良い）。核の答えに無い候補（作品辞書・漢数字・旧字など。位置は印で固めてある）は、
    /// いちばん低い点より 1 低くし、迷う所の比べに入れない。ただし1番目なら（エンジンが1位に決めた語）、核のいちばん良い点より
    /// `UNSEEN_TOP_LEAD` 高くし、迷う所にしない（フロントエンドの下線の幅は 3.0）。この読みの点を持っていなければ、前のとおり全部 0
    pub fn scores_for(&self, reading: &str, cands: &[String]) -> Vec<f32> {
        let Some((_, m)) = self.last_scores.as_ref().filter(|(r, m)| r == reading && !m.is_empty()) else {
            return vec![0.0; cands.len()];
        };
        let low = m.values().copied().fold(f32::INFINITY, f32::min) - 1.0;
        let high = m.values().copied().fold(f32::NEG_INFINITY, f32::max) + UNSEEN_TOP_LEAD;
        cands
            .iter()
            .enumerate()
            .map(|(i, c)| m.get(c).copied().unwrap_or(if i == 0 { high } else { low }))
            .collect()
    }

    /// 核の候補の点を覚える（同じ読みの「もっと」は足す）
    fn keep_scores(&mut self, reading: &str, raw: &[setsuna_engine::candidate::Candidate]) {
        let same = self.last_scores.as_ref().is_some_and(|(r, _)| r == reading);
        if !same {
            self.last_scores = Some((reading.to_string(), HashMap::new()));
        }
        if let Some((_, m)) = self.last_scores.as_mut() {
            for c in raw.iter().filter(|c| c.score.is_finite()) {
                let e = m.entry(c.text.clone()).or_insert(c.score);
                *e = e.max(c.score);
            }
        }
    }

    /// `ask.recheck`：殻がスペースのときに送る「もしかして」の確かめ直し（打っている途中の候補をそのまま出したスペースのあと）。
    /// `ask.reorder`：手が止まったあとの zenz での並べ直し（打っている途中は zenz なしで速く答え、あとで並べ直す）
    pub fn engine_answer_full(&mut self, reading: &str, context: &str, continue_beam: usize, app: Option<&str>, title: Option<&str>, ask: Ask) -> Result<(Vec<String>, Vec<Vec<u32>>)> {
        // 打っている途中かは、頼みが着いた時で決める（点数づけのあとで決めると、その時間の分だけ間が長く見える）
        let arrived = Instant::now();
        self.zenz_used = false;
        self.reused = false;
        self.see_cleared();
        // 殻で選び直した記録が増えていたら、前の答えを使い回さない（使い回すと取り込む前に答え、選び直した候補が次の同じ読みで上がらない。
        // 試しで確かめた）
        if data::shell_learning_len() != self.shell_seen {
            self.last_ans = None;
        }
        // 打つアプリが替わったら使い回さない（窓の題名は比べない：VS Code の保存前の印などで替わり、SPACE の使い回しが外れて遅くなる）（アプリごとに作品・学習・渡した文章が違う。文章から覚える：
        // メモ帳に渡した文章が、続けて同じ読みを打ったワードパッドでも効いた）
        let place = app.unwrap_or("").to_lowercase();
        if self.last_ans.as_ref().is_some_and(|l| l.place != place) {
            self.last_ans = None;
        }
        if ask.reorder && continue_beam == 0 {
            // 前の答えがもう zenz で並べてあれば（間があいた打鍵など）、そのまま返す
            if let Some(last) = self.last_ans.as_ref().filter(|l| l.reusable(reading, context)) {
                self.reused = true;
                self.last_pinned = last.pinned.clone();
                let out = (last.cands.clone(), last.pos.clone());
                self.last_req = Some((reading.to_string(), arrived));
                return Ok(out);
            }
        }
        // SPACE の前に並べ直し（zenz）が済んでいたら、その並びを使い回し、「もしかして」だけを足す（zenz をもう一度回さない。
        // 並べ直しのあとの SPACE が 406.9ms 待った）。フロントエンドが候補を手元に持っているときの
        // SPACE は確かめ直し（recheck）で来るので、それも同じに（確かめ直しが zenz を回して 187ms）
        if !ask.reorder && continue_beam == 0 && !reading.is_empty() && self.same_as_last(reading) {
            if let Some(last) = self.last_ans.clone().filter(|l| l.space_reusable(reading, context)) {
                self.reused = true;
                self.zenz_used = true;
                let fix = if last.head_empty { self.typo_fix(reading, context, None, &last.work)? } else { None };
                self.typo_shown = None;
                let (c, p) = match &fix {
                    Some(f) if !last.cands.is_empty() => {
                        self.typo_shown = Some((reading.to_string(), f.clone()));
                        put_typo(last.cands.clone(), last.pos.clone(), f)
                    }
                    _ => (last.cands.clone(), last.pos.clone()),
                };
                self.last_req = Some((reading.to_string(), arrived));
                self.last_pinned = match &fix {
                    Some(f) => repin_after(&c, &last.cands, &last.pinned, f),
                    None => last.pinned.clone(),
                };
                self.last_ans = Some(LastAns { cands: c.clone(), pos: p.clone(), typo_done: true, pinned: self.last_pinned.clone(), ..last });
                return Ok((c, p));
            }
        }
        if continue_beam > 0 || reading.is_empty() {
            // もっと出すときは、同じ変換（同じ読み）の最初と同じ文脈で
            let ctx = if continue_beam > 0 && context.is_empty() && !self.recent.used.is_empty() && self.same_as_last(reading) { self.recent.used.clone() } else { context.to_string() };
            self.ctx_from = if ctx.is_empty() { "なし" } else if context.is_empty() { "前の確定" } else { "アプリ" };
            self.ctx_len = clen(&ctx);
            let raw = self.base.candidates_more(reading, &ctx, continue_beam)?;
            self.keep_scores(reading, &raw);
            self.shown_corrected = self.base.last_corrected.clone().map(|c| (reading.to_string(), c));
            self.last_pinned = vec![];
            return Ok(raw.into_iter().map(|c| (c.text, c.reading_pos)).unzip());
        }
        let st = data::state();
        // どの作品（またはアプリ）の辞書と学習で変換するか（計画 4.2）
        self.picker.trial = ask.trial;
        let pick = self.picker.decide(app, title, &st.work, &st.work_at);
        self.pick_why = pick.why;
        self.pick_vertical = pick.vertical;
        if let Some(w) = &pick.work {
            if !w.uid.is_empty() {
                // 作品の名前の学習を、番号の名前へ移す（初めて組を知ったとき）
                for name in [Some(w.title.clone()), w.dir.as_ref().and_then(|d| d.file_name()).map(|f| f.to_string_lossy().to_string())].into_iter().flatten() {
                    if data::adopt_uid(&name, &w.uid) > 0 {
                        self.learns.clear();
                    }
                }
            }
            self.srcs.insert(pick.key.clone(), w.clone());
        }
        let work_key = pick.key.clone();
        self.last_work = work_key.clone();
        self.retry_unsaved();
        // 殻で1位でない候補を選んだ記録が増えていたら、いまの作品の学習に足す（IME で確定したものを覚える）
        let len = data::shell_learning_len();
        if let Some(choices) = (len != self.shell_seen).then(data::shell_choices).flatten() {
            self.shell_seen = len;
            let seen = self.cleared_seen;
            // ほかのエンジンが書いていて待ったら、残りは待たずに溜める（件数だけ待ちが重なるため）
            let mut wait = true;
            for data::ShellChoice { reading: r, text: c, key: k, forget, once, times, asked, joined, exact } in choices {
                // 作品・アプリごとのファイルの行はその鍵へ、共通のファイルの行（前のフロントエンド）はいま打っている所へ
                let key = k.as_deref().map(|k| self.key_of_file(k)).unwrap_or_else(|| work_key.clone());
                let change = if forget { Change::Forget(exact) } else if once && asked > 0 { Change::Joined } else if once { Change::Pick } else { Change::Add(times, joined) };
                if let Err(e) = self.commit_since(&r, &c, &key, seen, change, wait) {
                    eprintln!("[novel-ime-core] 殻の選び直しを覚えられない：{e:#}");
                }
                wait = self.other_writes.is_none_or(|(_, last)| last.elapsed().as_millis() > 1000);
                // 終わったばかりの変換で選び直したものなら、「もしかして」を断ったかの見立ても直す
                if let Some((pr, top)) = self.recent.pending.as_mut().filter(|_| !forget && asked == 0) {
                    if *pr == r {
                        *top = c.clone();
                    }
                }
            }
        }
        if self.last_req.as_ref().map_or(true, |(r, _)| new_composition(r, reading)) {
            // 前の変換で「もしかして」を出したのに、作者が別のもの（元の読みの字）で確定したと見込めたら、断った回数を足す
            if let (Some((pr, top)), Some((tr, tf)), false) = (&self.recent.pending, &self.typo_shown, ask.trial) {
                if pr == tr && top != tf {
                    if let Err(e) = data::bump_typo_refusal(pr) {
                        eprintln!("[novel-ime-core] 「もしかして」の断りを書けない：{e:#}");
                    }
                }
            }
            if !ask.trial {
                self.recent.pending = None;
            }
        }
        // アプリが文脈をくれず、すぐ前の変換もそうだったときだけ、前に確定した字を文脈の代わりにする（NOVEL_IME_CTX_FALLBACK=0 で止める）
        let on = crate::paths::var("NOVEL_IME_CTX_FALLBACK").map_or(true, |v| v != "0");
        if !ask.trial {
            self.recent.asked(app.unwrap_or(""), context.is_empty());
        }
        let instead = if context.is_empty() && on && !ask.trial { self.recent.context_for(reading, Instant::now()) } else { String::new() };
        let ctx = if !instead.is_empty() {
            self.ctx_from = "前の確定";
            instead
        } else {
            self.ctx_from = if context.is_empty() { "なし" } else { "アプリ" };
            context.to_string()
        };
        self.ctx_len = clen(&ctx);
        self.recent.used = if context.is_empty() { ctx.clone() } else { String::new() };
        let raw = self.base.candidates_more(reading, &ctx, 0)?;
        self.keep_scores(reading, &raw);
        // 打っている途中（前の頼みの読みに字を足しただけで、間が短い）は zenz を使わず速く答える（殻のライブ変換は打鍵ごとに頼んでくる）。
        // スペースで同じ読みをもう一度頼まれたとき・手が止まったあとは zenz で並べ替える。state.json の zenz_live を true にすると打鍵ごとにも使う
        let now = arrived;
        let typing = typing_at(self.last_req.as_ref(), reading, arrived);
        // スペース（同じ読みをもう一度）か、殻の確かめ直しの頼みのときだけ「もしかして」を試す（打鍵ごとには試さない。ノートPC で重かった）
        let space = self.same_as_last(reading);
        let shown_zenz = self.last_ans.as_ref().is_some_and(|l| l.zenz && l.reading == reading);
        let (use_zenz, typo) = answer_plan(typing, space, ask, st.zenz_live, shown_zenz);
        self.last_req = Some((reading.to_string(), now));
        let q = ConvertReq {
            reading: reading.to_string(),
            context: ctx.clone(),
            work: work_key,
            genre: st.genre,
            // 設定の「関西弁の候補」は、作品を替えても・どのアプリでも効く（state.json の方言は set-work で空に戻る）
            dialect: if ask.kansai { KANSAI.to_string() } else { st.dialect },
            dialogue: in_dialogue(&ctx),
            // 確かめ直しの頼みは、いま見えている並べ方と同じに答える（窓の1番目を変えない）。answer_plan
            zenz: use_zenz,
            learn: true,
            typo,
            vertical: pick.vertical,
            no_dates: ask.no_dates,
        };
        let mut out = self.convert(&q)?;
        if ask.erased {
            self.rejoin(reading, &ctx, &mut out)?;
        }
        if let Some(c) = out.cands.first() {
            if !ask.trial {
                self.recent.pending = Some((reading.to_string(), c.text.clone()));
            }
        }
        let pos: HashMap<&str, &Vec<u32>> = raw.iter().map(|c| (c.text.as_str(), &c.reading_pos)).collect();
        let ans: (Vec<String>, Vec<Vec<u32>>) = out.cands.iter().map(|c| (c.text.clone(), pos.get(c.text.as_str()).map(|p| (*p).clone()).unwrap_or_default())).unzip();
        self.last_pinned = pins_of(reading, &out.cands);
        self.last_ans = Some(LastAns { reading: reading.to_string(), context: context.to_string(), zenz: self.zenz_used, cands: ans.0.clone(), pos: ans.1.clone(), typo_done: typo, head_empty: self.head_empty, work: q.work.clone(), pinned: self.last_pinned.clone(), place: app.unwrap_or("").to_lowercase() });
        Ok(ans)
    }

    /// 語の途中まで消して打ち直したとき（入れてく｜ださい。D0304）：前に残ったかな1〜3字をつなげて読み直し、全部かなの語になるなら、
    /// 打ったかなを1番目にする。残りだけを変換すると「ダサい」のような別の語になるため。作者の覚えた字・辞書の語が1番目なら替えない
    fn rejoin(&mut self, reading: &str, context: &str, out: &mut ConvertOut) -> Result<()> {
        const TAIL: usize = 3;
        let Some(top) = out.cands.first() else { return Ok(()) };
        // 覚えた分の点だけで1番目に上がった候補は、出どころが「核」のまま。変換モデルの1番でなければ、覚えた物と見て替えない
        let learned = self.last_model.as_ref().is_some_and(|(r, m)| r == reading && m.get(&top.text).is_none_or(|s| m.values().any(|o| o > s)));
        if top.src != "核" || learned || clen(reading) < 2 || !all_hira(reading) || all_hira(&top.text) {
            return Ok(());
        }
        let ctx: Vec<char> = context.chars().collect();
        let tail = ctx.iter().rev().take(TAIL).take_while(|c| all_hira(&c.to_string())).count();
        for k in 1..=tail {
            let whole: String = ctx[ctx.len() - k..].iter().collect::<String>() + reading;
            let before: String = ctx[..ctx.len() - k].iter().collect();
            if self.base.candidates(&whole, &before)?.first().is_some_and(|c| c.text == whole) {
                out.cands.retain(|c| c.text != reading);
                out.cands.insert(0, Cand { text: reading.to_string(), src: "打ち直し".into() });
                break;
            }
        }
        Ok(())
    }

    fn english_cands(&self, reading: &str) -> Vec<String> {
        if !(all_hira(reading) && clen(reading) >= 2) {
            return vec![];
        }
        let k = kata(reading);
        let v2 = k.replace("ヴァ", "バ").replace("ヴィ", "ビ").replace('ヴ', "ブ");
        let v3 = match k.strip_suffix('ー') {
            Some(s) => s.to_string(),
            None => format!("{k}ー"),
        };
        for v in [k.clone(), v2, v3] {
            if let Some(e) = self.kata_en.get(&v) {
                return e.clone();
            }
        }
        vec![]
    }

    /// 前の文に合わない同音語の候補（1番目と同音語だけが違い、変換モデルの点がはっきり低い物。D0301）。
    /// フロントエンドは、自分の学習でこれを1番目へ上げない（エンジンが1番目に決めた物は入らない）
    pub fn unfit_of(&self, reading: &str, cands: &[String]) -> Vec<String> {
        const SEEN: usize = 20;
        let Some((_, m)) = self.last_model.as_ref().filter(|(r, _)| r == reading) else { return vec![] };
        let Some(top) = cands.first().filter(|_| crate::text::has_homonym_reading(reading)) else { return vec![] };
        let low = m.values().copied().fold(f32::INFINITY, f32::min) - 1.0;
        let of = |c: &String| m.get(c).copied().unwrap_or(low);
        let t = self.base.analyze(top);
        cands[1..].iter().take(SEEN).filter(|c| of(top) - of(c) > HOMONYM_LEAD && crate::text::homonyms_differ(&t, &self.base.analyze(c))).cloned().collect()
    }

    /// いまの作品・アプリで、この読みに覚えている書き方（候補の窓の「学」の印。D0221）
    /// 分けて打って覚えた語が入っている1番目 `top` も（フロントエンドは、つないだ語を自分では持たない）
    pub fn learned_of(&self, reading: &str, top: Option<&str>) -> Vec<String> {
        let Some(l) = self.learns.get(&self.last_work) else { return vec![] };
        let mut out = l.texts_of(reading);
        if let Some(t) = top.filter(|t| !out.iter().any(|o| o == t)) {
            if !l.joined_in(reading, t, &self.base.analyze(t)).is_empty() {
                out.push(t.to_string());
            }
        }
        out
    }

    /// 確定を覚える
    /// フロントエンドの学習のファイルの名前（`data::safe_name` の形）から、エンジンの学習の鍵へ
    fn key_of_file(&self, stem: &str) -> String {
        if stem == data::safe_name("") {
            String::new()
        } else if stem == data::safe_name(&self.last_work) {
            self.last_work.clone()
        } else if let Some(uid) = data::uid_aliases().into_iter().find(|(name, _)| data::safe_name(name) == stem).map(|(_, uid)| uid) {
            // 名前から番号へ移した作品：名前のほうのファイルは、もう使わない
            uid
        } else if let Some(k) = self.learns.keys().find(|k| data::safe_name(k) == stem) {
            k.clone()
        } else {
            stem.to_string()
        }
    }

    pub fn commit(&mut self, reading: &str, text: &str, work: &str) -> Result<()> {
        self.commit_since(reading, text, work, None, Change::Add(1, false), true)
    }
    /// `seen`：この選びを読んだときの、学習を消した印。そのあとで消されていたら、消す前の選びなので足さない
    fn commit_since(&mut self, reading: &str, text: &str, work: &str, seen: Option<u64>, change: Change, wait: bool) -> Result<()> {
        // 消されたかは、ロックを取ってから見る（待っているあいだに消されることがある）
        let lock = if wait { data::write_lock() } else { data::write_lock_now() };
        self.see_cleared();
        if seen.is_some() && seen != self.cleared_seen {
            return Ok(());
        }
        // 学習のファイルがいま読めない・書けないときは、足さずに待たせて、次の確定のときに一緒に書く（空から書き直さない）
        self.unsaved.push((reading.to_string(), text.to_string(), work.to_string(), change));
        // もう1つのエンジンが書いている最中：ロックなしで書くと、向こうの1語を消すことがある。待たせておき、このあとの変換の頼みで書く。
        // 相手が固まっていて30秒たっても空かなければ、前のとおりロックなしで書く
        if lock.busy() && self.wait_for_the_other() && self.unsaved.len() < UNSAVED_MAX {
            return Ok(());
        }
        self.write_unsaved()
    }
    /// ロックが空いていなかった：まだ待つか（続けて30秒ふさがっていたら false）。10秒より長く見ていなければ、続いていたとは言えないので数え直す
    fn wait_for_the_other(&mut self) -> bool {
        let now = Instant::now();
        let since = self.other_writes.filter(|(_, last)| last.elapsed().as_secs() < 10).map_or(now, |(since, _)| since);
        self.other_writes = Some((since, now));
        since.elapsed().as_secs() < 30
    }
    /// 待たせてある選びがあれば書く（変換の頼みのたびに呼ばれる。1秒に1回まで、ロックは待たない）
    pub fn retry_unsaved(&mut self) {
        if self.unsaved.is_empty() || self.unsaved_tried.is_some_and(|t| t.elapsed().as_millis() < 1000) {
            return;
        }
        self.unsaved_tried = Some(Instant::now());
        let lock = data::write_lock_now();
        if lock.busy() && self.wait_for_the_other() {
            return;
        }
        self.see_cleared();
        if let Err(e) = self.write_unsaved() {
            eprintln!("[novel-ime-core] 待たせてある選びを、まだ書けない：{e:#}");
        }
    }
    /// `unsaved` を全部書く。書けなかった分は残す。ロックは呼ぶ側が取る
    fn write_unsaved(&mut self) -> Result<()> {
        let mut failed = None;
        // 書けなかった作品は、この回はもう試さない（1件ごとに待つと、溜まった分だけ変換が止まる）
        let mut skip = HashSet::new();
        for (r, t, w, change) in std::mem::take(&mut self.unsaved) {
            if skip.contains(&w) {
                self.unsaved.push((r, t, w, change));
                continue;
            }
            let an = self.base.analyze(&t);
            // 試しの画面の核と IME の核が同じファイルに書くので、足す前に読み直す（片方の分を消さない）
            let done = Learn::load_to_write(&w).and_then(|mut l| {
                // `see_cleared` で印が読めなかったあとに、消された印が読めた：待たせてあった消す前の分を書かない（次の確定で見分ける）
                anyhow::ensure!(l.cleared == self.cleared_seen, "学習が消されたかを、まだ見分けていない");
                match change {
                    Change::Forget(exact) => {
                        l.forget(&r, &t, &an, exact)?;
                        // 見るほうの数（ほかの機械の分を足したもの）は、読み直して作り直す
                        return Learn::load_to_write(&w);
                    }
                    Change::Pick => l.pick(&r, &t, &an)?,
                    Change::Joined => l.pick(&r, &t, &[Word { s: t.clone(), r: r.clone() }])?,
                    Change::Add(n, joined) => {
                        let one = [Word { s: t.clone(), r: r.clone() }];
                        l.add(&r, &t, if joined { &one } else { &an }, n)?
                    }
                }
                Ok(l)
            });
            match done {
                Ok(l) => {
                    self.learns.insert(w, l);
                }
                Err(e) => {
                    failed = Some(e);
                    skip.insert(w.clone());
                    if self.unsaved.len() < UNSAVED_MAX {
                        self.unsaved.push((r, t, w, change));
                    }
                }
            }
        }
        if self.unsaved.is_empty() {
            self.other_writes = None;
        }
        failed.map_or(Ok(()), Err)
    }

    /// 再変換で読みを戻す（IME-F-37）。戻りは（読み, どこから, 推したか）
    pub fn guess_reading(&mut self, text: &str, work: &str) -> (String, &'static str, bool) {
        let mut plain = text.to_string();
        if plain.starts_with("《《") && plain.ends_with("》》") && clen(&plain) >= 4 {
            plain = plain["《《".len()..plain.len() - "》》".len()].to_string();
        }
        if plain.contains('《') {
            let rd = hira(&ruby_to_reading(&plain));
            if all_hira(&rd) {
                return (rd, "ルビ", false);
            }
            plain = strip_ruby(&plain);
        }
        if let Some(r) = self.learner(work).reading_of(&plain) {
            return (r, "覚え", false);
        }
        if !work.is_empty() {
            if let Some((_, r)) = self.work_terms(work).into_iter().find(|(w, _)| *w == plain) {
                return (r, "作品辞書", false);
            }
        }
        if all_hira(&plain) {
            return (plain, "かな", false);
        }
        let r: String = self.base.analyze(&plain).iter().map(|w| w.r.as_str()).collect();
        (r, "推し量り", true)
    }

    /// IME の再変換の読み（IME-F-37）。いま打っている所（アプリ・作品）の、覚えた確定・ルビ・登録した語・作品辞書から引く。
    /// 選んだ字の中に辞書の語があるときは、その所だけ辞書の読みにして、残りを解析器で読む。何も当たらなければ None（今までの解析で）
    pub fn reconversion_reading(&mut self, text: &str, app: Option<&str>, title: Option<&str>) -> Option<String> {
        let st = data::state();
        // 引くだけ：手で選んだ作品をアプリに結びつけるのは、次に打ったとき
        self.picker.trial = true;
        let pick = self.picker.decide(app, title, &st.work, &st.work_at);
        if let Some(w) = &pick.work {
            self.srcs.insert(pick.key.clone(), w.clone());
        }
        let (r, _, guessed) = self.guess_reading(text, &pick.key);
        if !guessed {
            return Some(hira(&r));
        }
        let mut terms = data::user_words(&pick.key);
        if !pick.key.is_empty() {
            terms.extend(data::user_words(""));
        }
        terms.extend(self.work_terms(&pick.key));
        if let Some((_, r)) = terms.iter().find(|(w, _)| w == text) {
            return Some(hira(r));
        }
        reading_with_terms(text, &terms, &|t| self.base.analyze(t))
    }

    /// 取り違えやすい同音語
    pub fn check_homophones(&mut self, reading: &str, context: &str, text: &str) -> Result<Vec<String>> {
        let mut notes = vec![];
        let Some(z) = self.zenz.as_mut() else { return Ok(notes) };
        for grp in &self.homo {
            for (w, mean) in grp {
                if !text.contains(w.as_str()) {
                    continue;
                }
                let alts: Vec<&(String, String)> = grp.iter().filter(|(a, _)| a != w).collect();
                let mut texts = vec![text.to_string()];
                texts.extend(alts.iter().map(|(a, _)| text.replace(w.as_str(), a)));
                let sc = z.scores(reading, context, &texts)?;
                let mut j = 1;
                for k in 2..texts.len() {
                    if sc[k] > sc[j] {
                        j = k;
                    }
                }
                if sc[j] - sc[0] > 1.5 {
                    let (a, am) = alts[j - 1];
                    notes.push(format!("「{w}」（{mean}）より「{a}」（{am}）が文脈に合うかもしれません"));
                }
                break;
            }
        }
        Ok(notes)
    }
}

/// 左の文脈の、いまの段落で「『 が閉じていないか（台詞の中か）
pub fn in_dialogue(context: &str) -> bool {
    let para = context.rsplit('\n').next().unwrap_or("");
    let mut d = 0i32;
    for c in para.chars() {
        match c {
            '「' | '『' => d += 1,
            '」' | '』' if d > 0 => d -= 1,
            _ => {}
        }
    }
    d > 0
}

/// `｜?[^｜《》]+?《([^《》]+)》` を読みに置き換える
fn ruby_to_reading(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        // i から始まる「｜?本体《読み》」を探す
        let start = i;
        let mut k = i;
        if cs[k] == '｜' {
            k += 1;
        }
        let body_start = k;
        while k < cs.len() && !"｜《》".contains(cs[k]) {
            k += 1;
        }
        if k > body_start && k < cs.len() && cs[k] == '《' {
            if let Some(e) = cs[k + 1..].iter().position(|&c| c == '》' || c == '《') {
                let end = k + 1 + e;
                if cs[end] == '》' && e >= 1 {
                    out.extend(&cs[k + 1..end]);
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(cs[start]);
        i = start + 1;
    }
    out
}
/// `《[^《》]*》|｜` を消す
fn strip_ruby(s: &str) -> String {
    let mut out = String::new();
    let mut depth = false;
    for c in s.chars() {
        match c {
            '《' => depth = true,
            '》' if depth => depth = false,
            '｜' => {}
            _ if !depth => out.push(c),
            _ => {}
        }
    }
    out
}

// ---- 日付・時刻 ----
const KD: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const WEEK: [char; 7] = ['月', '火', '水', '木', '金', '土', '日'];
fn kplace(n: u32) -> String {
    if n == 0 {
        return "〇".into();
    }
    let mut s = String::new();
    for (u, c) in [(1000, '千'), (100, '百'), (10, '十')] {
        let d = n / u % 10;
        if d > 0 {
            if d != 1 {
                s.push(KD[d as usize]);
            }
            s.push(c);
        }
    }
    if n % 10 > 0 {
        s.push(KD[(n % 10) as usize]);
    }
    s
}

// ---- 旧字 ----
/// 返す候補の数
pub const MAX_CANDS: usize = 20;
fn kyuji_map() -> &'static HashMap<char, char> {
    static M: std::sync::OnceLock<HashMap<char, char>> = std::sync::OnceLock::new();
    M.get_or_init(|| {
        include_str!("kyuji.tsv")
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let mut f = l.split('\t');
                Some((f.next()?.chars().next()?, f.next()?.chars().next()?))
            })
            .collect()
    })
}
/// 字を常用漢字表の旧字にした形（国語 → 國語）。旧字のある字が1つも無ければ None
pub fn kyuji_form(text: &str) -> Option<String> {
    let m = kyuji_map();
    let out: String = text.chars().map(|c| *m.get(&c).unwrap_or(&c)).collect();
    (out != text).then_some(out)
}
/// 1位の旧字の形を、返す候補（`MAX_CANDS` まで）のいちばん後ろに1つ足す（もう候補にあれば何もしない）
pub fn with_kyuji(mut cands: Vec<String>) -> Vec<String> {
    let Some(k) = cands.first().and_then(|t| kyuji_form(t)) else {
        return cands;
    };
    if cands.iter().take(MAX_CANDS).any(|c| *c == k) {
        return cands;
    }
    cands.retain(|c| *c != k);
    cands.truncate(MAX_CANDS - 1);
    cands.push(k);
    cands
}

// ---- 数字を打った読み ----
fn digit_of(c: char) -> Option<u32> {
    match c {
        '0'..='9' => c.to_digit(10),
        '０'..='９' => Some(c as u32 - '０' as u32),
        _ => None,
    }
}
/// 数字の続き（半角・全角とも半角の数字の文字列で）
fn digit_runs(s: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut cur = String::new();
    for c in s.chars() {
        match digit_of(c) {
            Some(d) => cur.push(char::from_digit(d, 10).unwrap_or('0')),
            None if !cur.is_empty() => out.push(std::mem::take(&mut cur)),
            None => {}
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
/// Aster の崩れた形を除く：〓 の入った形、前後に空白の付いた形、読みに数字があるとき数字の並びが読みと違う形（1一月7日・202六年）。
/// 数字の無い形（三人・十一月七日）は残す
pub fn number_cleanup(reading: &str, cands: Vec<String>) -> Vec<String> {
    let rr = digit_runs(reading);
    let padded_reading = reading.trim() != reading;
    cands
        .into_iter()
        .filter(|c| {
            if c.contains('〓') && !reading.contains('〓') {
                return false;
            }
            if c.trim() != c && !padded_reading {
                return false;
            }
            if rr.is_empty() {
                return true;
            }
            let cr = digit_runs(c);
            cr.is_empty() || cr == rr
        })
        .collect()
}
/// 漢数字の形を置く所：縦書きの原稿なら1番目（0）、横書き・分からないときと、学習で1位が決まっている読みは2番目（1）
pub fn kansuji_slot(vertical: Option<bool>, learned: bool) -> usize {
    if vertical == Some(true) && !learned { 0 } else { 1 }
}
/// 1位の数字を漢数字にした形（11月7日 → 十一月七日、2026年 → 二〇二六年）。4桁以上と 0 で始まる数は1字ずつ、ほかは位取り。
/// 小数・時刻など区切りのある形と、数字の並びが読みと違う形には作らない
pub fn kansuji_form(reading: &str, top: &str) -> Option<String> {
    let rr = digit_runs(reading);
    if rr.is_empty() || digit_runs(top) != rr || top.contains(['.', ',', ':', '/', '．', '，', '：', '／']) {
        return None;
    }
    let kan = |run: &str| -> String {
        if run.len() >= 4 || (run.len() > 1 && run.starts_with('0')) {
            run.chars().map(|c| KD[c.to_digit(10).unwrap_or(0) as usize]).collect()
        } else {
            kplace(run.parse().unwrap_or(0))
        }
    };
    let mut out = String::new();
    let mut cur = String::new();
    for c in top.chars() {
        match digit_of(c) {
            Some(d) => cur.push(char::from_digit(d, 10).unwrap_or('0')),
            None => {
                if !cur.is_empty() {
                    out.push_str(&kan(&std::mem::take(&mut cur)));
                }
                out.push(c);
            }
        }
    }
    if !cur.is_empty() {
        out.push_str(&kan(&cur));
    }
    (out != top).then_some(out)
}
fn era(d: NaiveDate) -> Option<String> {
    for (name, (y, m, dd)) in [("令和", (2019, 5, 1)), ("平成", (1989, 1, 8)), ("昭和", (1926, 12, 25))] {
        let start = NaiveDate::from_ymd_opt(y, m, dd)?;
        if d >= start {
            let n = d.year() - start.year() + 1;
            return Some(if n == 1 { format!("{name}元年") } else { format!("{name}{n}年") });
        }
    }
    None
}
fn date_cands(d: NaiveDate) -> Vec<String> {
    let mut v = vec![
        format!("{}年{}月{}日", d.year(), d.month(), d.day()),
        format!("{}/{:02}/{:02}", d.year(), d.month(), d.day()),
        format!("{}月{}日（{}）", d.month(), d.day(), WEEK[d.weekday().num_days_from_monday() as usize]),
        format!("{}月{}日", kplace(d.month()), kplace(d.day())),
    ];
    if let Some(e) = era(d) {
        v.push(format!("{e}{}月{}日", d.month(), d.day()));
    }
    v
}
/// 日付・時刻を置く位置（5番目から。上の4つは漢字などふつうの候補に空ける）
const DATE_SLOT: usize = 4;
/// 日付・時刻になる読みの、ふつうの語（日付・時刻をこの語より上に置かない）
pub fn plain_word(reading: &str) -> Option<&'static str> {
    Some(match reading {
        "きょう" => "今日",
        "ほんじつ" => "本日",
        "きのう" | "さくじつ" => "昨日",
        "おととい" | "いっさくじつ" => "一昨日",
        "あした" | "あす" | "みょうにち" => "明日",
        "あさって" | "みょうごにち" => "明後日",
        "いま" => "今",
        "げんざい" => "現在",
        "ことし" | "こんねん" => "今年",
        "きょねん" => "去年",
        "さくねん" => "昨年",
        "らいねん" => "来年",
        "こんげつ" => "今月",
        "せんげつ" => "先月",
        "らいげつ" => "来月",
        _ => return None,
    })
}
/// 日付・時刻の候補 `dates` と英語の綴り `english` を、核の並び `order` へ入れる。
/// 英語の綴りは2番目から。日付・時刻は5番目から（候補が少なければ後ろ）で、その読みのふつうの語（昨日・今日…）より上には置かない
/// （前は日付も2番目からで、
/// 1番目が「昨日」でないと「2026年12月5日」が「昨日」より上に出た）
pub fn place_extra(reading: &str, order: Vec<String>, dates: &[String], english: &[String]) -> Vec<String> {
    let first1 = cut(&order, 0, 1);
    let mut out: Vec<String> = [
        first1.clone(),
        english.iter().filter(|c| !first1.contains(c)).cloned().collect(),
        cut(&order, 1, order.len()).into_iter().filter(|c| !english.contains(c)).collect(),
    ]
    .concat();
    let dates: Vec<String> = dates.iter().filter(|c| !first1.contains(c)).cloned().collect();
    if dates.is_empty() {
        return out;
    }
    out.retain(|c| !dates.contains(c));
    let word = plain_word(reading).and_then(|w| out.iter().position(|c| c == w));
    let at = DATE_SLOT.max(word.map_or(0, |i| i + 1)).min(out.len());
    out.splice(at..at, dates);
    out
}
pub fn datetime_cands(reading: &str) -> Vec<String> {
    let now = Local::now().naive_local();
    let t = now.date();
    let days = [("きょう", 0), ("ほんじつ", 0), ("きのう", -1), ("さくじつ", -1), ("おととい", -2), ("いっさくじつ", -2), ("あした", 1), ("あす", 1), ("みょうにち", 1), ("あさって", 2), ("みょうごにち", 2)];
    if let Some((_, n)) = days.iter().find(|(r, _)| *r == reading) {
        return date_cands(t + Duration::days(*n));
    }
    if reading == "いま" || reading == "げんざい" {
        let (h, m) = (now.hour(), now.minute());
        return vec![
            format!("{h}時{m:02}分"),
            format!("{h:02}:{m:02}"),
            format!("{}{}時{}分", if h < 12 { "午前" } else { "午後" }, h % 12, m),
            format!("{}時{}分", kplace(h), kplace(m)),
        ];
    }
    let years = [("ことし", 0), ("こんねん", 0), ("きょねん", -1), ("さくねん", -1), ("らいねん", 1)];
    if let Some((_, n)) = years.iter().find(|(r, _)| *r == reading) {
        let y = t.year() + n;
        let mut v = vec![format!("{y}年")];
        if let Some(e) = NaiveDate::from_ymd_opt(y, 12, 31).and_then(era) {
            v.push(e);
        }
        v.push(format!("{}年", y.to_string().chars().map(|c| KD[c.to_digit(10).unwrap_or(0) as usize]).collect::<String>()));
        return v;
    }
    let months = [("こんげつ", 0), ("せんげつ", -1), ("らいげつ", 1)];
    if let Some((_, n)) = months.iter().find(|(r, _)| *r == reading) {
        let k = t.year() * 12 + t.month() as i32 - 1 + n;
        let (y, m) = (k.div_euclid(12), (k.rem_euclid(12) + 1) as u32);
        return vec![format!("{y}年{m}月"), format!("{m}月"), format!("{}月", kplace(m))];
    }
    if reading == "ようび" {
        let w = WEEK[t.weekday().num_days_from_monday() as usize];
        return vec![format!("{w}曜日"), format!("{w}曜"), format!("（{w}）")];
    }
    vec![]
}

/// `at` に着いた頼みが、前の頼み `last`（読み・着いた時）の読みに字を足しただけで、間が 400ms より短いか
pub fn typing_at(last: Option<&(String, Instant)>, reading: &str, at: Instant) -> bool {
    match last {
        Some((r, t)) => {
            reading.len() > r.len() && reading.starts_with(r.as_str()) && at.saturating_duration_since(*t).as_millis() < 400
        }
        None => false,
    }
}

/// フロントエンドの頼みの印
#[derive(Clone, Copy, Default, Debug)]
pub struct Ask {
    /// スペースのときの「もしかして」の確かめ直し
    pub recheck: bool,
    /// 手が止まったあとの、zenz での並べ直し
    pub reorder: bool,
    /// 試しの窓からの頼み（RITTOKU_TRIAL で起こした試し用のアプリ）：作者の学習・断り・文脈の見込みに何も残さない
    pub trial: bool,
    /// 日付・時刻の候補は要らない（設定で切ってある）
    pub no_dates: bool,
    /// 設定で「関西弁の候補」を入れてある（D0207）
    pub kansai: bool,
    /// 確定した字を Backspace で消した直後の打ち始め（D0304。`rejoin`）
    pub erased: bool,
}

/// 設定の「関西弁の候補」で使う方言の名前（データの `方言/関西弁.tsv`）
pub const KANSAI: &str = "関西弁";

/// 頼みに、zenz で並べるか・「もしかして」を試すかを決める。`typing`：打っている途中、`space`：前と同じ読み、
/// `shown_zenz`：前の答え（いま見えている並べ方）が同じ読みで zenz を使っていたか
pub fn answer_plan(typing: bool, space: bool, ask: Ask, zenz_live: bool, shown_zenz: bool) -> (bool, bool) {
    if ask.reorder {
        (true, false)
    } else if ask.recheck {
        // 窓の1番目を、見えている並べ方から変えない
        (shown_zenz, true)
    } else {
        (zenz_live || !typing, space)
    }
}

/// 前の答え（並べ直しの頼みで使い回す）
#[derive(Clone)]
pub struct LastAns {
    pub reading: String,
    pub context: String,
    pub zenz: bool,
    pub cands: Vec<String>,
    pub pos: Vec<Vec<u32>>,
    /// 「もしかして」まで見た答え（SPACE・確かめ直し）か。並べ直しの答えは見ていない
    pub typo_done: bool,
    /// 作品の辞書の語が先頭に無かった（「もしかして」を出してよい）
    pub head_empty: bool,
    pub work: String,
    /// 候補ごとの、エンジンが位置を決めた印（`pins_of`）
    pub pinned: Vec<bool>,
    /// 頼んだアプリ（小文字。替わったら使い回さない）
    pub place: String,
}

impl LastAns {
    pub fn reusable(&self, reading: &str, context: &str) -> bool {
        self.zenz && self.reading == reading && self.context == context
    }
    /// SPACE で使い回せるか：zenz で並べてあり、「もしかして」をまだ見ていない（並べ直しの答え）
    pub fn space_reusable(&self, reading: &str, context: &str) -> bool {
        self.reusable(reading, context) && !self.typo_done
    }
}

/// エンジンが位置を決めた候補の印：「核」以外の出どころ（作品辞書・学習・漢数字・旧字・もしかして・記号など）と、
/// 数字を打った読みの1番目（フロントエンドの辞書は数字の読みを並べられない。本物の窓で「11月7か」が1番目だった）
pub fn pins_of(reading: &str, cands: &[Cand]) -> Vec<bool> {
    // エンジンのとおりに並べる版（ノートPCで試す）：上から2個にも印
    let top = if cfg!(feature = "engine-order") { 2 } else { 0 };
    let digits = !digit_runs(reading).is_empty();
    // 数字の読みは1番目に印。縦書きで漢数字の形が1番目のときは、元の数字の形（2番目）にも
    let kan_first = cands.first().is_some_and(|c| c.src == "漢数字");
    cands.iter().enumerate().map(|(i, c)| i < top || c.src != "核" || (digits && (i == 0 || (i == 1 && kan_first)))).collect()
}
/// 使い回した並び `old`（印 `old_pins`）に「もしかして」`fix` を足した並び `new` の印
pub fn repin_after(new: &[String], old: &[String], old_pins: &[bool], fix: &str) -> Vec<bool> {
    new.iter().map(|c| c == fix || old.iter().position(|o| o == c).and_then(|i| old_pins.get(i).copied()).unwrap_or(false)).collect()
}

/// 「もしかして」を `TYPO_SLOT` 番目へ（もう上にあれば動かさない）。読みの位置の並びも同じに動かす
pub fn put_typo(mut cands: Vec<String>, mut pos: Vec<Vec<u32>>, fix: &str) -> (Vec<String>, Vec<Vec<u32>>) {
    let at = TYPO_SLOT.min(cands.len());
    if cands[..at].iter().any(|c| c == fix) {
        return (cands, pos);
    }
    let p = match cands.iter().position(|c| c == fix) {
        Some(i) => {
            cands.remove(i);
            if i < pos.len() { pos.remove(i) } else { vec![] }
        }
        None => vec![],
    };
    cands.insert(at, fix.to_string());
    pos.insert(at.min(pos.len()), p);
    (cands, pos)
}

/// 推した用語の出どころの名前（「核」でないので、位置の印が付く）
const GUESSED: &str = "推した用語";
/// 1つの作品の本文と、数えた語
#[derive(Default)]
struct Body {
    text: Option<std::sync::Arc<std::sync::OnceLock<String>>>,
    /// いま読んでいる物（読み終わったら `text` へ）
    next: Option<std::sync::Arc<std::sync::OnceLock<String>>>,
    at: Option<Instant>,
    counts: HashMap<String, u64>,
}
/// 1つの作品の、読みを推した用語
#[derive(Default)]
struct Guessed {
    hash: String,
    people: Terms,
    /// まだ推していない（表記, 回数）。後ろから取る
    todo: Vec<(String, u64)>,
    /// 推した（表記, 読み〔推せなければ空〕, 回数）
    done: Vec<(String, String, u64)>,
}
/// 用語の読みを推す：人物の名前はその読み、「〜君・〜殿・〜派・〜家」は決まった読み、残りは解析器の読み。かなにならなければ空
fn guess_term(name: &str, people: &Terms, analyze: &dyn Fn(&str) -> Vec<Word>) -> String {
    let plain: String = name.chars().filter(|c| !matches!(c, '・' | '･' | ' ' | '\u{3000}' | '=' | '＝')).collect();
    let mut stem = plain.as_str();
    let mut tail = "";
    if let Some(p) = plain.char_indices().next_back().map(|(i, _)| i).filter(|_| clen(&plain) >= 3) {
        let before = plain[..p].chars().next_back().unwrap_or(' ');
        // 大神殿・兄君のような、ひとまとまりの語は切らない
        let person = !"兄姉父母爺婆嬢神宮館".contains(before);
        let house = matches!(before, 'ァ'..='ヶ' | 'ー' | '爵' | '族') || people.iter().any(|(w, _)| *w == plain[..p]);
        tail = match &plain[p..] {
            "君" if person => "くん",
            "殿" if person => "どの",
            "派" if person => "は",
            "家" if house => "け",
            _ => "",
        };
        if !tail.is_empty() {
            stem = &plain[..p];
        }
    }
    let r = people.iter().find(|(w, _)| w == stem).map(|(_, r)| r.clone()).or_else(|| reading_with_terms(stem, people, analyze)).unwrap_or_else(|| analyze(stem).iter().map(|w| w.r.as_str()).collect());
    let r = hira(&format!("{r}{tail}"));
    if all_hira(&r) && clen(&r) >= 2 { r } else { String::new() }
}

/// `text` の中の辞書の語（2字以上・漢字かカタカナを含む・前後が同じ種類の字で続かない。長い語が先）を辞書の読みに、
/// 残りを `analyze` の読みにしてつなぐ。辞書の語が1つも無ければ None
fn reading_with_terms(text: &str, terms: &[(String, String)], analyze: &dyn Fn(&str) -> Vec<Word>) -> Option<String> {
    let kind = |c: char| match c {
        '一'..='鿿' | '々' => 1,
        'ァ'..='ヶ' | 'ー' => 2,
        _ => 0,
    };
    let joins = |a: Option<char>, b: Option<char>| matches!((a, b), (Some(a), Some(b)) if kind(a) != 0 && kind(a) == kind(b));
    let mut out = String::new();
    let mut plain = String::new();
    let mut hit = false;
    let mut at = 0;
    let read = |s: &str| analyze(s).iter().map(|w| w.r.as_str()).collect::<String>();
    while at < text.len() {
        let rest = &text[at..];
        let term = terms
            .iter()
            .filter(|(w, _)| {
                clen(w) >= 2
                    && rest.starts_with(w.as_str())
                    && w.chars().any(|c| kind(c) != 0)
                    && !joins(text[..at].chars().next_back(), w.chars().next())
                    // 人の名前のあとの敬称・複数の字は、語の続きと見ない
                    && (rest[w.len()..].starts_with(['様', '君', '殿', '氏', '達']) || !joins(w.chars().next_back(), rest[w.len()..].chars().next()))
            })
            .max_by_key(|(w, _)| w.len());
        if let Some((w, r)) = term {
            if !plain.is_empty() {
                out.push_str(&read(&plain));
                plain.clear();
            }
            out.push_str(&hira(r));
            hit = true;
            at += w.len();
        } else {
            let c = rest.chars().next()?;
            plain.push(c);
            at += c.len_utf8();
        }
    }
    if !hit {
        return None;
    }
    if !plain.is_empty() {
        out.push_str(&read(&plain));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    /// 用語の読みを推す：人物の読み・決まった終わり方を先に、残りは解析器
    #[test]
    fn guesses_the_reading_of_a_term() {
        let an = |t: &str| vec![crate::Word { s: t.to_string(), r: match t { "リーン" => "リーン", "大神殿" => "だいしんでん", "白" => "しろ", _ => "漢" }.to_string() }];
        let people = vec![("月影".to_string(), "つきかげ".to_string())];
        let g = |t: &str| super::guess_term(t, &people, &an);
        assert_eq!([g("月影君"), g("月影家"), g("リーン家"), g("大神殿"), g("謎")], ["つきかげくん", "つきかげけ", "りーんけ", "だいしんでん", ""]);
    }
    /// 再変換：選んだ字の中の辞書の語は辞書の読み、残りは解析器の読み
    #[test]
    fn reads_the_dictionary_words_inside_a_selection() {
        let an = |t: &str| vec![crate::Word { s: t.to_string(), r: format!("<{t}>") }];
        let t = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        let terms = t(&[("月影", "つきかげ"), ("月影丸", "つきかげまる"), ("リナ", "りな"), ("ああ", "ああ")]);
        let r = |s: &str| super::reading_with_terms(s, &terms, &an);
        assert_eq!(r("月影が来た").as_deref(), Some("つきかげ<が来た>"));
        assert_eq!(r("朝、月影丸とリナが").as_deref(), Some("<朝、>つきかげまる<と>りな<が>"), "長い語が先");
        // 前後に漢字・カタカナが続くときは、別の語の一部かもしれないので使わない
        assert_eq!(r("半月影絵"), None);
        assert_eq!(r("カリナの"), None);
        assert_eq!(r("月影様").as_deref(), Some("つきかげ<様>"), "敬称は別");
        assert_eq!(r("カリナと月影").as_deref(), Some("<カリナと>つきかげ"));
        assert_eq!(r("ああ走った"), None, "かなだけの語では替えない");
        assert_eq!(super::reading_with_terms("月影", &[], &an), None);
    }

    use super::*;

    /// 「なに」を「何」にした形：語の頭の「なに」だけを替え、「みなに」「なにわ」「なにげない」は替えない
    #[test]
    fn nani_becomes_nani_only_at_a_word_start() {
        assert_eq!(nani_to_nani("なにしましょうか"), vec!["何しましょうか"]);
        assert_eq!(nani_to_nani("ナニしてるの"), vec!["何してるの"]);
        assert_eq!(nani_to_nani("なに"), vec!["何"]);
        assert_eq!(nani_to_nani("今日はなにしましょうか"), vec!["今日は何しましょうか"]);
        assert_eq!(nani_to_nani("これはなに"), vec!["これは何"]);
        assert_eq!(nani_to_nani("なにやってんの"), vec!["何やってんの"]);
        for c in ["皆にしましょう", "みなにしましょう", "見なにしましょう", "はなに水をやる", "なにわの街", "なにげない", "なにとぞ", "ハナニ", "かんなにした", "花にみず", "はなにみず"] {
            assert!(nani_to_nani(c).is_empty(), "{c} は替えない：{:?}", nani_to_nani(c));
        }
    }

    /// 打っている途中かは、頼みが着いた時で決める（文脈が長く、点数づけに 85ms かかったあとで決めていたため、
    /// 間が 350ms ほどの打鍵が 400ms を越え、zenz が打鍵の 28% で動いて 1回 298ms になった）
    #[test]
    fn typing_is_judged_when_the_request_arrives() {
        let t0 = Instant::now();
        let last = Some(("もろ".to_string(), t0));
        let at = t0 + std::time::Duration::from_millis(350);
        assert!(typing_at(last.as_ref(), "もろち", at));
        assert!(!typing_at(last.as_ref(), "もろち", t0 + std::time::Duration::from_millis(450)));
        assert!(!typing_at(last.as_ref(), "もろ", at), "同じ読み（スペース）は打鍵でない");
        assert!(!typing_at(last.as_ref(), "かき", at), "読みが続いていない");
        assert!(!typing_at(None, "もろち", at));
    }
    /// 裏の並べ直し：打っているあいだは zenz なし、手が止まったらフロントエンドが並べ直しを頼む
    #[test]
    fn how_each_request_is_answered() {
        let plain = Ask::default();
        let reorder = Ask { reorder: true, ..Ask::default() };
        let recheck = Ask { recheck: true, ..Ask::default() };
        // 打っている途中：zenz なし・「もしかして」なし
        assert_eq!(answer_plan(true, false, plain, false, false), (false, false));
        // 間があいた打鍵：zenz あり
        assert_eq!(answer_plan(false, false, plain, false, false), (true, false));
        // 並べ直し：同じ読みでも、zenz で並べるだけで「もしかして」は試さない（スペースではない）
        assert_eq!(answer_plan(false, true, reorder, false, false), (true, false));
        // 確かめ直し：見えている並べ方と同じに（並べ直したあとなら zenz、そうでなければなし）。「もしかして」は試す
        assert_eq!(answer_plan(false, true, recheck, false, true), (true, true));
        assert_eq!(answer_plan(false, true, recheck, false, false), (false, true));
        // スペース：zenz と「もしかして」
        assert_eq!(answer_plan(false, true, plain, false, false), (true, true));
    }

    /// 並べ直しの頼みは、前の答えが同じ読みと文脈で zenz を使っていたら、それをそのまま返す（zenz をもう一度回さない）
    #[test]
    fn reorder_reuses_a_zenz_answer() {
        let last = LastAns { reading: "かれは".into(), context: "朝。".into(), zenz: true, cands: vec!["彼は".into()], pos: vec![vec![]], typo_done: false, head_empty: true, work: String::new(), pinned: vec![], place: String::new() };
        assert!(last.reusable("かれは", "朝。"));
        assert!(!last.reusable("かれ", "朝。"), "読みが違う");
        assert!(!last.reusable("かれは", "夜。"), "文脈が違う");
        let typed = LastAns { zenz: false, ..last };
        assert!(!typed.reusable("かれは", "朝。"), "打っている途中の答え（zenz なし）は使い回さない");
    }

    /// 数字を打った読み：数字の並びが読みと違う崩れた形（1一月7日・202六年・二026年・226年）を出さず、
    /// 1位を漢数字にした形（十一月七日・二〇二六年）を2番目に足す。〓 と、前後に空白の付いた形も出さない
    #[test]
    fn numbers() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            number_cleanup("11がつ7か", v(&["11月7日", "11月7か", "1一月7日", "11月つ7日", "十1月7日", "1十1月7日", "十一月七日"])),
            v(&["11月7日", "11月7か", "11月つ7日", "十一月七日"])
        );
        assert_eq!(number_cleanup("2026ねん", v(&["2026年", "2026年 ", "二026年", "202六年", "226年", "20126年", "二〇二六年"])), v(&["2026年", "二〇二六年"]));
        assert_eq!(number_cleanup("3にん", v(&["3人", "三人", "3人〓", "3名"])), v(&["3人", "三人", "3名"]));
        // 数字の無い読みでは、〓 と空白の形だけを除く（「一緒」などの漢数字の字は残す）
        assert_eq!(number_cleanup("いっしょに", v(&["一緒に", "一緒に ", "〓緒に"])), v(&["一緒に"]));
        assert_eq!(number_cleanup("2にんでいっしょに", v(&["2人で一緒に"])), v(&["2人で一緒に"]));
        // 全角の数字も同じ数字として見る
        assert_eq!(number_cleanup("１１がつ", v(&["11月", "１１月", "1一月"])), v(&["11月", "１１月"]));
        // 漢数字の形：4桁より短い数は位取り（十一）、4桁以上と 0 で始まる数は1字ずつ（二〇二六・〇七）
        assert_eq!(kansuji_form("11がつ7か", "11月7日").as_deref(), Some("十一月七日"));
        assert_eq!(kansuji_form("2026ねん", "2026年").as_deref(), Some("二〇二六年"));
        assert_eq!(kansuji_form("3にん", "3人").as_deref(), Some("三人"));
        assert_eq!(kansuji_form("100にん", "100人").as_deref(), Some("百人"));
        assert_eq!(kansuji_form("07", "07").as_deref(), Some("〇七"));
        assert_eq!(kansuji_form("１１がつ", "１１月").as_deref(), Some("十一月"));
        // 小数・時刻・日付の区切りのある形と、数字の並びが読みと違う1位には作らない
        assert_eq!(kansuji_form("3.14", "3.14"), None);
        assert_eq!(kansuji_form("10:30", "10:30"), None);
        assert_eq!(kansuji_form("11がつ", "1一月"), None);
        assert_eq!(kansuji_form("かれは", "彼は"), None);
        assert_eq!(kansuji_form("さんにん", "三人"), None);
        // 縦書きの原稿では漢数字が1番目、横書き・分からないとき・学習で1位が決まっている読みは2番目
        assert_eq!(kansuji_slot(Some(true), false), 0);
        assert_eq!(kansuji_slot(Some(true), true), 1);
        assert_eq!(kansuji_slot(Some(false), false), 1);
        assert_eq!(kansuji_slot(None, false), 1);
    }

    /// 旧字：1位の字を常用漢字表の旧字にした形を、候補のいちばん後ろに1つ
    #[test]
    fn old_forms() {
        assert_eq!(kyuji_form("国語").as_deref(), Some("國語"));
        assert_eq!(kyuji_form("学校の桜").as_deref(), Some("學校の櫻"));
        assert_eq!(kyuji_form("弁当").as_deref(), Some("辨當"));
        assert_eq!(kyuji_form("彼は"), None, "旧字の無い字だけなら作らない");
        assert_eq!(kyuji_form("「"), None);
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(with_kyuji(v(&["国語", "古語", "國語"])), v(&["国語", "古語", "國語"]), "もうあれば足さない");
        assert_eq!(with_kyuji(v(&["国語", "古語"])), v(&["国語", "古語", "國語"]));
        let many: Vec<String> = (0..25).map(|i| if i == 0 { "国語".to_string() } else { format!("語{i}") }).collect();
        let w = with_kyuji(many);
        assert_eq!(w.len(), MAX_CANDS);
        assert_eq!(w.last().map(String::as_str), Some("國語"), "出す数の中のいちばん後ろ");
        assert_eq!(with_kyuji(vec![]), Vec::<String>::new());
    }

    /// SPACE の前に並べ直し（zenz）が済んでいたら、SPACE はその並びを使い回し、「もしかして」だけを足す
    /// （並べ直しの答えのあとに SPACE が zenz をもう一度回し、406.9ms 待った）
    #[test]
    fn space_after_a_reorder_reuses_it() {
        let last = LastAns { reading: "おもしいろ".into(), context: "".into(), zenz: true, cands: vec!["面白色".into(), "重視色".into()], pos: vec![vec![1], vec![2]], typo_done: false, head_empty: true, work: "w".into(), pinned: vec![], place: String::new() };
        assert!(last.space_reusable("おもしいろ", ""));
        assert!(!last.space_reusable("おもしろ", ""), "読みが違う");
        let done = LastAns { typo_done: true, ..last.clone() };
        assert!(!done.space_reusable("おもしいろ", ""), "もう「もしかして」まで見た答え（SPACE の答え）は使い回さない");
        let typed = LastAns { zenz: false, ..last.clone() };
        assert!(!typed.space_reusable("おもしいろ", ""), "zenz で並べていない答え");
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(put_typo(v(&["面白色", "重視色"]), vec![vec![1], vec![2]], "おもしろい"), (v(&["面白色", "おもしろい", "重視色"]), vec![vec![1], vec![], vec![2]]));
        assert_eq!(put_typo(v(&["面白色", "おもしろい"]), vec![vec![1], vec![3]], "おもしろい"), (v(&["面白色", "おもしろい"]), vec![vec![1], vec![3]]), "もう2番目にあれば動かさない");
        assert_eq!(put_typo(v(&["面白色", "a", "おもしろい"]), vec![vec![1], vec![], vec![3]], "おもしろい"), (v(&["面白色", "おもしろい", "a"]), vec![vec![1], vec![3], vec![]]));
    }

    /// エンジンが位置を決めた候補の印（フロントエンドはこの印の候補を落とさず動かさない）：
    /// 「核」以外の出どころの候補と、数字を打った読みの1番目
    /// 「エンジンのとおりに並べる」版（feature engine-order）：
    /// 上から2個と、ふだんの印（「核」以外の出どころ）に印を付ける。上の並びはエンジンのまま、3番目からはフロントエンドの辞書が並べ直し、
    /// 読めない妙な候補（11月7火・日11月7日 など）を落とす（作品の区切り 300 で1位の当たり 68.0% → 82.0%。全部に印だと妙な候補が窓に残った。
    /// 縦書きの4番目が「日11月7日」）
    #[cfg(feature = "engine-order")]
    #[test]
    fn engine_order_pins_the_top_two() {
        let c = |t: &str, s: &str| Cand { text: t.into(), src: s.into() };
        assert_eq!(pins_of("かれは", &[c("彼は", "核"), c("カレハ", "核"), c("枯れは", "核")]), [true, true, false]);
        assert_eq!(pins_of("11がつ7か", &[c("十一月七日", "漢数字"), c("11月7日", "核"), c("11月7か", "核"), c("日11月7日", "核")]), [true, true, false, false]);
        assert_eq!(pins_of("こくご", &[c("国語", "核"), c("古語", "核"), c("刻後", "核"), c("國語", "旧字")]), [true, true, false, true]);
        assert_eq!(pins_of("x", &[]), Vec::<bool>::new());
    }

    /// 辞書チューニングで上げた字（優先）・下げた字（下げる）には位置の印が付く。下げた字に印が無いと、
    /// フロントエンドが辞書の重さで1番目へ戻していた
    #[cfg(not(feature = "engine-order"))]
    #[test]
    fn tuned_candidates_are_pinned() {
        let c = |t: &str, s: &str| Cand { text: t.into(), src: s.into() };
        let cands = [c("汽者", "優先"), c("騎者", "核"), c("棋者", "核"), c("記者", "下げる")];
        assert_eq!(pins_of("きしゃ", &cands), [true, false, false, true]);
    }

    #[cfg(not(feature = "engine-order"))]
    #[test]
    fn pins_mark_what_the_engine_placed() {
        let c = |t: &str, s: &str| Cand { text: t.into(), src: s.into() };
        assert_eq!(pins_of("11がつ7か", &[c("11月7日", "核"), c("十一月七日", "漢数字"), c("11月7か", "核")]), [true, true, false]);
        // 縦書きで漢数字の形が1番目のときは、元の数字の形（2番目）にも印（ノートPC：印が無く、辞書の並べ直しで 11月7か の下へ落ちた）
        assert_eq!(pins_of("11がつ7か", &[c("十一月七日", "漢数字"), c("11月7日", "核"), c("11月7か", "核")]), [true, true, false]);
        assert_eq!(pins_of("かれは", &[c("彼は", "核"), c("カレハ", "核")]), [false, false], "数字の無い読みの1番目は印なし");
        assert_eq!(pins_of("こくご", &[c("国語", "作品辞書"), c("古語", "核"), c("國語", "旧字")]), [true, false, true]);
        assert_eq!(pins_of("x", &[]), Vec::<bool>::new());
        // SPACE で「もしかして」を足したときは、足した候補に印を付け、ほかの印は字に付いたまま
        assert_eq!(repin_after(&["面白色".to_string(), "おもしろい".to_string(), "重視色".to_string()], &["面白色".to_string(), "重視色".to_string()], &[true, false], "おもしろい"), [true, true, false]);
    }

    #[test]
    fn ruby() {
        assert_eq!(ruby_to_reading("お｜茶《ちゃ》"), "おちゃ");
        assert_eq!(ruby_to_reading("｜叡智《えいち》の"), "えいちの");
        assert_eq!(strip_ruby("｜叡智《えいち》の"), "叡智の");
        assert_eq!(kplace(2026), "二千二十六");
        assert_eq!(kplace(11), "十一");
    }
    /// 記号1字の読み：打った字が1位・片割れが2位・崩れた形が無い・重なりが無い
    #[test]
    fn symbols() {
        assert_eq!(cut(&one_symbol("「"), 0, 2), ["「", "『"]);
        assert_eq!(cut(&one_symbol("（"), 0, 3), ["（", "(", "「"]);
        assert_eq!(cut(&one_symbol("("), 0, 3), ["(", "（", "「"]);
        assert_eq!(cut(&one_symbol("!"), 0, 3), ["!", "！", "‼"]);
        assert_eq!(cut(&one_symbol("/"), 0, 3), ["/", "／", "・"]);
        assert_eq!(cut(&one_symbol("・"), 0, 3), ["・", "･", "…"]);
        assert_eq!(cut(&one_symbol("-"), 0, 3), ["-", "－", "ー"]);
        assert_eq!(cut(&one_symbol("ー"), 0, 3), ["ー", "－", "-"]);
        assert!(one_symbol("Ａ").is_empty() && one_symbol("漢").is_empty());
        // 「もしかして」の決まり（もっともらしさ〔typo_natural〕で比べる形）：1.0 以上よくなり、直した側が -0.3 より悪くない
        assert!(typo_gate(-3.12, -0.2) && typo_gate(-2.11, -0.01) && typo_gate(-1.4, -0.29) && typo_gate(-1.22, -0.0));
        assert!(!typo_gate(-1.85, -0.68) && !typo_gate(-1.0, -0.21) && !typo_gate(-0.5, -0.05) && !typo_gate(-3.0, -0.31));
        assert_eq!(double_quote_form("「かれは", "「彼は").as_deref(), Some("『彼は"));
        assert_eq!(double_quote_form("「", "「"), None);
        assert_eq!(double_quote_form("かれは", "彼は"), None);
        assert!(one_symbol("あ").is_empty() && one_symbol("a").is_empty() && one_symbol("「か").is_empty());
        let keys: Vec<String> = (0x21u32..0x7f).filter_map(char::from_u32).filter(|c| !c.is_alphanumeric()).flat_map(|c| [c, width_twin(c).unwrap()]).map(String::from)
            .chain("、。・ー〜…‥「」『』【】〈〉《》〔〕“”‘’￥".chars().map(String::from)).collect();
        for k in &keys {
            let v = one_symbol(k);
            assert!(v.len() >= 2, "{k} の仲間が無い");
            assert_eq!(v[0], *k);
            assert_eq!(HashSet::<&String>::from_iter(&v).len(), v.len(), "{k} に重なり");
        }
    }

    /// （上に出た形は「2026年12月5日」）：
    /// 日付・時刻は、その読みのふつうの語（昨日・今日・明日…）より上に置かない。置くのは5番目から。英語の綴りは2番目からのまま
    #[test]
    fn dates_come_after_the_plain_word() {
        let v = |a: &[&str]| -> Vec<String> { a.iter().map(|s| s.to_string()).collect() };
        let at = |o: &[String], s: &str| o.iter().position(|c| c == s).unwrap();
        let d = v(&["2026年12月5日", "2026/12/05"]);
        // 1番目が別の語でも、日付は「昨日」より上に置かない
        let o = place_extra("きのう", v(&["機能", "帰納", "昨日", "気嚢", "既納", "帰農"]), &d, &[]);
        assert!(at(&o, "昨日") < at(&o, "2026年12月5日"), "{o:?}");
        let o = place_extra("きのう", v(&["きのう", "昨日", "機能"]), &d, &[]);
        assert!(at(&o, "昨日") < at(&o, "2026年12月5日"), "{o:?}");
        // 1番目が「昨日」でも、日付は5番目から（漢字の候補を先に）
        let o = place_extra("きのう", v(&["昨日", "機能", "帰納", "帰農", "気嚢"]), &d, &[]);
        assert_eq!(o, v(&["昨日", "機能", "帰納", "帰農", "2026年12月5日", "2026/12/05", "気嚢"]));
        // 候補が少なければ、いちばん後ろ
        assert_eq!(place_extra("きのう", v(&["昨日"]), &d, &[]), v(&["昨日", "2026年12月5日", "2026/12/05"]));
        // ふつうの語が5番目より後ろなら、そのすぐ後ろ
        let o = place_extra("きのう", v(&["a", "b", "c", "d", "e", "昨日", "f"]), &d, &[]);
        assert_eq!(o, v(&["a", "b", "c", "d", "e", "昨日", "2026年12月5日", "2026/12/05", "f"]));
        // ほかの読みの語
        for (r, w) in [("きょう", "今日"), ("あした", "明日"), ("あす", "明日"), ("おととい", "一昨日"), ("あさって", "明後日"), ("いま", "今"), ("ことし", "今年")] {
            let o = place_extra(r, v(&["x", w, "y"]), &d, &[]);
            assert!(at(&o, w) < at(&o, "2026年12月5日"), "{r} {o:?}");
        }
        // 英語の綴りは2番目からのまま
        assert_eq!(place_extra("てすと", v(&["テスト", "手数と"]), &[], &v(&["test"])), v(&["テスト", "test", "手数と"]));
    }

    /// 文脈の代わりは、本当に確定した字だけ（通しは）
    #[test]
    fn only_what_was_committed_stands_in_for_the_context() {
        let t = Instant::now();
        let later = |s: u64| t + std::time::Duration::from_secs(s);
        let mut r = Recent::default();
        r.asked("LINE.exe", true);
        assert_eq!(r.context_for("きのう", t), "");
        r.committed("line.exe", 1, "きのうは", "昨日は", t);
        r.committed("line.exe", 2, "", "、", t);
        r.committed("line.exe", 3, "あめが", "雨が", t);
        assert_eq!(r.context_for("ふる", t), "昨日は、雨が");
        // すぐ前の確定と同じ読みを打ち直している（続きまで打ったとき・打ちかけのローマ字があるときも）
        for again in ["あ", "あめ", "あめg", "あめが", "あめがふる"] {
            assert_eq!(r.context_for(again, t), "昨日は、", "{again}");
        }
        // 1字ずつ消した。番号の違う知らせは見ない
        r.retracted(2, "");
        r.retracted(3, "雨");
        assert_eq!(r.context_for("ふる", t), "昨日は、雨");
        r.retracted(3, "");
        assert_eq!(r.context_for("ふる", t), "昨日は、");
        // 時間がたったら使わない。次の確定は、古い字に続けない
        assert_eq!(r.context_for("ふる", later(RECENT_SECS)), "");
        r.committed("line.exe", 4, "ふる", "降る", later(RECENT_SECS));
        assert_eq!(r.context_for("よる", later(RECENT_SECS)), "降る");
        // 短い読み（助詞など）は、打ち直しと見ない
        r.committed("line.exe", 5, "は", "は", later(RECENT_SECS));
        assert_eq!(r.context_for("はれ", later(RECENT_SECS)), "降るは");
        // ほかのアプリの確定・ほかのアプリでの変換・文脈をくれるアプリでは、覚えを捨てる
        r.committed("notepad.exe", 6, "あ", "亜", later(RECENT_SECS));
        assert_eq!(r.context_for("よる", later(RECENT_SECS)), "");
        r.asked("Code.exe", false);
        r.committed("Code.exe", 7, "あさ", "朝", t);
        assert_eq!(r.context_for("よる", t), "");
        // 誤って確定した字を、アプリが教えないまま消して、同じ読みで確定し直した。誤りは残らない
        r.asked("LINE.exe", true);
        r.committed("LINE.exe", 9, "それを", "それを", t);
        r.committed("LINE.exe", 10, "ことわるなら", "コトワルナラ", t);
        r.committed("LINE.exe", 11, "ことわるなら", "断るなら", t);
        assert_eq!(r.context_for("いま", t), "それを断るなら");
        // 短い読みの確定は、打ち直しと見ない
        r.committed("LINE.exe", 12, "こと", "事", t);
        assert_eq!(r.context_for("いま", t), "それを断るなら事");
        // 前の字を見せないアプリで、消した数だけが届く。確定をまたいで消しても、残りだけを使う
        r.erased("line.exe", Some(1));
        assert_eq!(r.context_for("いま", t), "それを断るなら");
        r.erased("LINE.exe", Some(3));
        assert_eq!(r.context_for("いま", t), "それを断");
        r.erased("Code.exe", Some(3));
        assert_eq!(r.context_for("いま", t), "それを断", "ほかのアプリの分は見ない");
        r.committed("LINE.exe", 13, "", &context_form("……"), t);
        assert_eq!(r.context_for("いま", t), "それを断......");
        r.erased("LINE.exe", Some(1));
        assert_eq!(r.context_for("いま", t), "それを断...", "「…」は3字で1つ");
        r.erased("LINE.exe", None);
        assert_eq!(r.context_for("いま", t), "", "カーソルが動いた");
        assert_eq!(half_width("ほんと？　Ａ１…「」"), "ほんと? A1…「」");
        assert_eq!(context_form("ほんと？……‥￥"), "ほんと?........¥");
        // 長く続いても後ろだけ。切れた確定を消されたら、全部捨てる
        r.asked("LINE.exe", true);
        r.committed("LINE.exe", 8, "", &"長".repeat(100), t);
        assert_eq!(clen(&r.context_for("よる", t)), RECENT_CHARS);
        r.retracted(8, "長");
        assert_eq!(r.context_for("よる", t), "");
    }
}
