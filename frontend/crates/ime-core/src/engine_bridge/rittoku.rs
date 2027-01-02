// rittoku: Rittoku IME で足した項目（構造の整理 2.1 で元のファイルから移した。親から見えるよう pub(crate) を付けたほかは替えていない）
#[allow(unused_imports)]
use super::*;
use super::state::consumed;
use crate::engine_client::{AppNotice, NoticeSegment};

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

/// z のあとの記号のキーで出す、小説の記号の組（作者の選び）
fn z_symbols(key: &str) -> Option<&'static str> {
    match key {
        "。" | "．" | "." => Some("……"),
        "-" => Some("――"),
        _ => None,
    }
}

impl EngineBridge {
    /// 変換を始める所の前の字（閉じカッコの種類を決めるため。文脈より長く読んだものを、フロントエンドが渡す）。読めなければ空
    pub fn set_brackets(&mut self, before: Option<&str>) {
        self.ctx.brackets = if self.ctx.private_field { String::new() } else { before.unwrap_or_default().to_string() };
    }
    /// `key`（キーの字）が、日本語の閉じカッコとして入るときの字（英数のモード・パスワード欄・その字を使うローマ字の表のときは None）
    pub fn closing_key(&self, key: &str) -> Option<char> {
        let mut it = key.chars();
        let (Some(c), None) = (it.next(), it.next()) else { return None };
        let ascii = if c == '」' { Some(']') } else { crate::char_forms::to_half_ascii(c) };
        let table = crate::romaji_table::active().is_some_and(|t| ascii.is_some_and(|a| t.uses(a)));
        let off = self.ctx.private_field || self.ctx.passing || self.input_mode.is_alnum() || self.is_reconversion_menu() || table;
        (crate::brackets::is_closer(c) && !off && !matches!(self.phase, Phase::Alphabet { .. })).then_some(c)
    }
    /// 閉じカッコのキー（」）が入れる字：まだ閉じていない、いちばん内側の開きカッコの相手。無ければ 」
    pub(crate) fn matching_closer(&self) -> char {
        let typed = match &self.phase {
            Phase::Composing { .. } if self.composing.cursor_at_end() => self.live_preedit(),
            Phase::Composing { .. } => self.composing.before_cursor(),
            _ => String::new(),
        };
        crate::brackets::closer_for(&format!("{}{typed}", self.ctx.brackets)).unwrap_or('」')
    }

    /// 英単語と言い切れる打ち方（note・このnote）で終わる所の Space：英字・カタカナ・かなの一覧を開く（作者 D0160「スペースで選べる」）。
    /// 英文の途中（this is a note）では、今までどおり空白を打つ
    pub(crate) fn open_clear_english(&mut self) -> Option<KeyOutcome> {
        if !matches!(self.phase, Phase::Composing { .. })
            || self.input_mode != crate::engine_bridge::InputMode::Hiragana
            || !self.composing.cursor_at_end()
            || self.is_reconverting()
            || crate::mixed::english_after(self.ctx.brackets.trim_end())
        {
            return None;
        }
        let word = self.composing.clear_english()?;
        let typed = self.composing.romaji();
        if word.end != typed.chars().count() {
            return None;
        }
        let kana = self.composing.kana_reading();
        let shown = self.live_preedit();
        let latin = &typed[word.start..];
        // 打ちかけ（たb・まいn）で見えている物は、打ち終えた字に直す
        let done = self.composing.full_reading();
        let shown = if shown.ends_with(latin) { shown } else { done };
        let head = shown.strip_suffix(latin)?.to_string();
        let mut list = vec![shown.clone(), format!("{head}{}", word.katakana)];
        if !kana.chars().any(|c| c.is_ascii_alphabetic()) {
            list.push(kana);
        }
        let key = typed.to_ascii_lowercase();
        if let Some(learning) = self.learning.as_mut() {
            list = learning.rerank(&key, list);
        }
        if let Some(hidden) = self.hidden.as_mut() {
            list = hidden.filter(&key, list);
        }
        let first = list.first().cloned()?;
        self.invalidate_engine_results();
        self.comp.alt = None;
        self.comp.kana_shown = false;
        self.comp.covers_typed = true;
        self.comp.list_reading = key;
        self.comp.list_starts.clear();
        self.phase = Phase::Converting { candidates: list.clone(), selected: 0, seg: None };
        Some(consumed(vec![Action::UpdatePreedit { text: first }, Action::ShowCandidates { list, selected: 0 }]))
    }

