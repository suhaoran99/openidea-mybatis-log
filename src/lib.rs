// SPDX-License-Identifier: MIT
//! MyBatis Log for OpenIDEA：参照 JetBrains 的 MyBatis Log Free 插件。
//!
//! 订阅运行/调试控制台的 `run-output` 事件，把 `Preparing: ...` 与紧随其后的
//! `Parameters: ...` 还原成可执行 SQL，展示在底部工具窗（web view）里，支持
//! 复制、搜索、美化与手动粘贴解析（控制台输出未授权时的降级方案）。

mod parse;

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    Context, Error, Event, EventKind, Invocation, Plugin, RunOutputEvent, host, register_plugin,
};
use serde::{Deserialize, Serialize};

use parse::{Entry, Pending};

/// 工具窗 id，与 plugin.toml 的 `[[contributes.views]]` 对应。
const VIEW: &str = "panel";
/// 持久化状态在插件 storage 里的 key。
const STATE_KEY: &str = "state";
/// 设置页 id（插件 id），用于「设置」链接。
const SETTINGS_PAGE: &str = "suhaoran.mybatis-log";
/// 单条未换行日志的缓冲上限；超过后丢弃该行，避免 storage 被撑爆。
const MAX_LINE: usize = 256 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// 已还原的 SQL，从旧到新。
    entries: Vec<Entry>,
    /// 最近一条还没等到 Parameters 的 Preparing。
    pending: Option<Pending>,
    /// 每个 run 的半行缓冲（事件分块可能把一行切成两半）。
    buffers: BTreeMap<String, String>,
    /// 递增的工具窗内 SQL id。
    next_id: u64,
}

