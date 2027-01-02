// rittoku: Rittoku IME の再変換（確定した字を選んで変換し直す）
//!
//! 入口は2つ：字を選んで変換キー（フロントエンドのメニューの「再変換」）と、Windows の再変換の口
//! （ITfFnReconversion）。どちらも `start_reconversion` を呼ぶ。
//!
//! 読み：このブリッジで確定した字と読みの組で引く。引けなければ解析器で推す。
//! 推せなければ字のまま。組はメモリーだけに持ち、DLL はアプリごとに読み込まれるので、アプリごとになる。
//!
//! 元の字は消さない：再変換の字は選んだ範囲の上に打つ字として置かれる（範囲は打つ字に置き換わる）。確定せずに
//! 終わる動き（Escape・取り消し・Backspace で空・フォーカスが外れる）では、`guard_reconversion` が終わりの動きを
//! 元の字の確定に替えて、元の字を戻す。フロントエンドは、動きを当てる前に必ず `guard_reconversion` を通す。

use super::state::consumed;
#[allow(unused_imports)]
use super::*;

/// 再変換する字の上限（字数）。長い選び（段落など）は再変換しない
pub const RECONVERT_MAX_CHARS: usize = 64;
/// 覚えておく確定の組の数
const PAIRS_MAX: usize = 256;
/// 解析器を待つ間（文節編集と同じ）
const RECONVERT_ANALYSIS_WAIT: Duration = super::state::ANALYSIS_WAIT;

/// 再変換の欄
#[derive(Debug, Default)]
pub(crate) struct Reconv {
    /// 再変換している元の字（再変換していなければ None）
    pub(crate) original: Option<String>,
    /// 再変換を始めたときの読み（打ち足した・消したあとの一覧には、元の字を足さないため）
    pub(crate) reading: String,
    /// このブリッジで確定した（字, 読み）。新しいものが後ろ
    pub(crate) pairs: std::collections::VecDeque<(String, String)>,
    /// 読みが推せず字のままで再変換している（その確定は予測・学習・確定の知らせに書かない：読みが漢字のため）
    pub(crate) as_is: bool,
    /// 変換キーのメニューを出している（選んでいる項目）
    pub(crate) menu: Option<usize>,
    /// メニューで選んだ、フロントエンドに頼むこと（設定のアプリを開く）
    pub(crate) request: Option<MenuRequest>,
    /// 選んだ字に付いていたルビか傍点の印の前と後ろ（`marks_of`）。候補を確定したら（`with_marks`）、字だけを替えて印を戻す
    pub(crate) marks: Option<(String, String)>,
    /// 守りが元の字の確定に替えた（フロントエンドが括弧の対を足さないための印。ブリッジの中で守りを通したときも残す）
    pub(crate) restored: bool,
}

/// 変換キーのメニューの項目（再変換・単語を登録・この文を学習）
pub const RECONVERT_MENU: [&str; 3] = ["再変換", "単語を登録", "この文を学習"];

/// メニューで選んだ、フロントエンドに頼むこと。元の字は戻してから頼む
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuRequest {
    /// 設定のアプリの単語の登録を、字と読み（推せなければ空）を埋めて開く
    Register { word: String, reading: String },
    /// 設定のアプリの「文章から覚える」を、字を埋めて開く
    Learn { text: String },
}

/// 選んだ字が、丸ごと1つのルビ（`｜字《よみ》`・`字《よみ》`）か傍点（`《《字》》`）なら、（前の印, 字, 後ろの印）。
/// 前後にほかの字があるとき・いくつも並ぶときは None（どこへ戻すか決められないので、今までどおり丸ごと置き換える）
pub fn marks_of(text: &str) -> Option<(&str, &str, &str)> {
    let plain = |s: &str| !s.is_empty() && !s.contains(['｜', '《', '》']);
    if let Some(base) = text.strip_prefix("《《").and_then(|t| t.strip_suffix("》》")) {
        return plain(base).then_some(("《《", base, "》》"));
    }
    let bar = if text.starts_with('｜') { '｜'.len_utf8() } else { 0 };
    let open = text.find('《')?;
    let ruby = text[open + '《'.len_utf8()..].strip_suffix('》')?;
    let base = text.get(bar..open)?;
    (plain(base) && plain(ruby)).then_some((&text[..bar], base, &text[open..]))
}