    /// 英単語のあとに助詞が続く読み（noteを）の一覧に、カタカナにした形（ノートを）を、英字の形のすぐ次に足す
    pub(crate) fn add_clear_katakana(&self, list: &mut Vec<String>) {
        let Some(word) = self.composing.clear_english() else { return };
        let typed = self.composing.romaji();
        let latin = &typed[word.start..word.end];
        let Some(at) = list.iter().position(|c| c.contains(latin)) else { return };
        let text = list[at].replacen(latin, word.katakana, 1);
        list.retain(|c| *c != text);
        let at = list.iter().position(|c| c.contains(latin)).unwrap_or(at);
        list.insert(at + 1, text);
    }

    /// 打ちかけの z のあとの「.」「-」：z を落として「……」「――」を入れる。ふつうのローマ字の表のときだけ
    /// （AZIK などは z のあとに自分の割り当てを持つ）。当たらなければ None（今までの道へ）
    pub(crate) fn type_z_symbols(&mut self, key: &str) -> Option<KeyOutcome> {
        let symbols = z_symbols(key)?;
        if !matches!(self.phase, Phase::Composing { .. })
            || self.input_mode.is_alnum()
            || crate::romaji_table::active().is_some()
            || !self.composing.ends_in_lone_z()
        {
            return None;
        }
        self.composing.replace_lone_z(symbols);
        let candidates = self.dispatch_live();
        let text = self.live_preedit();
        self.phase = Phase::Composing { candidates };
        Some(consumed(vec![Action::UpdatePreedit { text }]))
    }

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
    /// （欄が替わったときに、フロントエンドも呼ぶ）
    pub fn forget_saki(&mut self) {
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
    pub(crate) fn tell_commit(&mut self, reading: &str, text: &str) {
        self.tell_commit_parts(reading, text, Vec::new());
    }

    /// 文節の組つき。つないだ字か読みが合わない組は付けない（誤った組を渡すより、付けないほうを取る）
    pub(crate) fn tell_commit_parts(&mut self, reading: &str, text: &str, parts: Vec<NoticeSegment>) {
        self.end_erase();
        let follows = self.ctx.last_notice.take();
        self.ctx.committed = None;
        self.ctx.committed_after = None;
        if self.ctx.private_field || text.is_empty() || crate::privacy::is_sensitive(text) || crate::privacy::is_sensitive(reading) {
            return;
        }
        let whole = |f: fn(&NoticeSegment) -> &str| parts.iter().map(f).collect::<String>();
        let fits = !reading.is_empty() && whole(|p| &p.surface) == text && whole(|p| &p.reading) == reading && parts.iter().all(|p| !p.surface.is_empty());
        let id = next_notice_id();
        self.ctx.last_notice = Some(id);
        self.ctx.committed = Some((id, text.to_string()));
        self.ctx.erasable = (self.ctx.erasable + text.chars().count()).min(80);
        self.send_notice(AppNotice::Commit {
            text: text.to_string(),
            reading: reading.to_string(),
            segments: if fits { parts } else { Vec::new() },
            id,
            follows,
        });
    }

    fn send_notice(&mut self, notice: AppNotice) {
        if self.ctx.hold_notices {
            if self.ctx.held.len() < 16 {
                self.ctx.held.push(notice);
            }
        } else if let Some(c) = self.client.as_ref() {
            c.notify(&notice);
        }
    }

    /// 知らせを、字が本文に入るまで控えるか（IME-F-05。フロントエンドが `flush_notices` を呼ぶときだけ入れる）
    pub fn set_hold_notices(&mut self, hold: bool) {
        self.ctx.hold_notices = hold;
    }

    /// 控えた知らせを送る。`landed` が false（字を本文に入れられなかった）なら捨てる
    pub fn flush_notices(&mut self, landed: bool) {
        if self.ctx.held.is_empty() {
            return;
        }
        let held = std::mem::take(&mut self.ctx.held);
        if !landed {
            self.ctx.last_notice = None;
            self.ctx.committed = None;
            self.ctx.run.clear();
            return;
        }
        if let Some(c) = self.client.as_ref() {
            held.iter().for_each(|n| c.notify(n));
        }
    }

    /// カーソルのすぐ前にあるはずの、知らせた確定の字（残っている分）。何も打っていないときだけ
    pub fn committed_before_caret(&self) -> Option<&str> {
        let (_, t) = self.ctx.committed.as_ref().filter(|_| !self.is_active() && !self.ctx.private_field)?;
        (!t.is_empty()).then_some(t.as_str())
    }

    /// 確定の字のすぐ後ろで Backspace を押した（呼ぶ側が、カーソルの前の字が `committed_before_caret` と同じなのを確かめてから）。
    /// 1字消えたことを知らせる。いくつかの字で1つに見える字（絵文字・結合文字など）で終わるときは、何字消えるか分からないので追うのをやめる
    pub fn backspace_on_commit(&mut self) {
        let Some((id, mut left)) = self.ctx.committed.take() else { return };
        let simple = |c: char| matches!(c, '\u{20}'..='\u{7E}' | '\u{3000}'..='\u{3098}' | '\u{309B}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{FF01}'..='\u{FFEF}' | '\u{2010}'..='\u{2027}');
        if !left.pop().is_some_and(simple) {
            return;
        }
        self.send_notice(AppNotice::Retract { id, left: left.clone() });
        self.ctx.retracted = true;
        self.ctx.erasable = self.ctx.erasable.saturating_sub(1);
        if !left.is_empty() {
            self.ctx.committed = Some((id, left.clone()));
            self.ctx.committed_after = Some((id, left));
        }
    }

    /// Backspace を IME が受けた（括弧の対を消した）ので、アプリへは行かない
    pub fn backspace_eaten(&mut self) {
        self.ctx.committed_after = None;
        self.ctx.retracted = false;
        // 括弧の対を消したときは、覚えている字とずれるので、次の Backspace で読み直す
        self.ctx.erase_read = None;
        self.ctx.erase_at = None;
    }
}

impl EngineBridge {
    /// アプリへ通したキーで、カーソルの前の字が替わった（`one`：Backspace で1字消えた。false：カーソルが動いた・まとめて消えた）。
    /// 字を見せないアプリ（LINE など）で、消した字をエンジンが次の変換の文脈の代わりに使わないように知らせる
    pub fn passed_edit(&mut self, one: bool) {
        let told = std::mem::take(&mut self.ctx.retracted);
        if !self.is_active() {
            self.note_erase(one);
        }
        if self.is_active() || self.ctx.private_field || self.ctx.erasable == 0 || (one && told) {
            return;
        }
        self.ctx.erasable = if one { self.ctx.erasable - 1 } else { 0 };
        self.send_notice(AppNotice::Erased { chars: one.then_some(1) });
        self.flush_notices(true);
    }

