//! Phase state machine with **async** live conversion.
//!
//! Threading model:
//!   * UI thread: advances `ComposingText` and fires an immediate preedit
//!     update with the RAW hiragana (no blocking inference).
//!   * Engine client (`EngineClient`, in production the child
//!     `setsuna-engine daemon` of `child_daemon`): converts each dispatch,
//!     then calls the frontend's `Notify`, which wakes the UI thread (TSF:
//!     a message posted to the service's notify HWND; fcitx5: an event
//!     dispatcher job). The UI thread calls
//!     [`EngineBridge::apply_async_result`] and applies the actions, which
//!     swap the preedit to the kanji top-1.
//!
//! Phases:
//!   * `Empty` — no composition.
//!   * `Composing` — typing; candidates is whatever the last async run
//!     delivered (may be empty while the first job is in flight). Preedit
//!     shows `candidates[0]` if present, else raw hiragana + pending romaji.
//!   * `Converting` — Space was pressed; the candidate window is visible.
//!     ← / → / Shift+← / Shift+→ switch it to segment editing (`segmented`):
//!     the conversion is cut into segments by the engine's alignment, ← / →
//!     move the focused one, Shift+← / Shift+→ resize it, Space / ↑ / ↓ pick
//!     its candidate, Enter commits them all.
//!
//! Rewrite mode (with a rewriter, as the frontend sets it): the conversion key also
//! asks the rewriter (`rewrite_client`) to turn the input into natural
//! Japanese; the rewrite comes first in the open list once it is in.

mod async_jobs;
mod commands;
mod handlers;
mod live_cache;
mod ranking;
mod segment_edit;
mod state;
#[cfg(test)]
mod tests;
// rittoku: Rittoku IME で足した項目は rittoku.rs（構造の整理 2.1）
mod rittoku;
#[allow(unused_imports)]
pub use rittoku::*;
// rittoku: 再変換
mod reconvert;
pub use reconvert::{MenuRequest, ReadingFrom, RECONVERT_MAX_CHARS, RECONVERT_MENU};
mod uncertain;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::char_forms::Form;
use crate::composing_text::ComposingText;
use crate::engine_client::EngineClient;
use crate::learning::Learning;
use crate::rewrite_client::RewriteClient;

pub use crate::char_forms::InputMode;
pub use ranking::order_candidates;
pub use state::LIVE_SETTLE;
pub use uncertain::SegmentCheck;

/// A keyboard or UI request to switch the active [`InputMode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeSwitch {
    To(InputMode),
    ToggleKana,
    CycleKana,
    ToggleAlnum,
}

use state::{
    BridgeConfig, CompositionState, ContextState, FormShown, Phase, UserDictSource, CONTEXT_WINDOW,
    PREDICTIONS,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    UpdatePreedit {
        text: String,
    },
    Commit {
        text: String,
    },
    EndComposition,
    ShowCandidates {
        list: Vec<String>,
        selected: usize,
    },
    HideCandidates,
    /// The preedit as segments, the focused one marked (segment editing).
    UpdateSegments {
        segments: Vec<String>,
        focus: usize,
    },
    /// The focused segment's candidates, the window placed at its UTF-16
    /// offset `at` in the preedit.
    ShowSegmentCandidates {
        list: Vec<String>,
        selected: usize,
        at: usize,
    },
    /// A line about the open list (a rewrite in progress or why it
    /// failed); empty clears it. Hiding the candidates clears it too.
    Status {
        text: String,
    },
    /// Predictions while typing, for a window beside the preedit with none
    /// selected (Tab opens them as candidates). Frontends add it
    /// (`EngineBridge::suggestions`).
    ShowSuggestions {
        list: Vec<String>,
    },
    /// 六徳 IME：先読みの続きの文（2〜3本）か次の語（3〜5個）。候補の窓の下に薄く出す。ほかの動き（字の出し直し・確定・窓を閉じる）で消える。
    /// `selected`：Tab で移った先（None：先読みは選んでいない）。空の `lines` は消す
    ShowLookahead {
        lines: crate::sakiyomi::Lookahead,
        selected: Option<usize>,
    },
    MarkUncertain {
        text: String,
        ranges: Vec<(usize, usize)>,
    },
}

impl Action {
    /// The action for a log: its kind and the length of its text or list,
    /// never the text.
    pub fn shape(&self) -> String {
        let n = |s: &str| s.chars().count();
        match self {
            Action::UpdatePreedit { text } => format!("UpdatePreedit({})", n(text)),
            Action::Commit { text } => format!("Commit({})", n(text)),
            Action::EndComposition => "EndComposition".into(),
            Action::ShowCandidates { list, selected } => {
                format!("ShowCandidates({}, selected {selected})", list.len())
            }
            Action::HideCandidates => "HideCandidates".into(),
            Action::UpdateSegments { segments, focus } => {
                format!("UpdateSegments({}, focus {focus})", segments.len())
            }
            Action::ShowSegmentCandidates { list, selected, at } => format!(
                "ShowSegmentCandidates({}, selected {selected}, at {at})",
                list.len()
            ),
            Action::Status { text } => format!("Status({})", n(text)),
            Action::ShowSuggestions { list } => format!("ShowSuggestions({})", list.len()),
            // 六徳 IME：先読みも数だけ
            Action::ShowLookahead { lines, selected } => {
                format!("ShowLookahead({}, selected {selected:?})", lines.0.len())
            }
            Action::MarkUncertain { ranges, .. } => format!("MarkUncertain({})", ranges.len()),
        }
    }

