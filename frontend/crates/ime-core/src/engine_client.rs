//! Conversion-backend abstraction.
//!
//! `EngineBridge` talks to the engine only through `EngineClient`, so no
//! frontend links `setsuna-engine` directly. The production implementations
//! are `child_daemon::ChildDaemonClient` (a child `setsuna-engine daemon`
//! process) and, on Windows, `child_daemon::PipeEngineClient` (the login's
//! shared `setsuna-engine serve`); tests use an in-memory mock.

/// Called from a backend thread when a conversion result is ready, with the
/// request id. The frontend wakes its UI thread with it (a posted window
/// message, an event-loop wakeup), which then calls
/// `EngineBridge::apply_async_result`.
pub type Notify = Box<dyn Fn(u64) + Send + 'static>;

/// A completed conversion delivered by the backend.
#[derive(Debug, Clone, Default)]
pub struct EngineResult {
    /// Request id this result answers (monotonic, assigned at dispatch).
    pub req_id: u64,
    /// The reading (full hiragana) the candidates were produced for. Lets
    /// the bridge check the result is still a prefix of what the user has
    /// typed before applying it.
    pub reading: String,
    /// The left context the candidates were produced after, as the engine
    /// read it (NFKC); empty when not known.
    pub context: String,
    /// Ranked candidate surfaces, best-first.
    pub candidates: Vec<String>,
    /// Per candidate, for each char the index of the reading char it was
    /// emitted at (the engine's CTC alignment); empty when not given.
    pub reading_pos: Vec<Vec<u32>>,
    /// Per candidate, the engine's log-probability score; empty when not
    /// given.
    pub scores: Vec<f32>,
    /// オリジナルIME：候補ごとに、エンジンが位置を決めたか（漢数字の形・旧字・作品の語など）。決めた候補は
    /// `order_engine_result` が落とさず動かさない。空なら印なし（前のエンジン）
    pub pinned: Vec<bool>,
    /// Rittoku IME：エンジンの学習の鍵（作品・アプリ。ファイルの名前に使える形）。フロントエンドは自分の学習をこの鍵で分ける（`Learnings`）。無ければ前のエンジン
    pub learn_key: Option<String>,
    /// Rittoku IME：エンジンが、いまの作品・アプリで `reading` に覚えている書き方（候補の窓の「学」の印）
    pub learned: Vec<String>,
    /// Rittoku IME：前の文に合わない同音語の候補（感じ／漢字 など）。学習で1番目へ上げない（`Learnings::rerank`）
    pub unfit: Vec<String>,
    /// Rittoku IME：打っている原稿が縦書きか（統合の小説エディターなどの知らせ。知らせが無い・古い・ほかのアプリなら None）
    pub vertical: Option<bool>,
    /// The engine's reading corrector's reading, when it changed `reading`:
    /// `candidates` holds both readings' (their `reading_pos` still on
    /// `reading`), so a kana spelling of it is a candidate, not a slip.
    pub corrected_reading: Option<String>,
    /// Time the engine spent on the conversion, when it reports it.
    pub engine_ms: Option<f64>,
    /// From dispatch to the result arriving, queueing included.
    pub round_trip_ms: f64,
}

/// A word of the engine's analysis of a text (`--analyzer`).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct Word {
    pub surface: String,
    /// The surface's chars `[start, end)` in the text.
    pub start: usize,
    pub end: usize,
    /// Hiragana; none for a word the analyzer's dictionary does not hold.
    #[serde(default)]
    pub reading: Option<String>,
    /// The part of speech and its subdivision (名詞 / 普通名詞, 動詞 /
    /// 非自立可能).
    #[serde(default)]
    pub pos: String,
    #[serde(default)]
    pub pos2: String,
    /// Other readings and how much more the analysis costs with each.
    #[serde(default)]
    pub alts: Vec<(String, i32)>,
    /// The analysis's cost from the text's start through this word.
    #[serde(default)]
    pub cost: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, serde::Serialize)]
pub struct AnalyzeRequest {
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub context: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
    /// rittoku: 再変換の読みを頼む。エンジンは、覚えた確定・ルビ・登録した語・作品辞書から読みを引けたら、字を丸ごと1語にして返す
    /// （引けなければふつうの解析。この欄を知らないエンジンも、ふつうの解析を返す）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reconvert: bool,
}

impl AnalyzeRequest {
    pub fn of(text: &str) -> Self {
        Self {
            text: text.to_string(),
            ..Self::default()
        }
    }
}

/// Backend the `EngineBridge` dispatches conversions to.
///
/// All methods take `&self`: the production client owns background threads
/// and uses interior mutability, so a shared `&` is enough for the UI
/// thread to drive it.
pub trait EngineClient {
    /// Queue a conversion. Only the latest queued request matters — a burst
    /// of keystrokes collapses to one backend run. Cheap and non-blocking;
    /// the result arrives later via `take_latest` (signalled by the
    /// backend's [`Notify`]).
    fn dispatch(&self, req_id: u64, context: &str, reading: &str);