fn load_state() -> State {
    host::storage::get(STATE_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_state(state: &State) {
    if let Ok(raw) = serde_json::to_string(state) {
        let _ = host::storage::set(STATE_KEY, &raw);
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn ignore_keywords() -> Vec<String> {
    host::setting_string("ignoreKeywords")
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

fn max_entries() -> usize {
    let n = host::setting_number("maxEntries").unwrap_or(300.0);
    if n.is_finite() {
        (n.max(10.0) as usize).min(5000)
    } else {
        300
    }
}

/// 各动词徽章的默认配色：DELETE 红、SELECT 绿、UPDATE 琥珀、INSERT 蓝，其余（REPLACE/MERGE/SQL）紫。
const DEFAULT_COLORS: [(&str, &str); 5] = [
    ("SELECT", "#7ee787"),
    ("INSERT", "#79c0ff"),
    ("UPDATE", "#e3b341"),
    ("DELETE", "#f85149"),
    ("other", "#a371f7"),
];

/// 从设置读取颜色；空串/缺省回退默认值。纯函数方便单测，`get` 传设置读取器。
fn colors_with(get: &dyn Fn(&str) -> Option<String>) -> serde_json::Value {
    let keys = ["selectColor", "insertColor", "updateColor", "deleteColor", "otherColor"];
    let mut map = serde_json::Map::new();
    for (i, (verb, fallback)) in DEFAULT_COLORS.iter().enumerate() {
        let value = get(keys[i])
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| fallback.to_string());
        map.insert((*verb).to_string(), serde_json::Value::String(value));
    }
    serde_json::Value::Object(map)
}

fn colors() -> serde_json::Value {
    colors_with(&|key| host::setting_string(key))
}

fn state_payload(state: &State) -> serde_json::Value {
    serde_json::json!({
        "type": "state",
        "entries": state.entries,
        "format": host::setting_bool("formatSql").unwrap_or(true),
        "pending": state.pending.as_ref().map(|p| p.sql.clone()),
        "colors": colors(),
    })
}

fn push_state(state: &State) {
    let payload = state_payload(state).to_string();
    let _ = host::post_view_message(VIEW, &payload);
}

fn toast(message: &str) {
    let payload = serde_json::json!({ "type": "toast", "message": message }).to_string();
    let _ = host::post_view_message(VIEW, &payload);
}

fn reply_error(message: &str) {
    let payload = serde_json::json!({ "type": "error", "message": message }).to_string();
    let _ = host::post_view_message(VIEW, &payload);
}

fn update_badge(state: &State) {
    let n = state.entries.len();
    let badge = if n == 0 {
        None
    } else if n > 99 {
        Some("99+".to_string())
    } else {
        Some(n.to_string())
    };
    let _ = host::set_view_badge(VIEW, badge.as_deref());
}

/// 处理一行日志。返回 true 表示新还原出一条 SQL。
fn process_line(state: &mut State, line: &str, ignore: &[String], max: usize) -> bool {
    // 控制台输出可能带 ANSI 颜色转义，先清理：前缀不乱码，参数类型后缀也不会
    // 被行尾的 ESC 序列破坏（否则 `xxx(String)` 会被当成无类型值原样插入 SQL）。
    let line = parse::strip_ansi(line);
    // 再剥掉 logback pattern 的 `[msg:` … `]` 包装，否则 SQL 末尾会留一个 `]`，
    // `Parameters:` 最后一个参数也会变成 `xxx(String)]`，还原出来的 SQL 不能执行。
    let line = parse::unwrap_msg_wrapper(&line);
    let line = line.as_str();
    // 用户配置的忽略关键字：命中就丢弃 pending（与参考插件一致）。
    if ignore.iter().any(|k| !k.is_empty() && line.contains(k.as_str())) {
        state.pending = None;
        return false;
    }
    if let Some(pending) = parse::find_preparing(line) {
        state.pending = Some(pending);
        return false;
    }
    if let Some(raw) = parse::find_parameters(line) {
        if let Some(pending) = state.pending.take() {
            let sql = parse::restore(&pending, raw);
            state.next_id += 1;
            let entry = Entry::new(
                state.next_id,
                pending.prefix.trim_end().to_string(),
                sql,
                now_ms(),
            );
            state.entries.push(entry);
            if state.entries.len() > max {
                let overflow = state.entries.len() - max;
                state.entries.drain(..overflow);
            }
            return true;
        }
    }
    false
}

/// 消费控制台输出的一块（可能是一行的一半）。返回 true 表示新还原出 SQL。
fn feed_chunk(state: &mut State, run_id: &str, text: &str, ignore: &[String], max: usize) -> bool {
    let key = if run_id.is_empty() { "default" } else { run_id };
    let mut buf = state.buffers.remove(key).unwrap_or_default();
    buf.push_str(text);
    let mut changed = false;
    loop {
        let Some(pos) = buf.find('\n') else { break };
        let mut line = buf[..pos].to_string();
        buf.drain(..pos + 1);
        if line.ends_with('\r') {
            line.pop();
        }
        if process_line(state, &line, ignore, max) {
            changed = true;
        }
    }
    if buf.len() <= MAX_LINE {
        state.buffers.insert(key.to_string(), buf);
    }
    changed
}

/// 解析一段完整文本（粘贴/剪贴板）：逐行走与实时事件相同的状态机。
/// 不读 host 设置，调用方把忽略关键字与条数上限传进来（也便于单测）。
fn ingest_text(state: &mut State, text: &str, ignore: &[String], max: usize) -> bool {
    let normalized = text.replace("\r\n", "\n");
    let mut changed = false;
    for line in normalized.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if process_line(state, line, ignore, max) {
            changed = true;
        }
    }
    changed
}

fn after_mutation(state: &State, changed: bool) {
    save_state(state);
    update_badge(state);
    if changed {
        push_state(state);
    }
}

fn do_paste(state: &mut State) -> Result<usize, Error> {
    let clip = host::read_clipboard()?;
    let text = clip.text.unwrap_or_default();
    if text.trim().is_empty() {
        return Err(Error::Failed("剪贴板里没有文本".into()));
    }
    let ignore = ignore_keywords();
    let max = max_entries();
    let _changed = ingest_text(state, &text, &ignore, max);
    after_mutation(state, true);
    Ok(state.entries.len())
}

fn do_clear(state: &mut State) {
    state.entries.clear();
    state.pending = None;
    state.buffers.clear();
    // 必须推 state：否则只更新了徽章，工具窗列表还停在旧数据上，看起来像没清掉。
    after_mutation(state, true);
}

fn open_settings() {
    if host::open_settings(Some(SETTINGS_PAGE)).is_err() {
        let _ = host::open_settings(None);
    }
}

#[derive(Default)]
struct MyBatisLog;

impl Plugin for MyBatisLog {
    fn activate(&mut self, _ctx: &Context) -> Result<(), Error> {
        // 订阅 stdout/stderr。未授予 run.output（或项目未信任）时订阅失败，
        // 插件仍可用：手动粘贴 / 剪贴板解析是降级路径。
        let _ = host::subscribe(EventKind::RunOutput);
        // 设置变更后主动把最新的配色/开关推给工具窗页面（否则页面只在获得焦点时刷新）。
        let _ = host::subscribe(EventKind::SettingsChanged);
        Ok(())
    }

    fn run_command(
        &mut self,
        id: &str,
        _ctx: &Invocation,
        _arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        let mut state = load_state();
        match id {
            "open" => {
                let _ = host::reveal_view(VIEW);
                Ok(None)
            }
            "paste" => {
                let total = do_paste(&mut state)?;
                let _ = host::reveal_view(VIEW);
                Ok(Some(format!("已从剪贴板解析，当前共 {total} 条 SQL")))
            }
            "clear" => {
                do_clear(&mut state);
                Ok(Some("已清空已还原的 SQL".into()))
            }
            other => Err(Error::NotFound(format!("command {other}"))),
        }
    }

    fn handle_events(&mut self, events: &[Event], _ctx: &Invocation) {
        let mut state = load_state();
        let ignore = ignore_keywords();
        let max = max_entries();
        let mut changed = false;
        let mut saw_output = false;
        let mut settings_changed = false;
        for event in events {
            let Event::Other { kind, data } = event else {
                continue;
            };
            if kind == "settings-changed" {
                settings_changed = true;
                continue;
            }
            if kind != "run-output" {
                continue;
            }
            let Ok(ev) = serde_json::from_str::<RunOutputEvent>(data) else {
                continue;
            };
            saw_output = true;
            if feed_chunk(&mut state, &ev.run_id, &ev.text, &ignore, max) {
                changed = true;
            }
        }
        if saw_output {
            // 即使这一块没有还原出新 SQL，也要保存半行缓冲。
            save_state(&state);
            if changed {
                update_badge(&state);
                push_state(&state);
            }
        }
        if settings_changed {
            push_state(&state);
        }
    }
}

impl Views for MyBatisLog {
    fn render(
        &mut self,
        view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        // web view：页面由 web/index.html 加载，这里只是占位。
        if view == VIEW {
            Ok(View::message(""))
        } else {
            Err(Error::NotFound(format!("view {view}")))
        }
    }

    fn handle(&mut self, view: &str, event: ViewEvent, _ctx: &Invocation) -> Result<(), Error> {
        if view != VIEW {
            return Err(Error::NotFound(format!("view {view}")));
        }
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        let request: serde_json::Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                reply_error(&format!("消息格式错误：{e}"));
                return Ok(());
            }
        };
        let op = request.get("op").and_then(|v| v.as_str()).unwrap_or("");
        let mut state = load_state();
        match op {
            "state" | "refresh" => push_state(&state),
            "clear" => {
                do_clear(&mut state);
                toast("已清空");
            }
            "copy" => {
                let text = request.get("text").and_then(|v| v.as_str()).unwrap_or("");
                match host::copy_to_clipboard(text) {
                    Ok(()) => toast("已复制到剪贴板"),
                    Err(e) => reply_error(&e.to_string()),
                }
            }
            "paste" => match do_paste(&mut state) {
                Ok(total) => toast(&format!("已从剪贴板解析，当前共 {total} 条 SQL")),
                Err(e) => reply_error(&e.to_string()),
            },
            "parse" => {
                let text = request.get("text").and_then(|v| v.as_str()).unwrap_or("");
                if text.trim().is_empty() {
                    reply_error("没有可解析的文本");
                } else {
                    let ignore = ignore_keywords();
                    let max = max_entries();
                    let changed = ingest_text(&mut state, text, &ignore, max);
                    after_mutation(&state, changed);
                    toast(&format!("已解析，当前共 {} 条 SQL", state.entries.len()));
                }
            }
            "delete" => {
                if let Some(id) = request.get("id").and_then(|v| v.as_u64()) {
                    let before = state.entries.len();
                    state.entries.retain(|e| e.id != id);
                    if state.entries.len() != before {
                        after_mutation(&state, true);
                    }
                }
            }
            "openSettings" => open_settings(),
            other => reply_error(&format!("未知操作：{other}")),
        }
        Ok(())
    }
}

register_plugin!(MyBatisLog, views);

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh() -> State {
        State::default()
    }

    const PREP: &str =
        "2026-12-25 10:00:00.123  INFO 1 --- [main] c.s.m.UserMapper.select : ==>  Preparing: SELECT * FROM t_user WHERE id = ?";
    const PARAM: &str =
        "2026-12-25 10:00:00.124  INFO 1 --- [main] c.s.m.UserMapper.select : ==> Parameters: 42(Long)";

    #[test]
    fn feed_restores_entry() {
        let mut s = fresh();
        assert!(!feed_chunk(&mut s, "run-1", &format!("{PREP}\n"), &[], 300));
        assert!(s.pending.is_some());
        assert!(feed_chunk(&mut s, "run-1", &format!("{PARAM}\n"), &[], 300));
        assert_eq!(s.entries.len(), 1);
        assert_eq!(s.entries[0].sql, "SELECT * FROM t_user WHERE id = 42");
        assert_eq!(s.entries[0].verb, "SELECT");
        assert!(s.entries[0].prefix.contains("UserMapper.select"));
        assert!(s.pending.is_none());
    }

    #[test]
    fn feed_handles_split_lines_across_chunks() {
        let mut s = fresh();
        assert!(!feed_chunk(&mut s, "run-1", &PREP[..30], &[], 300));
        assert!(s.entries.is_empty());
        assert!(!feed_chunk(&mut s, "run-1", &format!("{}\n", &PREP[30..]), &[], 300));
        assert!(feed_chunk(&mut s, "run-1", &format!("{PARAM}\n"), &[], 300));
        assert_eq!(s.entries.len(), 1);
    }

    #[test]
    fn ansi_colored_log_lines_are_cleaned_before_restore() {
        let mut s = fresh();
        let prep = format!(
            "\u{1b}[32m2026-12-25 15:21:41.789\u{1b}[0m DEBUG [Thread:main] .select : ==>  Preparing: SELECT o FROM t WHERE code = (SELECT c FROM e WHERE o = ? LIMIT 1), ?"
        );
        let param = format!(
            "\u{1b}[32m2026-12-25 15:21:41.800\u{1b}[0m DEBUG [Thread:main] .select : ==> Parameters: ZZZ24112113000007(String), ZZZ24112113000007(String)\u{1b}[0;39m"
        );
        assert!(ingest_text(&mut s, &format!("{prep}\n{param}\n"), &[], 300));
        assert_eq!(s.entries.len(), 1);
        let e = &s.entries[0];
        assert!(!e.prefix.contains('\u{1b}'), "prefix 仍含 ESC: {:?}", e.prefix);
        assert!(e.prefix.starts_with("2026-12-25 15:21:41.789 DEBUG"));
        assert_eq!(
            e.sql,
            "SELECT o FROM t WHERE code = (SELECT c FROM e WHERE o = 'ZZZ24112113000007' LIMIT 1), 'ZZZ24112113000007'"
        );
        assert!(!e.sql.contains("(String)"), "SQL 里残留类型后缀: {}", e.sql);
    }

    #[test]
    fn msg_wrapped_log_lines_are_unwrapped_before_restore() {
        let mut s = fresh();
        // 与用户真实日志（storage 里的 prefix/sql）一致的 [msg: … ] 包装格式
        let prep = "2026-12-25 15:32:15.559 DEBUG [TID: N/A] [Thread:http-nio-8080-exec-1] [mdc:X-Request-ID=6eca5d55-1219-48f9-ac12-67f9f3f77cd9] [path:] [c.f.e.d.m.Y.selectList.debug(BaseJdbcLogger.java:137)] [msg:==>  Preparing: SELECT id, org_code FROM yibao_nursing_org_info WHERE (org_code = ?)] ";
        let param = "2026-12-25 15:32:15.560 DEBUG [TID: N/A] [Thread:http-nio-8080-exec-1] [mdc:X-Request-ID=6eca5d55-1219-48f9-ac12-67f9f3f77cd9] [path:] [c.f.e.d.m.Y.selectList.debug(BaseJdbcLogger.java:137)] [msg:==> Parameters: ZZZ24112113000007(String)] ";
        assert!(ingest_text(&mut s, &format!("{prep}\n{param}\n"), &[], 300));
        let e = &s.entries[0];
        assert_eq!(
            e.sql,
            "SELECT id, org_code FROM yibao_nursing_org_info WHERE (org_code = 'ZZZ24112113000007')"
        );
        assert!(!e.sql.contains(']'), "SQL 仍带 msg 包装的 ]: {}", e.sql);
        assert!(!e.prefix.contains("[msg:"));
        assert!(e.prefix.contains("BaseJdbcLogger.java:137"));
        // 美化后同样干净
        assert!(!e.pretty.contains(']'), "pretty 仍带 ]: {}", e.pretty);
        assert!(e.pretty.contains("'ZZZ24112113000007'"));
    }

    #[test]
    fn ignore_keywords_drop_pending() {
        let mut s = fresh();
        feed_chunk(&mut s, "r", &format!("{PREP}\n"), &[], 300);
        assert!(!feed_chunk(&mut s, "r", "DEBUG something\n", &["DEBUG".to_string()], 300));
        assert!(s.pending.is_none());
    }

    #[test]
    fn max_entries_trims_oldest() {
        let mut s = fresh();
        for i in 0..5 {
            feed_chunk(&mut s, "r", &format!("{PREP} AND n = {i}\n{PARAM}\n"), &[], 3);
        }
        assert_eq!(s.entries.len(), 3);
        assert!(s.entries[0].sql.ends_with("n = 2"));
        assert!(s.entries[2].sql.ends_with("n = 4"));
    }

    #[test]
    fn ingest_full_text_works_without_trailing_newline() {
        let mut s = fresh();
        let text = format!("{PREP}\n{PARAM}");
        assert!(ingest_text(&mut s, &text, &[], 300));
        assert_eq!(s.entries.len(), 1);
    }

    #[test]
    fn state_roundtrips_json() {
        let mut s = fresh();
        ingest_text(&mut s, &format!("{PREP}\n{PARAM}\n"), &[], 300);
        let json = serde_json::to_string(&s).unwrap();
        let back: State = serde_json::from_str(&json).unwrap();
        assert_eq!(back.entries.len(), 1);
        assert_eq!(back.entries[0].sql, s.entries[0].sql);
    }

    #[test]
    fn colors_fall_back_to_defaults_and_accept_overrides() {
        let defaults = colors_with(&|_| None);
        assert_eq!(defaults["SELECT"], "#7ee787");
        assert_eq!(defaults["INSERT"], "#79c0ff");
        assert_eq!(defaults["UPDATE"], "#e3b341");
        assert_eq!(defaults["DELETE"], "#f85149");
        assert_eq!(defaults["other"], "#a371f7");

        let custom = colors_with(&|key| {
            if key == "deleteColor" {
                Some("  #e11d48 ".to_string())
            } else if key == "selectColor" {
                Some("   ".to_string())
            } else {
                None
            }
        });
        assert_eq!(custom["DELETE"], "#e11d48");
        // 空白值不算配置，回退默认
        assert_eq!(custom["SELECT"], "#7ee787");
        assert_eq!(custom["INSERT"], "#79c0ff");
    }

    #[test]
    fn missing_fields_in_old_state_fall_back_to_defaults() {
        let s: State = serde_json::from_str("{}").unwrap();
        assert!(s.entries.is_empty());
        assert!(s.buffers.is_empty());
    }
}