    /// [`Action::shape`] of each, for a log.
    pub fn shapes(actions: &[Action]) -> String {
        let shapes: Vec<String> = actions.iter().map(Action::shape).collect();
        format!("[{}]", shapes.join(", "))
    }
}

pub struct KeyOutcome {
    pub consumed: bool,
    pub actions: Vec<Action>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyKind {
    Char(char),
    Punctuation(String),
    Backspace,
    Enter,
    Escape,
    Space,
    Left,
    Right,
    /// Shift+← / Shift+→: resize the focused segment.
    ShiftLeft,
    ShiftRight,
    Up,
    Down,
    PageUp,
    PageDown,
    /// Delete / Home / End: edit or move the caret in the composition;
    /// Home / End pick the first / last candidate while converting.
    Delete,
    Home,
    End,
    /// Tab / Shift+Tab: open the candidates, then step through them.
    Tab,
    ShiftTab,
    /// Shift+Space: Space, but a full-width space when nothing is composed.
    ShiftSpace,
    /// Ctrl+Delete while converting: forget or hide the candidate selected.
    ForgetCandidate,
    /// rittoku: ［無変換］：打っている途中なら、見えているとおりに確定する（`handle_commit_shown`）
    CommitShown,
    /// F6–F10 (Ctrl+U / I / O / P / T): the composition as hiragana,
    /// katakana, half-width katakana, full / half-width alphanumerics.
    ConvertTo(Form),
    /// Switch the persistent input mode while preserving any uncommitted buffer.
    SwitchMode(ModeSwitch),
    Comma,
    Period,
    Exclaim,
    Question,
}

pub struct EngineBridge {
    composing: ComposingText,
    input_mode: InputMode,
    phase: Phase,
    comp: CompositionState,
    ctx: ContextState,
    cfg: BridgeConfig,
    req_counter: AtomicU64,
    /// Results older than this belong to a previous composition.
    result_floor: u64,
    /// The engine's round trip lately (ms, a moving average of its results';
    /// 0 before one): `settle_live` waits only for an engine that answers
    /// within the wait (a phone's may take longer a conversion).
    live_rtt_ms: f64,
    /// Conversion backend. `None` in hosts where the engine daemon failed
    /// to spawn — live conversion then degrades to a raw-hiragana preedit.
    client: Option<Box<dyn EngineClient>>,
    /// The rewriter; `None` when rewriting is off.
    rewriter: Option<Box<dyn RewriteClient>>,
    /// The reading lexicon (`[lexicon]`): off without a file.
    lexicon: Option<Arc<crate::lexicon::Lexicon>>,
    // rittoku: 手を止めたあとに見せた下線（確定のとき、直したかを数える。rittoku.rs）
    shown_marks: Option<rittoku::ShownMarks>,
    /// `None`: `[frontend] symbol_dictionary = false`.
    symbol_dict: Option<Arc<crate::symbol_dict::SymbolDict>>,
    /// The user dictionary.
    user_dict: UserDictSource,
    external_fixed: Option<Arc<crate::external_dict::ExternalDicts>>,
    /// Learned candidate choices; `None` when learning is off.
    // rittoku: 作品・アプリごとに分けた学習（learning/rittoku.rs の Learnings）
    learning: Option<crate::learning::Learnings>,
    /// Candidates hidden with Ctrl+Delete.
    hidden: Option<crate::hidden::Hidden>,
    pinned: Option<crate::pinned::Pinned>,
    saves_settings: bool,
    /// Prediction from the commits (`predict`).
    predictor: Option<std::cell::RefCell<crate::predict::Predictor>>,
    // rittoku: Rittoku IME で足した欄（0.3.1 で元の欄が comp・cfg へ分かれたので、手元の欄はここにまとめて置く）
    /// オリジナルIME：手が止まったら頼む、zenz の並べ直し
    reorder: Option<Reorder>,
    /// オリジナルIME：最後に送った並べ直しの頼みの番号（このブリッジの）
    reorder_sent: u64,
    /// Enter が待っても答えが来なかった（次に答えが来るまで、Enter は待たない）
    unanswered: bool,
    /// 六徳 IME：先読みの係（無ければ先読みなし）と、手が止まったら頼む先読み・最後に送った頼みの番号
    sakiyomi: Option<Box<dyn crate::sakiyomi::SakiyomiClient>>,
    saki: Option<Reorder>,
    saki_sent: u64,
    /// 六徳 IME：候補の窓の下に出ている先読みと、Tab で移った先
    saki_shown: Option<(Vec<String>, Option<usize>)>,
    /// 六徳 IME：先回りで頼んだ答えを出す時（手が止まって待つ間が過ぎた時）と、それまで持っておく答え
    saki_show_at: Option<Instant>,
    saki_ready: Option<Vec<String>>,
    /// オリジナルIME：`[frontend] english_punctuation`（既定は使わない。日本語入力のときは 、。）
    english_punctuation: bool,
    /// rittoku: 再変換の元の字と、確定した字と読みの組（reconvert.rs）
    reconv: reconvert::Reconv,
    analyses: std::cell::RefCell<
        HashMap<crate::engine_client::AnalyzeRequest, Vec<crate::engine_client::Word>>,
    >,
}

impl EngineBridge {
    pub fn new(client: Option<Box<dyn EngineClient>>) -> Self {
        Self::with_frontend(client, &crate::config::FrontendCfg::default())
    }

