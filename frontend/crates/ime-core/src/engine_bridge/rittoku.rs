// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;
use super::state::consumed;

/// オリジナルIME：手が止まってから、zenz の並べ直しを頼むまで
pub(crate) const REORDER_IDLE_MS: u64 = 300;

/// オリジナルIME：並べ直しを頼む読みと、頼む時
pub(crate) struct Reorder {
    pub(crate) reading: String,
    pub(crate) until: Instant,
}

/// オリジナルIME：エンジンが位置を決めた候補（`pins`：位置と字）を、仕上げ（`finish_list`）のあとでその位置へ戻す。
/// 仕上げが落とした候補（数字の読みの漢数字の形など）も戻す
pub(crate) fn repin(mut list: Vec<String>, pins: &[(usize, String)]) -> Vec<String> {
    for (at, c) in pins {
        list.retain(|x| x != c);
        let at = (*at).min(list.len());
        list.insert(at, c.clone());
    }
    list
}

impl EngineBridge {
    /// 六徳 IME：先読みの係を置く（None で先読みなし）
    pub fn set_sakiyomi(&mut self, client: Option<Box<dyn crate::sakiyomi::SakiyomiClient>>) {
        // 置いただけでは係を起こさない（作者の選び B：そのアプリで初めて打ったときに起こす）
        self.sakiyomi = client;
        self.forget_saki();
    }

    /// 六徳 IME：先回りで頼むまでの間（エンジンの答えから。待つ間がこれより短ければ待つ間）
    pub(crate) const SAKI_AHEAD: Duration = Duration::from_millis(300);

    /// 六徳 IME：エンジンの答えのあと、係の待つ間だけ手が止まったら先読みを頼むよう、時を置く（係が切なら置かない）
    /// 先回り：頼むのは待つ間を待たずに 0.3秒で、出すのは待つ間が過ぎてから
    pub(crate) fn schedule_saki(&mut self, reading: &str) {
        let now = Instant::now();
        let wait = self.sakiyomi.as_ref().and_then(|c| c.wait());
        // 先読みが入っていれば、係を起こしておく（起きていれば何もしない。起こすと温めも頼む）
        if let (Some(c), Some(_)) = (self.sakiyomi.as_ref(), wait) {
            c.wake();
        }
        self.saki = wait.map(|w| Reorder { reading: reading.to_string(), until: now + w.min(Self::SAKI_AHEAD) });
        self.saki_show_at = wait.map(|w| now + w);
        self.saki_ready = None;
    }

    /// 六徳 IME：時が来た先読みを頼む（読みが変わっていない・パスワード欄でない・鍵や URL のような字が無いときだけ）
    pub(crate) fn tick_saki(&mut self) {
        let Some(r) = self.saki.take() else {
            return;
        };
        if Instant::now() < r.until {
            self.saki = Some(r);
            return;
        }
        let same = match self.phase {
            Phase::Composing { .. } => self.composing.live_reading() == r.reading,
            Phase::Converting { .. } => true,
            _ => false,
        };
        if !same
            || self.ctx.private_field
            || crate::privacy::is_sensitive(&r.reading)
            || crate::privacy::is_sensitive(&self.ctx.raw_context)
        {
            return;
        }
        if let Some(c) = self.sakiyomi.as_ref() {
            let req_id = self.req_counter.fetch_add(1, Ordering::Relaxed) + 1;
            self.saki_sent = req_id;
            crate::diagnostics::log(format!("sakiyomi ask id={req_id}"));
            c.dispatch(req_id, &self.ctx.context, &r.reading);
        }
    }

    /// 六徳 IME：先読みの答え。いま待っている頼みの答えだけを出す（打ち続けたあとの古い答えは捨てる）
    pub(crate) fn apply_saki_result(&mut self) -> Vec<Action> {
        let Some(a) = self.sakiyomi.as_ref().and_then(|c| c.take_latest()) else {
            return Vec::new();
        };
        // 先読みを出す窓が無い（打っている間で、予測の一覧も無く、打っている間の小窓も切）ときは出さない（見えない先読みに Tab を取られないように）
        let window = self.saki_window();
        if a.req_id == 0 || a.req_id != self.saki_sent || a.lines.is_empty() || !window || matches!(self.phase, Phase::Empty | Phase::Alphabet { .. }) {
            crate::diagnostics::log(format!("sakiyomi drop id={}", a.req_id));
            return Vec::new();
        }
        // 先回りで先に着いた答えは、待つ間が過ぎるまで持っておく（tick で出す）
        if self.saki_show_at.is_some_and(|t| Instant::now() < t) {
            crate::diagnostics::log(format!("sakiyomi hold id={} lines={}", a.req_id, a.lines.len()));
            self.saki_ready = Some(a.lines);
            return Vec::new();
        }
        crate::diagnostics::log(format!("sakiyomi show id={} lines={}", a.req_id, a.lines.len()));
        self.show_saki(a.lines)
    }