/// 再変換の読みをどこから取ったか
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadingFrom {
    /// このブリッジで確定した字と読みの組
    Commit,
    /// 解析器が推した読み
    Analyzer,
    /// 推せなかったので字のまま
    AsIs,
}

impl EngineBridge {
    /// 確定した字と読みの組を覚える（`record_commit` から。パスワード欄・鍵のような字は呼ぶ前に除いてある）
    pub(crate) fn remember_pair(&mut self, reading: &str, text: &str) {
        if reading.is_empty() || text.is_empty() || reading == text {
            return;
        }
        let pairs = &mut self.reconv.pairs;
        pairs.retain(|(t, _)| t != text);
        pairs.push_back((text.to_string(), reading.to_string()));
        while pairs.len() > PAIRS_MAX {
            pairs.pop_front();
        }
    }

    /// `text` を再変換してよいか：何も打っていない・パスワード欄でない・1字から上限まで・改行や制御の字が無い
    pub fn can_reconvert(&self, text: &str) -> bool {
        !self.is_active() && !self.ctx.private_field && Self::reconvertible_text(text)
    }

    /// 字だけの条件：1字から上限まで・改行や制御の字が無い・空白だけでない（欄の見分けはフロントエンドが今の欄でする）
    pub fn reconvertible_text(text: &str) -> bool {
        let n = text.chars().count();
        (1..=RECONVERT_MAX_CHARS).contains(&n)
            && !text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{FFFC}'))
            && !text.trim().is_empty()
    }

    /// 再変換の読み：確定した組（丸ごと合う、いちばん新しいもの）→ エンジン（覚えた確定・作品辞書 → 解析器）→ 字のまま
    pub fn reconversion_reading(&self, text: &str) -> (String, ReadingFrom) {
        if let Some((_, r)) = self.reconv.pairs.iter().rev().find(|(t, _)| t == text) {
            return (r.clone(), ReadingFrom::Commit);
        }
        // エンジンは、作品辞書などから読みを引けたら、字を丸ごと1語で返す
        let request = crate::engine_client::AnalyzeRequest { reconvert: true, ..crate::engine_client::AnalyzeRequest::of(text) };
        let analyzed = self.client.as_ref().and_then(|c| {
            let words = c.analyze(&[request], RECONVERT_ANALYSIS_WAIT)?.pop()?;
            reading_of_words(text, &words)
        });
        match analyzed {
            Some(r) => (r, ReadingFrom::Analyzer),
            None => (text.to_string(), ReadingFrom::AsIs),
        }
    }

    /// 再変換の読み。印つきの字は、まず印ごと引く（エンジンはルビの読みを使う）。返った読みに印が残っている・推せなかったときは、
    /// 印の中の字だけで引き直す（印つきの読みで変換すると、確定で印が二重になる）
    fn reading_without_marks(&self, original: &str) -> (String, ReadingFrom) {
        let got = self.reconversion_reading(original);
        match marks_of(original) {
            Some((_, base, _)) if got.1 == ReadingFrom::AsIs || got.0.contains(['｜', '《', '》']) => self.reconversion_reading(base),
            _ => got,
        }
    }

    /// 再変換を始める：`original`（選んだ字）を読み（`reading`、None なら `reconversion_reading`）で変換し、
    /// 候補の窓を開く。打っている字があるとき・再変換できない字のときは None（キーはアプリへ）
    pub fn start_reconversion(&mut self, original: &str, reading: Option<&str>) -> Option<KeyOutcome> {
        if !self.can_reconvert(original) {
            return None;
        }
        Some(self.begin_reconversion(original, reading))
    }