    pub fn with_frontend(
        client: Option<Box<dyn EngineClient>>,
        frontend: &crate::config::FrontendCfg,
    ) -> Self {
        let mut bridge = Self {
            composing: ComposingText::new(),
            input_mode: InputMode::Hiragana,
            phase: Phase::Empty,
            comp: CompositionState::default(),
            ctx: ContextState::default(),
            cfg: BridgeConfig::from_frontend(frontend),
            req_counter: AtomicU64::new(0),
            result_floor: 1,
            live_rtt_ms: 0.0,
            client,
            analyses: Default::default(),
            rewriter: None,
            lexicon: None,
            shown_marks: None,
            symbol_dict: frontend
                .symbol_dictionary
                .then(|| crate::symbol_dict::shared(frontend.symbol_dictionary_file.as_deref())),
            user_dict: UserDictSource::None,
            external_fixed: None,
            learning: None,
            hidden: None,
            pinned: None,
            saves_settings: false,
            predictor: None,
            reorder: None,
            reorder_sent: 0,
            unanswered: false,
            sakiyomi: None,
            saki: None,
            saki_sent: 0,
            saki_shown: None,
            saki_show_at: None,
            saki_ready: None,
            english_punctuation: frontend.english_punctuation,
            reconv: reconvert::Reconv::default(),
        };
        // rittoku: 作り直したら、消した直後の印も初めから
        crate::child_daemon::set_erased(false);
        if let Err(e) = crate::romaji_table::configure(&frontend.romaji_table) {
            crate::diagnostics::log(format!("romaji table: {e}"));
        }
        crate::segments::set_symbol_segments(frontend.symbol_segments);
        // kana input: letters are kana keys, none of them English
        let kana_keys = crate::romaji_table::active().is_some_and(|t| t.kana_keys);
        let mixed = frontend
            .mixed_model
            .as_deref()
            .filter(|dir| !dir.is_empty() && !kana_keys)
            .and_then(|dir| crate::mixed::shared(dir, frontend.name_dictionary_file.as_deref()));
        bridge.set_mixed(mixed, &frontend.symbols, crate::mixed::Casing::of(frontend));
        if crate::config::trial() {
            // 本物の IME で打つ試しの台本が、打ち始める前にこの行を探す（無ければ打たない）
            crate::diagnostics::log("trial: on（学習・隠した候補・予測は %TEMP%/rittoku-trial、エンジンへの頼みに trial）");
        }
        bridge.composing.set_auto_ascii(frontend.auto_ascii);
        // つずく read as つづく, by the mixed model's kana model
        bridge.composing.set_voicing(frontend.typo_correction);
        bridge
    }

    pub fn input_mode(&self) -> InputMode {
        self.input_mode
    }

    pub fn set_auto_ascii(&mut self, enabled: bool) {
        self.cfg.auto_ascii = enabled;
        self.composing.set_auto_ascii(enabled);
    }

    /// Switch the persistent input mode while preserving any uncommitted
    /// buffer, transforming its preedit into `mode` in-place so editing and
    /// conversion continue without dropping or prematurely committing text.
    pub fn set_input_mode(&mut self, mode: InputMode) -> Vec<Action> {
        if mode == self.input_mode {
            return Vec::new();
        }
        self.finish_list_now(true);
        let mut actions = Vec::new();
        if let Some(a) = self.cancel_translate() {
            actions.push(a);
        }
        self.input_mode = mode;
        match &self.phase {
            Phase::Empty => {
                self.composing.set_mode(mode);
            }
            Phase::Alphabet { buffer } => {
                let buf = buffer.clone();
                self.invalidate_engine_results();
                self.stop_rewrite();
                self.comp.clear();
                self.composing.set_raw_text(&buf, mode);
                self.phase = Phase::Composing {
                    candidates: Vec::new(),
                };
                let candidates = self.dispatch_live();
                let preedit = self.live_preedit();
                self.phase = Phase::Composing { candidates };
                actions.push(Action::UpdatePreedit { text: preedit });
            }
            Phase::Converting { .. } => {
                self.invalidate_engine_results();
                self.stop_rewrite();
                self.comp.clear();
                self.composing.set_mode(mode);
                self.phase = Phase::Composing {
                    candidates: Vec::new(),
                };
                let candidates = self.dispatch_live();
                let preedit = self.live_preedit();
                self.phase = Phase::Composing { candidates };
                actions.push(Action::HideCandidates);
                actions.push(Action::UpdatePreedit { text: preedit });
            }
            Phase::Composing { .. } => {
                self.invalidate_engine_results();
                self.stop_rewrite();
                self.comp.clear();
                self.composing.set_mode(mode);
                self.phase = Phase::Composing {
                    candidates: Vec::new(),
                };
                let candidates = self.dispatch_live();
                let preedit = self.live_preedit();
                self.phase = Phase::Composing { candidates };
                actions.push(Action::UpdatePreedit { text: preedit });
            }
        }
        actions
    }