    /// 消した直後の打ち直しか（D0304）。最後に消した字が漢字やカタカナだと分かるときは、語を丸ごと替えているので、そう見ない
    fn note_erase(&mut self, one: bool) {
        if !one || self.ctx.private_field {
            return self.end_erase();
        }
        // マウスで動いたことは知らせが来ないので、覚えている字（`raw_context`）は前の所の字かもしれない。読めた字を先に使う
        if let Some(read) = self.ctx.erase_read.take() {
            self.ctx.erase_tail = read;
        } else if !self.ctx.raw_context.is_empty() {
            self.ctx.erase_tail = self.ctx.raw_context.clone();
        }
        self.ctx.erase_at = Some(std::time::Instant::now());
        let gone = self.ctx.erase_tail.pop();
        self.set_after_erase(gone.is_none_or(|c| matches!(c, 'ぁ'..='ん' | 'ー')));
    }

    /// 消したあとの続きがここで切れた（確定した・カーソルが動いた・改行や字がアプリへ行った）
    pub fn end_erase(&mut self) {
        self.ctx.erase_tail.clear();
        self.ctx.erase_read = None;
        self.ctx.erase_at = None;
        self.set_after_erase(false);
    }

    /// Backspace をアプリへ通す前に、カーソルの前の字を読んでほしいか（打っている字が無い・パスワード欄でない・押し始め）
    pub fn wants_erase_text(&self) -> bool {
        const HELD: std::time::Duration = std::time::Duration::from_millis(500);
        !self.is_active() && !self.ctx.private_field && self.ctx.erase_at.is_none_or(|t| t.elapsed() > HELD)
    }

    /// 消す前の、カーソルの前の字（読めないアプリでは None）
    pub fn set_erase_text(&mut self, text: Option<String>) {
        self.ctx.erase_read = text;
    }

    /// 打ち始めに、消した所にまだいるかを見る。マウスで動いたことは知らせが来ないので、残っているはずの字とアプリの字を比べる。行の頭も切る
    pub(super) fn check_erase_place(&mut self, text: Option<&str>) {
        let (true, Some(text)) = (self.ctx.after_erase, text) else { return };
        let end = |s: &str, n: usize| -> Vec<char> { s.chars().rev().filter(|&c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}' | '\u{FFFC}')).take(n).collect() };
        let tail = end(&self.ctx.erase_tail, 8);
        let here = end(text, tail.len());
        if tail != here || text.ends_with(['\n', '\r', '\u{2028}', '\u{2029}']) {
            self.end_erase();
        }
    }

    fn set_after_erase(&mut self, on: bool) {
        self.ctx.after_erase = on;
        crate::child_daemon::set_erased(on);
    }

    /// 語の途中まで消した直後か
    pub fn after_erase(&self) -> bool {
        self.ctx.after_erase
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

/// 知らせの番号。プロセスが違っても重ならないよう、プロセスの番号を頭に付ける（JSON の数で正しく書ける大きさまで）
fn next_notice_id() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 999_999 + 1;
    u64::from(std::process::id()) % 1_000_000_000 * 1_000_000 + n
}