    /// 六徳 IME：先読みを出せる窓があるか。候補の窓か予測の一覧が出ているとき。打っている間（候補の窓が無いとき）は、
    /// 先読みの設定の「打っている間も小窓を出す」が入のときだけ（フロントエンドが先読みの行だけの小窓を出す）
    fn saki_window(&self) -> bool {
        self.is_converting()
            || !self.suggestions().is_empty()
            || matches!(self.phase, Phase::Composing { .. }) && self.sakiyomi.as_ref().is_some_and(|s| s.while_typing())
    }

    pub(crate) fn show_saki(&mut self, lines: Vec<String>) -> Vec<Action> {
        self.saki_show_at = None;
        self.saki_shown = Some((lines.clone(), None));
        vec![Action::ShowLookahead { lines: crate::sakiyomi::Lookahead(lines), selected: None }]
    }

    /// 六徳 IME：持っている先読みの答えを、待つ間が過ぎたら出す（候補の窓が出ているときだけ）
    pub(crate) fn tick_saki_show(&mut self) -> Vec<Action> {
        if self.saki_ready.is_none() || self.saki_show_at.is_some_and(|t| Instant::now() < t) {
            return Vec::new();
        }
        let lines = self.saki_ready.take().unwrap_or_default();
        if !self.saki_window() || matches!(self.phase, Phase::Empty | Phase::Alphabet { .. }) {
            crate::diagnostics::log("sakiyomi drop (no window)");
            return Vec::new();
        }
        crate::diagnostics::log(format!("sakiyomi show lines={}", lines.len()));
        self.show_saki(lines)
    }

    /// 六徳 IME：キーが来た：前の先読みの頼みの答えは出さない
    pub(crate) fn forget_saki(&mut self) {
        self.saki = None;
        self.saki_sent = 0;
        self.saki_shown = None;
        self.saki_show_at = None;
        self.saki_ready = None;
    }

    /// 六徳 IME：先読みの行が出ている間のキー。フロントエンドは、ほかの handle_* の前にこれを呼ぶ。
    /// - Tab：先読みへ移る・次へ（終わりから頭へ）。Shift+Tab：前へ（頭からは先読みの外へ、外からは終わりへ）
    /// - Enter（先読みを選んでいるとき）：いまの変換を確定し、続けて先読みの字を入れる（1つの確定にする。学習は変換の分だけ）
    /// - Escape（先読みを選んでいるとき）：先読みの外へ（変換はそのまま）
    /// - ほかのキー：先読みを消して `Err(消す動き)`。呼ぶ側はそれを前に足して、いつもの handle_* を呼ぶ
    /// 先読みが出ていなければ `Err(空)`（今までどおり）
    pub fn lookahead_key(&mut self, kind: &KeyKind) -> Result<KeyOutcome, Vec<Action>> {
        let Some((lines, sel)) = self.saki_shown.clone() else {
            return Err(Vec::new());
        };
        let n = lines.len();
        let show = |lines: Vec<String>, selected: Option<usize>| consumed(vec![Action::ShowLookahead { lines: crate::sakiyomi::Lookahead(lines), selected }]);
        let next = match (kind, sel) {
            (KeyKind::Tab, None) => Some(Some(0)),
            (KeyKind::Tab, Some(i)) => Some(Some((i + 1) % n)),
            (KeyKind::ShiftTab, None) => Some(Some(n - 1)),
            (KeyKind::ShiftTab, Some(0)) => Some(None),
            (KeyKind::ShiftTab, Some(i)) => Some(Some(i - 1)),
            (KeyKind::Escape, Some(_)) => Some(None),
            _ => None,
        };
        if let Some(to) = next {
            self.saki_shown = Some((lines.clone(), to));
            return Ok(show(lines, to));
        }
        self.saki_shown = None;
        if let (KeyKind::Enter, Some(i)) = (kind, sel) {
            let line = lines[i].clone();
            let mut out = self.handle_enter();
            match out.actions.iter_mut().find_map(|a| match a {
                Action::Commit { text } => Some(text),
                _ => None,
            }) {
                Some(text) => text.push_str(&line),
                None => out.actions.push(Action::Commit { text: line.clone() }),
            }
            self.append_context(&line);
            crate::diagnostics::log(format!("sakiyomi picked {} of {n}", i + 1));
            out.consumed = true;
            return Ok(out);
        }
        Err(vec![Action::ShowLookahead { lines: crate::sakiyomi::Lookahead(Vec::new()), selected: None }])
    }