    /// Mixed Japanese / English input with `model` (`None`: off);
    /// `symbols` is `[frontend.symbols]`, `casing` what the English is
    /// cased.
    fn set_mixed(
        &mut self,
        model: Option<Arc<crate::mixed::MixedModel>>,
        symbols: &std::collections::BTreeMap<String, String>,
        casing: crate::mixed::Casing,
    ) {
        self.cfg.mixed_symbols = if model.is_some() {
            crate::config::SYMBOL_CHARS
                .iter()
                .filter_map(|(name, c)| symbols.get(*name).map(|s| (s.clone(), *c)))
                .collect()
        } else {
            HashMap::new()
        };
        self.composing.set_mixed(model, symbols, casing);
        self.composing.set_before(&self.ctx.context);
    }

    fn next_req_id(&self) -> u64 {
        self.req_counter.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Rewrite with `rewriter` in rewrite mode (`None`: off, and the mode
    /// with it).
    /// 六徳 IME：先読みの係がいるか
    pub fn has_sakiyomi(&self) -> bool {
        self.sakiyomi.is_some()
    }

    pub fn set_rewriter(&mut self, rewriter: Option<Box<dyn RewriteClient>>) {
        self.stop_rewrite();
        self.rewriter = rewriter;
        self.cfg.rewrite_mode &= self.rewriter.is_some();
    }

    /// A rewriter whose backend is still up.
    pub fn has_rewriter(&self) -> bool {
        self.rewriter.as_ref().is_some_and(|r| r.is_alive())
    }

    pub fn rewrite_mode(&self) -> bool {
        self.cfg.rewrite_mode
    }

    /// Turn rewrite mode on or off (on only with a rewriter). Turned on
    /// with a conversion open, it asks for that conversion's rewrite. A
    /// rewrite already asked for still lands.
    pub fn set_rewrite_mode(&mut self, on: bool) -> Vec<Action> {
        self.cfg.rewrite_mode = on && self.rewriter.is_some();
        if !self.cfg.rewrite_mode || !self.window_open() {
            return Vec::new();
        }
        let Phase::Converting {
            candidates,
            seg: None,
            ..
        } = &self.phase
        else {
            return Vec::new();
        };
        let Some(source) = candidates.first().cloned() else {
            return Vec::new();
        };
        let reading = self.composing.hiragana().to_string();
        self.start_rewrite(&reading, &source).into_iter().collect()
    }

    /// The frontend's candidate window: `page_size` candidates per page,
    /// labelled with digits that pick them when `digit_select`.
    pub fn page_size(&self) -> usize {
        self.cfg.page_size
    }

    pub fn set_candidate_paging(&mut self, page_size: usize, digit_select: bool) {
        self.cfg.page_size = page_size.max(1);
        self.cfg.digit_select = digit_select;
    }

    /// Whether typing shows the conversion in the preedit; `false` keeps
    /// the kana there for a frontend that lists [`Self::suggestions`].
    pub fn set_live_conversion(&mut self, live: bool) {
        self.cfg.live_conversion = live;
    }

    /// The conversions of what is typed, for a suggestion window beside a
    /// kana preedit: the typing phase's candidates when they are for the
    /// whole reading. Empty otherwise, and with live conversion on: no
    /// window comes up while typing, the predictions open with Tab only.
    pub fn suggestions(&self) -> Vec<String> {
        if self.input_mode != InputMode::Hiragana || self.composing.is_ascii_mode() {
            return Vec::new();
        }
        match &self.phase {
            Phase::Composing { candidates }
                if !self.cfg.live_conversion
                    && !candidates.is_empty()
                    && self.composing.cursor_at_end()
                    && self.comp.list_reading == self.composing.live_reading()
                    // the reading typed so far is the one converted (not
                    // げんだいぶんめいお and a pending k, read
                    // げんだいぶんめいOK: one clicked opened that list and
                    // took its candidate at the same place)
                    && !self.composing.reads_otherwise_when_done() =>
            {
                candidates.clone()
            }
            _ => Vec::new(),
        }
    }

    /// Whether a conversion is on screen (the candidate window or an F6–F10
    /// form), as opposed to typing.
    pub fn is_converting(&self) -> bool {
        matches!(self.phase, Phase::Converting { .. })
    }

    /// The pending romaji the next letter typed is read after, while typing
    /// (`ComposingText::romaji_context`); None while converting.
    pub fn romaji_context(&self) -> Option<&str> {
        if self.is_converting() {
            return None;
        }
        self.composing.romaji_context()
    }

    /// The caret as a char offset into the preedit while typing with the
    /// caret moved off the end (the preedit is then plain kana); `None` for
    /// the end.
    pub fn caret(&self) -> Option<usize> {
        match self.phase {
            Phase::Composing { .. } if !self.composing.cursor_at_end() => {
                Some(self.composing.caret())
            }
            _ => None,
        }
    }

    /// The reading being converted: the focused segment's while editing
    /// segments, else the whole composition's; `None` while typing.
    pub fn shown_reading(&self) -> Option<String> {
        match &self.phase {
            Phase::Converting { seg: Some(s), .. } => Some(s.reading_of(s.focus)),
            Phase::Converting { .. } => Some(self.composing.full_reading()),
            _ => None,
        }
    }

    /// The F6–F10 form on screen, if one is.
    pub fn shown_form(&self) -> Option<Form> {
        self.form_shown().map(|f| f.form)
    }

    /// The F6–F10 conversion Converting shows, if that is what it shows.
    fn form_shown(&self) -> Option<&FormShown> {
        let f = self.comp.form.as_ref()?;
        match &self.phase {
            Phase::Converting {
                candidates,
                seg: None,
                ..
            } if candidates.len() == 1 && candidates[0] == f.text => Some(f),
            _ => None,
        }
    }

    /// Rerank candidates by (and record choices into) `learning`.
    pub fn set_learning(&mut self, learning: Option<Learning>) {
        self.learning = learning.map(Into::into);
    }

    /// Leave the candidates hidden with Ctrl+Delete out of the lists.
    pub fn set_hidden(&mut self, hidden: Option<crate::hidden::Hidden>) {
        self.hidden = hidden;
    }

    pub fn set_pinned(&mut self, pinned: Option<crate::pinned::Pinned>) {
        self.pinned = pinned;
    }

    /// rittoku: 覚えた候補の行（候補の窓の「学」の印と、Ctrl+Delete の案内。D0221）
    pub fn learned_indices(&self) -> Vec<usize> {
        let (Some(learning), Some(reading)) = (self.learning.as_ref(), self.list_reading_shown()) else {
            return Vec::new();
        };
        if self.comp.prediction.is_some() {
            return Vec::new();
        }
        match &self.phase {
            Phase::Converting { seg: Some(s), .. } => learning.learned_among(&reading, &s.segs[s.focus].cands),
            Phase::Converting { candidates, .. } => learning.learned_among(&reading, candidates),
            _ => Vec::new(),
        }
    }

    pub fn pinned_indices(&self) -> Vec<usize> {
        let (Some(pinned), Some(reading)) = (self.pinned.as_ref(), self.list_reading_shown())
        else {
            return Vec::new();
        };
        if self.comp.prediction.is_some() {
            return Vec::new();
        }
        let Some(first) = pinned.first_of(&reading) else {
            return Vec::new();
        };
        let list = match &self.phase {
            Phase::Converting { seg: Some(s), .. } => &s.segs[s.focus].cands,
            Phase::Converting { candidates, .. } => candidates,
            _ => return Vec::new(),
        };
        list.iter().position(|c| c == first).into_iter().collect()
    }

    pub fn is_active(&self) -> bool {
        !matches!(self.phase, Phase::Empty)
    }

    pub(super) fn analysis(
        &self,
        text: &str,
        reading: &str,
    ) -> Option<Vec<crate::engine_client::Word>> {
        let request = crate::engine_client::AnalyzeRequest {
            text: text.to_string(),
            context: self.ctx.context.clone(),
            reading: (!reading.is_empty()).then(|| reading.to_string()),
            reconvert: false,
        };
        if let Some(words) = self.analyses.borrow().get(&request) {
            return Some(words.clone());
        }
        let words = self
            .client
            .as_ref()?
            .analyze(std::slice::from_ref(&request), state::ANALYSIS_WAIT)?
            .pop()?;
        let mut cache = self.analyses.borrow_mut();
        if cache.len() >= 64 {
            cache.clear();
        }
        cache.insert(request, words.clone());
        Some(words)
    }

    pub(super) fn aligned(&self, reading: &str, text: &str) -> Option<crate::alignment::Aligned> {
        let given = self
            .comp
            .kept
            .as_ref()
            .filter(|(r, t, _)| r == reading && t == text)
            .map(|(_, _, s)| s.clone())
            .or_else(|| {
                (self.comp.list_reading == reading)
                    .then(|| self.comp.list_starts.get(text).cloned())
                    .flatten()
            });
        let words = self.analysis(text, reading);
        crate::alignment::align(
            reading,
            text,
            given.as_deref(),
            words.as_deref(),
            self.lexicon.as_deref(),
        )
    }

    pub fn has_client(&self) -> bool {
        self.client.as_ref().is_some_and(|c| c.is_alive())
    }

    pub fn has_translator(&self) -> bool {
        self.client
            .as_ref()
            .is_some_and(|c| c.is_alive() && c.has_translator())
    }

    pub fn reset_preserving_client(&mut self, frontend: &crate::config::FrontendCfg) {
        let counter = self.req_counter.load(Ordering::Relaxed);
        let client = self.client.take();
        let rewriter = self.rewriter.take();
        let rewrite_mode = self.cfg.rewrite_mode;
        let input_mode = self.input_mode;
        let (page_size, digit_select, live) = (
            self.cfg.page_size,
            self.cfg.digit_select,
            self.cfg.live_conversion,
        );
        // rittoku: 確定した字と読みの組は設定を読み直しても残す（再変換の読み）
        let pairs = std::mem::take(&mut self.reconv.pairs);
        *self = Self::with_frontend(client, frontend);
        self.reconv.pairs = pairs;
        self.input_mode = input_mode;
        self.composing.set_mode(input_mode);
        self.req_counter.store(counter, Ordering::Relaxed);
        self.invalidate_engine_results();
        self.set_candidate_paging(page_size, digit_select);
        self.rewriter = rewriter;
        self.cfg.rewrite_mode = rewrite_mode && self.rewriter.is_some();
        if frontend.live_conversion.is_none() {
            self.cfg.live_conversion = live;
        }
    }

    /// Score the engine's candidates by the reading lexicon as `[lexicon]`
    /// says (off without a file, or when it does not open).
    pub fn set_lexicon(&mut self, cfg: &crate::config::LexiconCfg) {
        self.lexicon = cfg
            .file
            .as_deref()
            .filter(|p| !p.is_empty())
            .and_then(crate::lexicon::shared);
        self.composing.set_lexicon(self.lexicon.clone());
    }

    /// The user dictionary in effect: the file's, read again when it
    /// changed, or the one given.
    fn user_dict(&self) -> Option<Arc<crate::user_dict::UserDict>> {
        match &self.user_dict {
            UserDictSource::None => None,
            UserDictSource::Fixed(d) => Some(d.clone()),
            UserDictSource::File => crate::user_dict::shared(),
        }
    }

    fn external_dict(&self) -> Option<Arc<crate::external_dict::ExternalDicts>> {
        if self.ctx.private_field {
            return None;
        }
        self.external_fixed
            .clone()
            .or_else(|| crate::external_dict::shared(&self.cfg.external))
    }

    fn is_external_word(&self, reading: &str, text: &str) -> bool {
        self.comp
            .external_shown
            .contains(&(reading.to_string(), text.to_string()))
            || self.external_dict().is_some_and(|d| d.has(reading, text))
    }

    fn list_reading_shown(&self) -> Option<String> {
        match &self.phase {
            Phase::Converting { seg: Some(s), .. } => Some(s.reading_of(s.focus)),
            Phase::Converting { .. } if !self.comp.list_reading.is_empty() => {
                Some(self.comp.list_reading.clone())
            }
            Phase::Converting { .. } => Some(self.composing.full_reading()),
            _ => None,
        }
    }

    pub fn set_external_dict(&mut self, dict: Option<crate::external_dict::ExternalDicts>) {
        self.external_fixed = dict.map(Arc::new);
    }

    /// Use the user dictionary file of the config directory
    /// (`user_dict::shared`).
    pub fn use_user_dictionary_file(&mut self) {
        self.user_dict = UserDictSource::File;
    }

    /// Use `dict` as the user dictionary (`None`: none).
    pub fn set_user_dict(&mut self, dict: Option<crate::user_dict::UserDict>) {
        self.user_dict = match dict {
            Some(d) => UserDictSource::Fixed(Arc::new(d)),
            None => UserDictSource::None,
        };
    }

    /// Drop the composition without committing it (the host reset the
    /// input context), keeping the client and the learning. The caret may
    /// have moved, so the left context goes too.
    pub fn discard(&mut self) -> Vec<Action> {
        self.invalidate_engine_results();
        let was_active = self.is_active();
        self.phase = Phase::Empty;
        self.composing.reset();
        self.clear_composition();
        self.forget_context();
        self.end_erase();
        // rittoku: アプリが終わらせた・捨てた再変換は、見えていた字がアプリに残る
        self.reconv.original = None;
        self.reconv.marks = None;
        self.reconv.menu = None;
        self.reconv.request = None;
        if was_active {
            vec![Action::HideCandidates, Action::EndComposition]
        } else {
            Vec::new()
        }
    }

    /// Drop the composition without committing it (Escape on the kana, or
    /// the app ended the composition), keeping the context.
    pub fn cancel(&mut self) -> Vec<Action> {
        if !self.is_active() {
            return Vec::new();
        }
        let converting = self.is_converting();
        self.invalidate_engine_results();
        self.composing.reset();
        self.phase = Phase::Empty;
        self.clear_composition();
        let mut actions = Vec::new();
        if converting {
            actions.push(Action::HideCandidates);
        }
        actions.push(Action::EndComposition);
        actions
    }

    /// Drop the left context: the text before the caret is no longer what
    /// this IME committed (a key went to the app, focus moved, the IME was
    /// toggled). An empty context is what the model sees at the start of a
    /// document; a stale one is text from elsewhere.
    pub fn forget_context(&mut self) {
        self.ctx.at_word_start = None;
        self.ctx.passing = false;
        self.ctx.raw_context.clear();
        self.ctx.brackets.clear();
        self.ctx.context.clear();
        self.composing.set_before(&self.ctx.context);
        // rittoku: 欄が替わったかもしれないので、縦書きの見分けも測り直す
        self.ctx.vertical = None;
        self.ctx.told_vertical = None;
        // rittoku: 続けて打った確定のつながりはここで切れる。消した字を追うのは、Backspace を通したときだけ続ける
        self.ctx.last_notice = None;
        self.ctx.committed = self.ctx.committed_after.take();
    }

    /// rittoku: 打っている欄が縦書きか（None：まだ分からない）。フロントエンドが、変換中の字の画面の形で見分けて渡す
    pub fn vertical_hint(&self) -> Option<bool> {
        self.ctx.vertical
    }

    /// rittoku: 変換中に見せている字の数（書く向きの見立てで、1字のうちは決めないために使う）
    pub fn shown_chars(&self) -> usize {
        self.live_preedit().chars().count()
    }

    pub fn set_vertical_hint(&mut self, vertical: Option<bool>) {
        self.ctx.vertical = vertical;
    }

    /// rittoku: 括弧の対で自分が送る矢印（確定のあとの1字戻る・閉じ括弧の外へ出る）の、書く向き。`app`：アプリの答え、`shape`：打っている欄の形。
    /// 縦書きの原稿エディターはアプリの答えが横書きなので、横書きの答えは最後に使う（作者の知らせ）。
    /// エンジンの知らせは前に出ている原稿の向きで、打っている欄（チャットの入力欄など）の向きとは限らないので、形のほうを先に使う
    pub fn arrow_vertical(&self, app: Option<bool>, shape: Option<bool>) -> Option<bool> {
        if app == Some(true) { app } else { shape.or(self.ctx.last_told_vertical).or(app) }
    }

    /// rittoku: 閉じ括弧の外へ出る矢印の向き。`caret`：カーソルの形。Chromium の縦書きのふつうの欄は、カーソルの形を幅0で返すので
    /// 形では決まらない（横書きは行の高さで決まる）。決まらないときは、すぐ前の括弧の対で字の形が縦だったかを先に見る。
    /// 横だった覚えは、欄を移ると古くなるので使わない
    pub fn step_out_vertical(&self, app: Option<bool>, caret: Option<bool>) -> Option<bool> {
        self.arrow_vertical(app, caret.or(self.ctx.pair_vertical.then_some(true)))
    }

    /// rittoku: 括弧の対を足したときに、字の形で見た向きを覚える（測れなかったときは前のまま）
    pub fn note_pair_shape(&mut self, shape: Option<bool>) {
        if let Some(vertical) = shape {
            self.ctx.pair_vertical = vertical;
        }
    }

    /// rittoku: 記号の隣の漢数字を数字にするか（設定が入で、縦書きと分かっていない欄。分からないときは横として入。
    ///）
    pub(super) fn symbol_digits(&self) -> bool {
        self.cfg.symbol_digits && self.ctx.told_vertical.or(self.ctx.vertical) != Some(true)
    }

    /// The text before the caret as the app holds it, read as a composition
    /// starts: it replaces the context kept from this IME's own commits.
    /// `None` or empty (an app that does not expose its text, or the start
    /// of a document) keeps that one. Line breaks and embedded objects are
    /// dropped; the model reads running text.
    pub fn set_app_context(&mut self, text: Option<&str>) {
        if self.ctx.private_field {
            self.forget_context();
            return;
        }
        self.set_brackets(text);
        self.check_erase_place(text);
        let Some(text) = text else {
            self.ctx.at_word_start = None;
            // rittoku: アプリが字を見せないときは、自分の確定した字で見る（キーがアプリへ行っていれば空）
            let before = self.ctx.raw_context.clone();
            self.settle_run(&before);
            return;
        };
        self.ctx.at_word_start = Some(text.chars().last().is_none_or(char::is_whitespace));
        // rittoku: 続いた確定は、ここまで残っている分をエンジンに知らせる。改行や空白のあとは、次の確定とつながない
        let shown = text.trim_end_matches(|c: char| c.is_whitespace() || c.is_control() || c == '\u{FFFC}');
        if !text.is_empty() {
            self.settle_run(shown);
            if shown.len() < text.len() {
                self.ctx.run.clear();
            }
        }
        let text: String = text
            .chars()
            .filter(|&c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{FFFC}'))
            .collect();
        if text.is_empty() {
            return;
        }
        self.ctx.raw_context.clear();
        self.append_context(&text);
    }

    /// The field typed into is private (`private_field`), or no longer is.
    /// The frontend tells it as a composition starts.
    pub fn set_private_field(&mut self, private: bool) {
        self.ctx.private_field = private;
        if private {
            self.ctx.run.clear();
            self.forget_context();
            self.end_erase();
        }
    }

    #[cfg(test)]
    pub(crate) fn context(&self) -> &str {
        &self.ctx.context
    }

    fn append_context(&mut self, text: &str) {
        if text.is_empty() || self.ctx.private_field {
            return;
        }
        self.ctx.raw_context.push_str(text);
        self.ctx.brackets.push_str(text);
        let n = self.ctx.raw_context.chars().count();
        if n > CONTEXT_WINDOW {
            let skip = n - CONTEXT_WINDOW;
            self.ctx.raw_context = self.ctx.raw_context.chars().skip(skip).collect();
        }
        self.ctx.context = crate::privacy::after_last_hit(&self.ctx.raw_context).to_string();
        self.composing.set_before(&self.ctx.context);
    }

    pub fn would_consume(&self, kind: &KeyKind) -> bool {
        // rittoku: 変換キーのメニューのあいだは、どのキーも受ける（`reconversion_menu_key`）
        if self.is_reconversion_menu() {
            return true;
        }
        match kind {
            // a command's name goes to the app
            KeyKind::Char(_) if self.ctx.passing && !self.is_active() => false,
            KeyKind::Char(c) => {
                c.is_ascii_graphic()
                    || ('ぁ'..='ゖ').contains(c)
                    || crate::romaji_table::active().is_some_and(|t| t.uses(*c))
            }
            KeyKind::SwitchMode(_) => true,
            KeyKind::Comma
            | KeyKind::Period
            | KeyKind::Exclaim
            | KeyKind::Question
            | KeyKind::Punctuation(_) => true,
            // rittoku: 何も打っていないときは、全角の空白を打つ側の Space だけを取る（full_width_space。元は消した）
            // コマンドの名前を素通ししている間（passing）は半角のままアプリへ（handle_space と同じ見分け）
            KeyKind::Space => self.is_active() || (self.cfg.full_width_space && !self.ctx.passing),
            KeyKind::ShiftSpace => self.is_active() || !self.cfg.full_width_space,
            KeyKind::Backspace
            | KeyKind::Enter
            | KeyKind::CommitShown
            | KeyKind::Escape
            | KeyKind::Delete
            | KeyKind::Home
            | KeyKind::End
            | KeyKind::Tab
            | KeyKind::ShiftTab
            | KeyKind::ConvertTo(_)
            | KeyKind::Left
            | KeyKind::Right
            | KeyKind::ShiftLeft
            | KeyKind::ShiftRight
            | KeyKind::Up
            | KeyKind::Down
            | KeyKind::PageUp
            | KeyKind::PageDown => self.is_active(),
            KeyKind::ForgetCandidate => self.is_converting(),
        }
    }

    /// Predictions for what is typed: commits whose reading starts with it
    /// (`predict`), up to `PREDICTIONS`.
    pub fn predictions(&self) -> Vec<crate::predict::Prediction> {
        if !matches!(self.phase, Phase::Composing { .. })
            || !self.composing.cursor_at_end()
            || self.ctx.private_field
        {
            return Vec::new();
        }
        let reading = self.composing.live_reading();
        let mut out = self.predictor.as_ref().map_or_else(Vec::new, |p| {
            p.borrow_mut()
                .complete(&reading, &self.ctx.last_commit, PREDICTIONS)
        });
        if let Some(d) = self.external_dict() {
            for (reading, surface) in d.completions(&reading, PREDICTIONS) {
                if out.len() >= PREDICTIONS {
                    break;
                }
                if !out.iter().any(|p| p.surface == surface) {
                    out.push(crate::predict::Prediction { reading, surface });
                }
            }
        }
        out
    }

    /// Predict from the commits of the config directory when `[frontend]
    /// prediction` is on.
    pub fn open_predictor(&mut self, frontend: &crate::config::FrontendCfg) {
        self.set_predictor(if frontend.prediction {
            crate::predict::Predictor::open()
        } else {
            None
        });
    }

    /// How long until `tick` has something to do, if anything waits: the
    /// list the preview went without (at once: the frontend's timer runs it
    /// once no key waits), or the deferred preedit, shown anyway at its
    /// deadline. The frontend sets a timer.
    pub fn deferred_for(&self) -> Option<Duration> {
        if self.comp.unfinished.is_some() {
            return Some(Duration::ZERO);
        }
        // rittoku: 並べ直し・先読みの時計と、元の端を見せる時計・迷う区切りの下線の時計の早いほう
        let now = Instant::now();
        let r = self.reorder.as_ref().map(|r| r.until);
        let s = self.saki.as_ref().map(|s| s.until);
        let show = self.saki_show_at.filter(|_| self.saki_ready.is_some());
        let mine = r
            .into_iter()
            .chain(s)
            .chain(show)
            .min()
            .map(|t| t.saturating_duration_since(now));
        [mine, self.end_reveal_for(), self.uncertain_for(), self.translate_ahead_for()]
            .into_iter()
            .flatten()
            .min()
    }

    /// Predict from `predictor` (`None`: no prediction).
    pub fn set_predictor(&mut self, predictor: Option<crate::predict::Predictor>) {
        self.predictor = predictor.map(std::cell::RefCell::new);
    }
}