    /// 再変換に入る（呼ぶ前に、再変換してよい字かを見てある）
    fn begin_reconversion(&mut self, original: &str, reading: Option<&str>) -> KeyOutcome {
        self.reconv.menu = None;
        let (reading, from) = match reading {
            Some(r) if !r.is_empty() => (r.to_string(), ReadingFrom::Commit),
            _ => self.reading_without_marks(original),
        };
        self.reconv.as_is = from == ReadingFrom::AsIs;
        self.ctx.passing = false;
        self.composing.reset();
        // 選んだ字の変換で、消した直後の打ち直しではない（D0304）
        self.end_erase();
        self.composing.insert_reading(&reading);
        self.reconv.reading = self.composing.full_reading();
        let candidates = self.dispatch_live();
        self.phase = Phase::Composing { candidates };
        self.reconv.original = Some(original.to_string());
        self.reconv.marks = marks_of(original).map(|(a, _, b)| (a.to_string(), b.to_string()));
        let mut out = self.handle_space();
        out.consumed = true;
        if !self.is_active() {
            // 変換に入れなかった：元の字を戻す
            out.actions = self.guard_reconversion(out.actions);
        }
        consumed(out.actions)
    }

    /// 変換キーのメニューを出す：選んだ字を打つ字として置き（字は変えない）、候補の窓に項目を並べる。
    /// 再変換できない字・打っている字があるときは None（キーはアプリへ）
    pub fn start_reconversion_menu(&mut self, original: &str) -> Option<KeyOutcome> {
        if !self.can_reconvert(original) {
            return None;
        }
        self.ctx.passing = false;
        // 前の変換の答え・先読みが、メニューの窓に重ならないように
        self.invalidate_engine_results();
        self.saki_shown = None;
        self.composing.reset();
        self.composing.insert_reading(original);
        self.phase = Phase::Composing { candidates: Vec::new() };
        self.reconv.original = Some(original.to_string());
        // メニューのあいだの確定（IME のオフ・執筆の道具のキー）は元の字のまま：記録しない
        self.reconv.as_is = true;
        self.reconv.menu = Some(0);
        self.reconv.request = None;
        Some(consumed(vec![
            Action::UpdatePreedit { text: original.to_string() },
            Self::menu_shown(0),
        ]))
    }

    fn menu_shown(selected: usize) -> Action {
        Action::ShowCandidates {
            list: RECONVERT_MENU.iter().map(|s| s.to_string()).collect(),
            selected,
        }
    }

    /// メニューを出しているか
    pub fn is_reconversion_menu(&self) -> bool {
        self.reconv.menu.is_some()
    }

    /// メニューを出しているあいだのキー。フロントエンドは、ほかの handle_* の前にこれを呼ぶ（出していなければ None）。
    /// ↑↓・Tab で選び、Enter で決める（1〜3 の数字でも）。Esc とほかのキーは、元の字を戻してメニューを閉じる（キーは食べる）
    pub fn reconversion_menu_key(&mut self, kind: &KeyKind) -> Option<KeyOutcome> {
        let sel = self.reconv.menu?;
        let n = RECONVERT_MENU.len();
        let to = match kind {
            KeyKind::Down | KeyKind::Tab => Some((sel + 1) % n),
            KeyKind::Up | KeyKind::ShiftTab => Some((sel + n - 1) % n),
            _ => None,
        };
        if let Some(to) = to {
            self.reconv.menu = Some(to);
            return Some(consumed(vec![Self::menu_shown(to)]));
        }
        let chosen = match kind {
            KeyKind::Enter | KeyKind::Space => Some(sel),
            KeyKind::Char(c @ '1'..='3') => Some(*c as usize - '1' as usize),
            _ => None,
        };
        let original = self.reconv.original.clone().unwrap_or_default();
        match chosen {
            Some(0) => {
                // 打つ字は元の字のまま：読みで変換し直す（範囲は打つ字の上なので、そのまま置き換わる）
                let mut out = self.begin_reconversion(&original, None);
                out.actions.insert(0, Action::HideCandidates);
                Some(out)
            }
            Some(1) => {
                let (reading, from) = self.reading_without_marks(&original);
                let reading = if from == ReadingFrom::AsIs { String::new() } else { reading };
                // 登録するのは字だけ（ルビと傍点の印は付けない）
                let word = marks_of(&original).map_or(original.as_str(), |(_, base, _)| base).to_string();
                Some(self.close_menu(Some(MenuRequest::Register { word, reading })))
            }
            Some(2) => Some(self.close_menu(Some(MenuRequest::Learn { text: original }))),
            _ => Some(self.close_menu(None)),
        }
    }

