// rittoku: 管理者として開いた設定のアプリで、Rittoku IME で足した面の頼みを断る（元の 0.4.0 の 638009b は、元の画面の保存だけを断る）。
// 設定のアプリが書く所はふつうの権限の利用者のフォルダーなので、管理者の権限で書くと、置かれたリンクの先まで書けてしまう。
// 辞書チューニングと文章から覚えるは、そのフォルダーにあるエンジンの exe を起こすので、読むだけの頼みも断る
use serde_json::{json, Value};

pub enum Refusal {
    /// 代わりにこの頼み（読むだけ）で答え、わけを添える
    Show(&'static str, &'static str),
    /// そのまま返す答え
    Reply(Value),
}

/// `elevated` で開いているとき、`action` を断るなら、その答え方
pub fn refuse(elevated: bool, action: &str) -> Option<Refusal> {
    if !elevated {
        return None;
    }
    let save = "管理者として実行中は保存できません。設定アプリを閉じて、通常の権限で開き直してください。";
    Some(match action {
        "works_save" => Refusal::Show("works_load", save),
        "saki_save" => Refusal::Show("saki_load", save),
        "links_save" => Refusal::Show("links_load", save),
        _ if action.starts_with("tune_") => Refusal::Reply(json!({"type": "tune", "available": false})),
        _ if action.starts_with("text_") => Refusal::Reply(json!({"type": "text", "available": false})),
        _ if action.starts_with("update_") => Refusal::Show(
            "update_state",
            "管理者として実行中は、更新の確認とインストールはできません。設定アプリを閉じて、通常の権限で開き直してください。",
        ),
        "report_save" => Refusal::Reply(json!({"type": "report_saved", "ok": false, "status": save})),
        "sign_in" | "sign_out" | "set_api_key" | "ack_plan_notice" => Refusal::Show(
            "rewriter_state",
            "管理者として実行中は、サインインと API キーの保存ができません。設定アプリを閉じて、通常の権限で開き直してください。",
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 画面（index.html）と受け口にある頼みを全部集め、管理者のときに通してよい物を名指しで縛る。
    /// 頼みを足したら、ここで落ちる：書かない・起こさないと確かめてから、下の一覧に足す
    #[test]
    fn an_elevated_window_saves_nothing_on_the_added_pages() {
        let sources = [
            include_str!("../web/index.html"),
            include_str!("main.rs"),
            include_str!("update.rs"),
            include_str!("tune.rs"),
            include_str!("textlearn.rs"),
            include_str!("report.rs"),
            include_str!("rewriter.rs"),
        ];
        let mut asked: Vec<&str> = sources
            .iter()
            .flat_map(|s| s.split("type: \"").skip(1).chain(s.split("\n        \"").skip(1)).chain(s.split("\n            \"").skip(1)))
            .filter_map(|s| s.split('"').next())
            .filter(|s| {
                ["works_", "saki_", "links_", "tune_", "text_", "update_", "report_"].iter().any(|p| s.starts_with(p))
                    || ["sign_in", "sign_out", "set_api_key", "ack_plan_notice"].contains(s)
            })
            .collect();
        asked.sort_unstable();
        asked.dedup();
        assert!(asked.len() > 25, "{asked:?}");
        let reads_only = [
            "works_load", "saki_load", "links_load", "report_load", "report_make", "report_discord", "report_copy_path",
            "report_copy_summary", "report_join", "report_folder", "report_saved", "report_steps", "report_built",
        ];
        for action in asked {
            assert_eq!(refuse(true, action).is_none(), reads_only.contains(&action), "{action}");
            assert!(refuse(false, action).is_none(), "ふつうに開いたときは断らない：{action}");
        }
        for (save, load) in [("works_save", "works_load"), ("set_api_key", "rewriter_state"), ("update_load", "update_state")] {
            assert!(matches!(refuse(true, save), Some(Refusal::Show(l, why)) if l == load && why.contains("管理者")));
        }
    }
}