    /// Queue a request for more candidates of a conversion already made
    /// (`continue_beam` = n > 0: the engine's beam widened n steps). A
    /// backend without it converts as usual, which brings no new
    /// candidates.
    fn dispatch_more(&self, req_id: u64, context: &str, reading: &str, continue_beam: u32) {
        let _ = continue_beam;
        self.dispatch(req_id, context, reading);
    }

    /// Take the most recent completed result, if any. Single-slot: older
    /// results are overwritten before they are taken.
    fn take_latest(&self) -> Option<EngineResult>;

    /// Wait until a result is in for `take_latest`, at most `timeout`; false
    /// when none came. A backend that cannot wait says false at once.
    fn wait_latest(&self, timeout: std::time::Duration) -> bool {
        let _ = timeout;
        false
    }

    /// Whether the backend has finished loading and is serving requests.
    /// Dispatches before this is true are still accepted (buffered).
    fn is_ready(&self) -> bool;

    /// False once the backend has gone (its process exited or was killed):
    /// nothing dispatched is answered any more, and the frontend starts a
    /// new one on its next activation.
    fn is_alive(&self) -> bool {
        true
    }

    /// The engine's analysis of each of `texts`, waiting at most `timeout`
    /// (it goes before any queued conversion). `None` when the engine has
    /// no analyzer, is not ready, or does not answer in time.
    fn analyze(
        &self,
        texts: &[AnalyzeRequest],
        timeout: std::time::Duration,
    ) -> Option<Vec<Vec<Word>>> {
        let _ = (texts, timeout);
        None
    }

    fn translate(&self, text: &str, timeout: std::time::Duration) -> Option<String> {
        let _ = (text, timeout);
        None
    }

    fn pretranslate(&self, text: &str) {
        let _ = text;
    }

    /// Whether the backend was started with a translator (`--translator`).
    fn has_translator(&self) -> bool {
        false
    }

    /// Queue a non-blocking translation whose result arrives via
    /// [`Self::take_translation`] after [`Notify`]. Returns `false` when the
    /// backend does not support async translation or has no translator.
    fn start_translate(&self, req_id: u64, text: &str) -> bool {
        let _ = (req_id, text);
        false
    }

    /// Take the latest completed async translation: `(req_id, Some(text))` on
    /// success, `(req_id, None)` on error or empty answer.
    fn take_translation(&self) -> Option<(u64, Option<String>)> {
        None
    }

    /// 六徳 IME：確定した字と読みを、エンジンへ知らせる（答えは待たない。アプリ連動の口の段2：エンジンが、作者の許した口のアプリへ
    /// だけ渡す。・5.3）。知らせを受けない backend では何もしない
    fn notify(&self, notice: &AppNotice) {
        let _ = notice;
    }
}

/// rittoku: アプリ連動の口へ送る知らせ（commit・retract。案 5.3）
#[derive(Debug, Clone, PartialEq)]
pub enum AppNotice {
    Commit {
        text: String,
        /// 変換を通らない確定は空
        reading: String,
        /// 文節ごとの字と読み（変換を通らない確定・つないだ字や読みが合わないときは空）
        segments: Vec<NoticeSegment>,
        id: u64,
        /// すぐ前に続けて打った確定の番号
        follows: Option<u64>,
    },
    /// 確定した字を、すぐあとの Backspace で消した。`left` は残った字
    Retract { id: u64, left: String },
    /// アプリへ通したキーで、カーソルの前の字が消えた数（`None`：カーソルが動いた・まとめて消えたなどで、もう分からない）。
    /// 字を見せないアプリで、エンジンが文脈の代わりに覚えた字から引くためだけの物。連携アプリへは渡らない
    Erased { chars: Option<usize> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoticeSegment {
    pub surface: String,
    pub reading: String,
    /// first（第一候補）・candidate（候補から）・prediction（予測から）・kana（変換しない）
    pub picked: &'static str,
}

impl AppNotice {
    /// エンジンへ渡す形。`app` は前面のアプリの exe の名前
    pub fn to_json(&self, app: &str) -> serde_json::Value {
        match self {
            AppNotice::Commit { text, reading, segments, id, follows } => {
                let mut c = serde_json::json!({"text": text, "reading": reading, "app": app, "private": false, "id": id});
                if !segments.is_empty() {
                    c["segments"] = segments.iter().map(|s| serde_json::json!({"surface": s.surface, "reading": s.reading, "picked": s.picked})).collect();
                }
                if let Some(f) = follows {
                    c["follows"] = (*f).into();
                }
                serde_json::json!({ "commit": c })
            }
            AppNotice::Retract { id, left } => serde_json::json!({"retract": {"id": id, "left": left, "app": app, "private": false}}),
            AppNotice::Erased { chars: Some(n) } => serde_json::json!({"erased": {"chars": n, "app": app}}),
            AppNotice::Erased { chars: None } => serde_json::json!({"erased": {"all": true, "app": app}}),
        }
    }
}