    /// メニューを閉じて元の字を戻す（`request` はフロントエンドが `take_menu_request` で受ける）
    fn close_menu(&mut self, request: Option<MenuRequest>) -> KeyOutcome {
        self.reconv.menu = None;
        self.reconv.request = request;
        self.invalidate_engine_results();
        self.composing.reset();
        self.phase = Phase::Empty;
        self.clear_composition();
        let actions = vec![Action::HideCandidates, Action::EndComposition];
        consumed(self.guard_reconversion(actions))
    }

    /// メニューを出していれば閉じて元の字を戻す（メニューを通らない道の入口で）
    pub(crate) fn close_menu_if_open(&mut self) -> Option<KeyOutcome> {
        self.reconv.menu?;
        Some(self.close_menu(None))
    }

    /// 実装の残り 65：候補の窓を開いたまま、選んでいる候補と読みを単語の登録へ。
    /// 変換は続けたまま（窓も閉じない）。頼みはフロントエンドが `take_menu_request` で受けて設定のアプリを開く。
    /// 変換していないとき・F6〜F10 の形・予測の一覧・パスワード欄・鍵のような字は None（キーはアプリへ）
    pub fn register_shown_candidate(&mut self) -> Option<KeyOutcome> {
        if !self.is_converting() || self.ctx.private_field || self.is_reconversion_menu() {
            return None;
        }
        // the list the preview went without, whole for this key
        self.finish_list_now(true);
        let reading = self.shown_reading()?;
        if self.form_shown().is_some() || self.comp.prediction.is_some() {
            return None;
        }
        let word = match &self.phase {
            Phase::Converting { seg: Some(s), .. } => {
                let f = &s.segs[s.focus];
                f.cands.get(f.selected).cloned()
            }
            Phase::Converting { candidates, selected, .. } => candidates.get(*selected).cloned(),
            _ => None,
        }?;
        if word.trim().is_empty() || crate::privacy::is_sensitive(&word) || crate::privacy::is_sensitive(&reading) {
            return None;
        }
        self.reconv.request = Some(MenuRequest::Register { word, reading });
        Some(consumed(Vec::new()))
    }

    /// 実装の残り 96：何も打っていないときに選び直せる、直前の確定の字。
    /// フロントエンドは、カーソルのすぐ前の字がこれと同じときだけ、その範囲を再変換する。
    /// 打っている字があるとき・パスワード欄・まだ確定していない・外から確定したときは None
    pub fn last_commit_for_reconversion(&self) -> Option<&str> {
        let t = self.ctx.last_commit.as_str();
        (!self.is_active() && !self.ctx.private_field && Self::reconvertible_text(t)).then_some(t)
    }

    /// メニューで選んだ頼み（元の字を戻す動きを当てたあとに受ける）
    pub fn take_menu_request(&mut self) -> Option<MenuRequest> {
        self.reconv.request.take()
    }

    /// 再変換している元の字（印ごと）。アプリが変換を終わらせたときに、フロントエンドが戻す
    pub fn reconversion_original(&self) -> Option<String> {
        self.reconv.original.clone()
    }

    /// 再変換しているか
    pub fn is_reconverting(&self) -> bool {
        self.reconv.original.is_some()
    }

    /// いまの確定を記録しないか（字のままの読みで再変換しているとき：読みが漢字なので、予測・学習・確定の知らせに書かない）
    pub(crate) fn reconversion_unrecorded(&self) -> bool {
        self.reconv.original.is_some() && self.reconv.as_is
    }