    /// オリジナルIME：候補の窓で「もしかして」の印を付ける行（`list` と同じ並び）。いま出している一覧の読みの、
    /// ひらがなの打ち間違いの直し（`kana_candidates::is_typo_fix_of`）に true。学習で1番目に上がっても付ける
    /// 一覧の読みが無いとき（文節ごとの一覧など）は付けない
    pub fn typo_marks(&self, list: &[String]) -> Vec<bool> {
        let reading = self.comp.list_reading.as_str();
        list.iter()
            .map(|c| !reading.is_empty() && crate::kana_candidates::is_typo_fix_of(reading, c))
            .collect()
    }

    /// 六徳 IME：アプリ連動の口の段2。確定した字と読み（変換を通らない確定は空）をエンジンへ知らせる。
    /// パスワード欄・学習しない欄と、鍵や URL のような字は出さない（privacy::is_sensitive）
    pub(crate) fn tell_commit(&self, reading: &str, text: &str) {
        if self.ctx.private_field || text.is_empty() || crate::privacy::is_sensitive(text) || crate::privacy::is_sensitive(reading) {
            return;
        }
        if let Some(c) = self.client.as_ref() {
            c.notify_commit(text, reading);
        }
    }
}

/// rittoku（使ったあと、付いた・外れたの数を報告に添える）：
/// 手を止めたあとに見せた、迷う所の下線。確定したときに、下線の所を直したかを数えるために覚える。
/// 記録（tsf.log）には数だけを書く。読みと字はメモリーに持つだけで、書かない
#[derive(Debug, Clone)]
pub(crate) struct ShownMarks {
    pub(crate) reading: String,
    pub(crate) text: String,
    /// 区切りごとの（字の初め、終わり、下線が付いたか）
    pub(crate) segments: Vec<(usize, usize, bool)>,
}

/// 見せた字 `shown` と確定した字 `committed` を比べ、（直した下線の区切り、そのままの下線の区切り、下線の外を直したか）を数える
pub(crate) fn count_marks(shown: &str, segments: &[(usize, usize, bool)], committed: &str) -> (usize, usize, bool) {
    let a: Vec<char> = shown.chars().collect();
    let b: Vec<char> = committed.chars().collect();
    let marked = segments.iter().filter(|s| s.2).count();
    if a == b {
        return (0, marked, false);
    }
    // 頭と尻の同じ字を除いた、見せた字の側の変わった範囲（足しただけのときは空の範囲）
    let p = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let s = a.iter().rev().zip(b.iter().rev()).take(a.len().min(b.len()) - p).take_while(|(x, y)| x == y).count();
    let (start, end) = (p, a.len() - s);
    let hit = |seg: &(usize, usize, bool)| if start < end { seg.0 < end && start < seg.1 } else { seg.0 <= start && start <= seg.1 };
    let fixed = segments.iter().filter(|s| s.2 && hit(s)).count();
    let other = segments.iter().any(|s| !s.2 && hit(s)) || segments.is_empty();
    (fixed, marked - fixed, other)
}

impl EngineBridge {
    /// 手を止めたあとの見立てを覚え、区切りの数と下線の区切りの数を記録に書く
    pub(super) fn note_marks_shown(&mut self, reading: &str, text: &str, segments: Vec<(usize, usize, bool)>) {
        crate::diagnostics::log(format!(
            "mark: shown segs={} marked={}",
            segments.len(),
            segments.iter().filter(|s| s.2).count()
        ));
        self.shown_marks = Some(ShownMarks { reading: reading.to_string(), text: text.to_string(), segments });
    }

    /// 確定のとき：見立てを見せた読みと同じ読みなら、下線の所を直したかを数えて記録に書く
    pub(super) fn note_marks_committed(&mut self, reading: &str, text: &str) {
        let Some(m) = self.shown_marks.take() else { return };
        if m.reading != reading {
            return;
        }
        let (fixed, kept, other) = count_marks(&m.text, &m.segments, text);
        crate::diagnostics::log(format!(
            "mark: commit segs={} marked={} fixed={fixed} kept={kept} other={}",
            m.segments.len(),
            fixed + kept,
            other as u8
        ));
    }
}