    /// 再変換の元の字の守り。再変換しているあいだに、確定せずに打つ字を消す動き（EndComposition・空の表示）が来たら、
    /// それを元の字の確定に替える。確定が来たら再変換を終える。フロントエンドは、動きを当てる前に必ずこれを通す
    pub fn guard_reconversion(&mut self, mut actions: Vec<Action>) -> Vec<Action> {
        let Some(original) = self.reconv.original.clone() else {
            return actions;
        };
        if actions.iter().any(|a| matches!(a, Action::Commit { .. })) {
            // 選んだ候補で置き換えた（一部だけ確定して残りを打っていても、残りはふつうの打つ字になる）
            self.reconv.original = None;
            self.reconv.menu = None;
            self.reconv.marks = None;
            return actions;
        }
        let ends = |a: &Action| match a {
            Action::EndComposition => true,
            Action::UpdatePreedit { text } => text.is_empty(),
            _ => false,
        };
        if let Some(i) = actions.iter().position(ends) {
            actions[i] = Action::Commit { text: original };
            self.reconv.marks = None;
            self.reconv.original = None;
            self.reconv.menu = None;
            self.reconv.restored = true;
            if self.is_active() {
                // 確定に替えたので、ブリッジも打つ字を捨てる
                self.composing.reset();
                self.phase = Phase::Empty;
                self.clear_composition();
            }
            return actions;
        }
        if !self.is_active() {
            // ほかの道で終わった（アプリが終わらせた・捨てた）：字はアプリに残っている
            self.reconv.original = None;
            self.reconv.marks = None;
            self.reconv.menu = None;
        }
        actions
    }

    /// 確定した字を、控えたルビか傍点の印で包む。確定の道（候補の確定・打つ字の確定）が字を作ったその場で呼ぶ：
    /// 動きの並びをあとから直す形だと、確定と同じ1打で次の字を打ち始めたとき・確定に先読みの続きを足したときに、印が次の言葉の後ろへずれる。
    /// 途中までの確定は無い（確定は、いつも打つ字の全部）ので、印は前後とも1度で付く
    pub(crate) fn with_marks(&mut self, text: String) -> String {
        match self.reconv.marks.take() {
            Some((before, after)) if !text.is_empty() => format!("{before}{text}{after}"),
            _ => text,
        }
    }

    /// `guard_reconversion` と、その確定が元の字を戻すものか（戻すときは、フロントエンドは括弧の対などを足さずにそのまま書く）
    pub fn guard_reconversion_for_frontend(&mut self, actions: Vec<Action>) -> (Vec<Action>, bool) {
        let was = self.is_reconverting();
        let had_commit = actions.iter().any(|a| matches!(a, Action::Commit { .. }));
        let out = self.guard_reconversion(actions);
        let guarded = was && !had_commit && out.iter().any(|a| matches!(a, Action::Commit { .. }));
        // ブリッジの中で守りを通した確定（Esc・メニューを閉じる）も、元の字を戻すもの
        let earlier = std::mem::take(&mut self.reconv.restored);
        let restored = guarded || (earlier && out.iter().any(|a| matches!(a, Action::Commit { .. })));
        (out, restored)
    }

    /// 再変換のあいだのフォーカスの外れ・入力の切り替え：見えている字でなく、元の字を戻す
    pub(crate) fn flush_reconversion(&mut self) -> Option<KeyOutcome> {
        self.reconv.original.as_ref()?;
        let actions = self.cancel();
        Some(consumed(self.guard_reconversion(actions)))
    }
}

/// 解析器の語から読みを作る。読みの無い語は字のまま（かなの語・記号・数字はそのまま読める）。
/// 語が字の全体を覆っていなければ None
fn reading_of_words(text: &str, words: &[crate::engine_client::Word]) -> Option<String> {
    if words.is_empty() {
        return None;
    }
    let covered: String = words.iter().map(|w| w.surface.as_str()).collect();
    if covered != text {
        return None;
    }
    let reading: String = words
        .iter()
        .map(|w| w.reading.as_deref().filter(|r| !r.is_empty()).unwrap_or(&w.surface))
        .collect();
    // 読みが字のままなら推せなかった（漢字が残っていれば字のまま扱いへ）
    (reading != text || !text.chars().any(is_kanji)).then_some(reading)
}

fn is_kanji(c: char) -> bool {
    matches!(c, '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '々' | '〆' | '\u{F900}'..='\u{FAFF}')
}
