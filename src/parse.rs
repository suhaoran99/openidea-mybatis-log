// SPDX-License-Identifier: MIT
//! MyBatis 控制台日志解析：`Preparing:` / `Parameters:` 还原成可执行 SQL，
//! 参数解析与 SQL 按关键字美化（参照 JetBrains 的 MyBatis Log Free 插件）。

use serde::{Deserialize, Serialize};

/// 待还原的 `Preparing:` 语句。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    /// `Preparing:` 之前的日志前缀（时间、线程、logger 名等）。
    pub prefix: String,
    /// 带 `?` 占位符的 SQL。
    pub sql: String,
}

/// 一条还原后的 SQL。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub id: u64,
    /// 语句动词：SELECT / INSERT / UPDATE / DELETE，识别不出的为 "SQL"。
    pub verb: String,
    /// 日志前缀：时间、线程、mapper 名等。
    pub prefix: String,
    /// 还原后的 SQL（原始形态）。
    pub sql: String,
    /// 按关键字美化后的 SQL。
    pub pretty: String,
    /// 还原时的时间戳（毫秒）。
    pub time: u64,
}

impl Entry {
    pub fn new(id: u64, prefix: String, sql: String, time: u64) -> Self {
        let verb = verb_of(&sql);
        let pretty = format_sql(&sql);
        Entry { id, verb, prefix, sql, pretty, time }
    }
}

/// 把 `Parameters:` 里的值替换进 `Preparing:` 的 `?` 占位符。
/// 引号内的 `?` 不动；参数不够时剩下的 `?` 原样保留。
pub fn restore(pending: &Pending, params_raw: &str) -> String {
    let params = parse_params(params_raw);
    let mut out = String::with_capacity(pending.sql.len() + 32);
    let chars: Vec<char> = pending.sql.chars().collect();
    let mut next = 0usize;
    let mut in_quote = false;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            out.push(c);
            // SQL 字符串里的 '' 转义：跳过一对，别当成引号收尾
            if in_quote && i + 1 < chars.len() && chars[i + 1] == '\'' {
                out.push('\'');
                i += 2;
                continue;
            }
            in_quote = !in_quote;
            i += 1;
            continue;
        }
        if c == '?' && !in_quote {
            if let Some(p) = params.get(next) {
                next += 1;
                if needs_quotes(&p.ty) {
                    out.push('\'');
                    out.push_str(&p.value.replace('\'', "''"));
                    out.push('\'');
                } else {
                    out.push_str(&p.value);
                }
            } else {
                out.push('?');
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// MyBatis 打印日志时会按这些类型给参数加单引号，与参考插件一致。
const QUOTED_TYPES: &[&str] = &[
    "String",
    "Date",
    "Time",
    "LocalDate",
    "LocalTime",
    "LocalDateTime",
    "BigDecimal",
    "Timestamp",
];

fn needs_quotes(ty: &str) -> bool {
    QUOTED_TYPES.contains(&ty)
}

/// 去掉控制台日志里的 ANSI 转义序列（颜色/加粗等 CSI、OSC 标题等）与其它
/// 控制字符，只保留可见文本和制表符。MyBatis 日志的前缀、甚至 `Parameters:`
/// 行的行尾都可能带 ESC 序列：不清理会显示成乱码，还会让 `value(Type)` 的
/// 类型后缀解析失败（`Type)` 后面多出 `\x1b[0m`）。
pub fn strip_ansi(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\u{1b}' {
            i += 1;
            if i >= chars.len() {
                break;
            }
            match chars[i] {
                '[' => {
                    // CSI：ESC [ 参数… 0x40..=0x7E 的终结字节
                    i += 1;
                    while i < chars.len() && !('\u{40}'..='\u{7e}').contains(&chars[i]) {
                        i += 1;
                    }
                    if i < chars.len() {
                        i += 1;
                    }
                }
                ']' => {
                    // OSC：ESC ] … BEL 或 ST（ESC \）
                    i += 1;
                    while i < chars.len() {
                        if chars[i] == '\u{07}' {
                            i += 1;
                            break;
                        }
                        if chars[i] == '\u{1b}' && i + 1 < chars.len() && chars[i + 1] == '\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                'P' | 'X' | '^' | '_' => {
                    // DCS/SOS/PM/APC 串，直到 ST
                    i += 1;
                    while i < chars.len() {
                        if chars[i] == '\u{1b}' && i + 1 < chars.len() && chars[i + 1] == '\\' {
                            i += 2;
                            break;
                        }
                        i += 1;
                    }
                }
                '(' | ')' | '*' | '+' => {
                    // 字符集选择（ESC ( B 等）
                    i += 2;
                }
                _ => i += 1,
            }
            continue;
        }
        if c == '\t' || c == '\n' || c == '\r' {
            out.push(c);
            i += 1;
            continue;
        }
        if c.is_control() {
            i += 1;
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}

/// 一条解析后的参数：`value(Type)`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Param {
    pub value: String,
    pub ty: String,
}

/// 有些 logback pattern 会把日志正文包在 `[msg:` … `]` 里（例如
/// `… [msg:==>  Preparing: SELECT … WHERE (org_code = ?)] `）。剥掉这层包装：
/// 否则 SQL 会带上尾部的 `]`（`… ? ]`），`Parameters:` 行的最后一个参数会变成
/// `xxx(String)]`，解析不出类型后缀而被原样插入 SQL，不能直接执行。
pub fn unwrap_msg_wrapper(line: &str) -> String {
    const MARK: &str = "[msg:";
    let Some(start) = line.find(MARK) else {
        return line.to_string();
    };
    let trimmed = line[start + MARK.len()..].trim_end();
    let body = trimmed.strip_suffix(']').unwrap_or(trimmed).trim_end();
    let mut out = String::with_capacity(line.len());
    out.push_str(&line[..start]);
    out.push_str(body);
    out
}

/// 一行里 `Preparing:` 后面的 SQL。找不到返回 None。
pub fn find_preparing(line: &str) -> Option<Pending> {
    const MARK: &str = "Preparing:";
    let idx = line.find(MARK)?;
    let prefix = line[..idx].to_string();
    let sql = line[idx + MARK.len()..].trim_start();
    Some(Pending { prefix, sql: sql.to_string() })
}

/// 一行里 `Parameters:` 后面的参数串。找不到返回 None。
pub fn find_parameters(line: &str) -> Option<&str> {
    const MARK: &str = "Parameters:";
    let idx = line.find(MARK)?;
    Some(line[idx + MARK.len()..].trim_start())
}

/// 解析 `Parameters:` 后面的整串参数。
pub fn parse_params(raw: &str) -> Vec<Param> {
    // 再兜底清理一次 ANSI：直接拿原始日志行调 restore 的场景（以及日志行尾的
    // 颜色重置序列）也不会把 `(String)` 后缀当成参数值。
    let clean = strip_ansi(raw);
    split_params(&clean).iter().map(|p| parse_param(p)).collect()
}

/// 解析单个参数 `value(Type)`；没有类型后缀（如 `null`）时 `ty` 为空。
pub fn parse_param(piece: &str) -> Param {
    let p = piece.trim();
    if p.ends_with(')') {
        if let Some(open) = p.rfind('(') {
            if open + 1 < p.len() {
                let ty = p[open + 1..p.len() - 1].trim();
                let value = p[..open].trim_end();
                return Param { value: value.to_string(), ty: ty.to_string() };
            }
        }
    }
    Param { value: p.to_string(), ty: String::new() }
}

/// 按逗号切参数，跳过括号（数组/集合）与引号里的逗号。
fn split_params(raw: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        if let Some(q) = quote {
            cur.push(ch);
            if ch == q {
                quote = None;
            }
            continue;
        }
        match ch {
            '\'' | '"' => {
                quote = Some(ch);
                cur.push(ch);
            }
            '(' | '[' | '{' => {
                depth += 1;
                cur.push(ch);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                cur.push(ch);
            }
            ',' if depth <= 0 => {
                let piece = cur.trim().to_string();
                if !piece.is_empty() {
                    parts.push(piece);
                }
                cur.clear();
            }
            _ => cur.push(ch),
        }
    }
    let piece = cur.trim().to_string();
    if !piece.is_empty() {
        parts.push(piece);
    }
    parts
}

/// 语句动词，取第一个单词的大写形式。
pub fn verb_of(sql: &str) -> String {
    let word: String = sql
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_uppercase();
    match word.as_str() {
        "SELECT" | "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "MERGE" => word,
        _ => "SQL".to_string(),
    }
}

// ---------------------------------------------------------------------------
// SQL 美化
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Kind {
    Word,
    Number,
    Str,
    Symbol,
}

#[derive(Clone, Debug)]
struct Tok {
    kind: Kind,
    text: String,
    upper: String,
}

fn tokenize(sql: &str) -> Vec<Tok> {
    let chars: Vec<char> = sql.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' || c == '`' {
            let quote = c;
            let start = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == quote {
                    if i + 1 < chars.len() && chars[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok { kind: Kind::Str, upper: text.to_uppercase(), text });
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '$' || c == '@' || c == '#' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric()
                    || chars[i] == '_'
                    || chars[i] == '$'
                    || chars[i] == '@'
                    || chars[i] == '#')
            {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok { kind: Kind::Word, upper: text.to_uppercase(), text });
            continue;
        }
        if c.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_')
            {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            out.push(Tok { kind: Kind::Number, upper: text.clone(), text });
            continue;
        }
        let start = i;
        let next = chars.get(i + 1).copied();
        let two = matches!(
            (c, next),
            ('<', Some('='))
                | ('>', Some('='))
                | ('<', Some('>'))
                | ('!', Some('='))
                | ('|', Some('|'))
                | (':', Some(':'))
        );
        if two {
            i += 2;
        } else {
            i += 1;
        }
        let text: String = chars[start..i].iter().collect();
        out.push(Tok { kind: Kind::Symbol, upper: text.clone(), text });
    }
    out
}

/// 多词关键字，长匹配优先（`LEFT OUTER JOIN` 在 `LEFT JOIN` 前面）。
const MULTI_WORDS: &[&[&str]] = &[
    &["LEFT", "OUTER", "JOIN"],
    &["RIGHT", "OUTER", "JOIN"],
    &["FULL", "OUTER", "JOIN"],
    &["LEFT", "JOIN"],
    &["RIGHT", "JOIN"],
    &["INNER", "JOIN"],
    &["OUTER", "JOIN"],
    &["CROSS", "JOIN"],
    &["FULL", "JOIN"],
    &["GROUP", "BY"],
    &["ORDER", "BY"],
    &["UNION", "ALL"],
    &["INSERT", "INTO"],
    &["DELETE", "FROM"],
];

fn match_multi(toks: &[Tok], i: usize) -> Option<(String, usize)> {
    if toks[i].kind != Kind::Word {
        return None;
    }
    for cand in MULTI_WORDS {
        if i + cand.len() <= toks.len()
            && cand
                .iter()
                .enumerate()
                .all(|(j, w)| toks[i + j].kind == Kind::Word && toks[i + j].upper == *w)
        {
            let text = (0..cand.len())
                .map(|j| toks[i + j].text.clone())
                .collect::<Vec<_>>()
                .join(" ");
            return Some((text, cand.len()));
        }
    }
    None
}

fn starts_clause(upper: &str) -> bool {
    matches!(
        upper,
        "SELECT"
            | "FROM"
            | "WHERE"
            | "GROUP BY"
            | "ORDER BY"
            | "HAVING"
            | "LIMIT"
            | "OFFSET"
            | "UNION"
            | "UNION ALL"
            | "INSERT"
            | "INSERT INTO"
            | "VALUES"
            | "UPDATE"
            | "SET"
            | "DELETE"
            | "DELETE FROM"
            | "LEFT JOIN"
            | "RIGHT JOIN"
            | "INNER JOIN"
            | "OUTER JOIN"
            | "LEFT OUTER JOIN"
            | "RIGHT OUTER JOIN"
            | "FULL OUTER JOIN"
            | "FULL JOIN"
            | "CROSS JOIN"
    )
}

/// 关键字后面跟 `(` 时要空格（`IN (...)`）；函数名/表名后紧跟（`COUNT(*)`）。
fn keyword_before_paren(upper: &str) -> bool {
    matches!(
        upper,
        "IN" | "EXISTS" | "NOT" | "AND" | "OR" | "ON" | "WHERE" | "SELECT" | "FROM" | "VALUES"
            | "SET" | "IS" | "LIKE" | "ANY" | "ALL" | "BY"
    )
}

/// 按 SQL 关键字换行的简单美化：过长的单行 SQL 更易读。引号内内容原样保留。
pub fn format_sql(sql: &str) -> String {
    let toks = tokenize(sql);
    if toks.is_empty() {
        return String::new();
    }

    let mut lines: Vec<String> = vec![String::new()];
    let mut paren = 0i32;
    let mut i = 0usize;
    while i < toks.len() {
        let (text, consumed) = match match_multi(&toks, i) {
            Some((t, n)) => (t, n),
            None => (toks[i].text.clone(), 1),
        };
        let is_word = toks[i].kind == Kind::Word;
        let upper = if is_word { text.to_uppercase() } else { text.clone() };

        if !is_word && text == "(" {
            paren += 1;
        }
        if !is_word && text == ")" {
            paren -= 1;
        }

        let clause = is_word && starts_clause(&upper);
        let cond = is_word && (upper == "AND" || upper == "OR") && paren == 0;

        let line_empty = lines.last().map(|l| l.trim().is_empty()).unwrap_or(true);
        if (clause || cond) && !line_empty {
            let indent = if cond {
                2
            } else if paren > 0 {
                (paren.max(0) as usize) * 2
            } else {
                0
            };
            lines.push(" ".repeat(indent));
        }

        let prev_kw = if i > 0 && toks[i - 1].kind == Kind::Word {
            Some(toks[i - 1].upper.clone())
        } else {
            None
        };
        let line = lines.last_mut().unwrap();
        match text.as_str() {
            "," | ")" | ";" | "." => {
                while line.ends_with(' ') {
                    line.pop();
                }
                line.push_str(&text);
            }
            "(" => {
                let want_space = line
                    .chars()
                    .last()
                    .map(|c| !matches!(c, ' ' | '(' | '.'))
                    .unwrap_or(false)
                    && prev_kw.as_deref().map(keyword_before_paren).unwrap_or(false);
                if want_space {
                    line.push(' ');
                }
                line.push('(');
            }
            _ => {
                let need_space = line
                    .chars()
                    .last()
                    .map(|c| !matches!(c, ' ' | '(' | '.'))
                    .unwrap_or(false);
                if need_space {
                    line.push(' ');
                }
                line.push_str(&text);
            }
        }
        i += consumed;
    }

    let out: Vec<String> = lines
        .iter()
        .map(|l| l.trim_end().to_string())
        .filter(|l| !l.trim().is_empty())
        .collect();
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE_PREP: &str = "2026-12-25 10:00:00.123  INFO 1 --- [main] c.s.m.UserMapper.selectByExample         : ==>  Preparing: SELECT id, name FROM t_user WHERE id = ? AND status = ?";
    const LINE_PARAM: &str = "2026-12-25 10:00:00.124  INFO 1 --- [main] c.s.m.UserMapper.selectByExample         : ==> Parameters: 42(Long), active(String)";

    #[test]
    fn preparing_line_keeps_prefix_and_sql() {
        let p = find_preparing(LINE_PREP).expect("preparing");
        assert!(p.prefix.ends_with("selectByExample         : ==>  "));
        assert_eq!(
            p.sql,
            "SELECT id, name FROM t_user WHERE id = ? AND status = ?"
        );
        assert!(find_preparing("普通日志行").is_none());
    }

    #[test]
    fn parameters_line_is_extracted() {
        assert_eq!(find_parameters(LINE_PARAM), Some("42(Long), active(String)"));
        assert!(find_parameters("nothing here").is_none());
    }

    #[test]
    fn restore_substitutes_and_quotes_types() {
        let pending = Pending {
            prefix: String::new(),
            sql: "SELECT * FROM t_user WHERE id = ? AND status = ?".into(),
        };
        assert_eq!(
            restore(&pending, "42(Long), active(String)"),
            "SELECT * FROM t_user WHERE id = 42 AND status = 'active'"
        );
    }

    #[test]
    fn restore_quotes_the_eight_types_only() {
        let pending = Pending {
            sql: "SELECT ? ? ? ? ? ? ? ? ? ? ? ?".into(),
            ..Default::default()
        };
        let raw = "a(String), 1(Long), 2(Integer), true(Boolean), 1.5(BigDecimal), 3.25(Double), \
                   2026-01-02(LocalDate), 0(Date), 1(Timestamp), 10(BigInteger), null, x(CustomType)";
        let out = restore(&pending, raw);
        assert!(out.contains("'a'"));
        assert!(out.contains("'2026-01-02'"));
        assert!(out.contains("'0'"));
        assert!(out.contains("'1'"));
        assert!(out.contains("'1.5'"));
        assert!(out.contains("3.25"));
        assert!(out.contains("1 2 true"));
        assert!(out.contains("10"));
        assert!(out.contains("null"));
        assert!(out.ends_with("x"));
    }

    #[test]
    fn restore_escapes_single_quotes_and_skips_literal_question_marks() {
        let pending = Pending {
            sql: "SELECT '?' AS q, ? AS v FROM t WHERE note = 'it''s ?'".into(),
            ..Default::default()
        };
        let out = restore(&pending, "O'Brien(String)");
        assert_eq!(
            out,
            "SELECT '?' AS q, 'O''Brien' AS v FROM t WHERE note = 'it''s ?'"
        );
    }

    #[test]
    fn restore_leaves_extra_placeholders() {
        let pending = Pending { sql: "SELECT ?, ?".into(), ..Default::default() };
        assert_eq!(restore(&pending, "1(Long)"), "SELECT 1, ?");
        let pending2 = Pending { sql: "SELECT ?".into(), ..Default::default() };
        assert_eq!(restore(&pending2, "1(Long)"), "SELECT 1");
    }

    #[test]
    fn params_split_handles_parentheses_and_quotes() {
        let got = parse_params("1(Long), abc(String), null");
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], Param { value: "1".into(), ty: "Long".into() });
        assert_eq!(got[1], Param { value: "abc".into(), ty: "String".into() });
        assert_eq!(got[2], Param { value: "null".into(), ty: String::new() });

        let with_array = parse_params("[1, 2](Integer[]), x(String)");
        assert_eq!(with_array.len(), 2);
        assert_eq!(with_array[0].value, "[1, 2]");
        assert_eq!(with_array[0].ty, "Integer[]");
    }

    #[test]
    fn verb_detection() {
        assert_eq!(verb_of("select 1"), "SELECT");
        assert_eq!(verb_of("  INSERT INTO t VALUES (1)"), "INSERT");
        assert_eq!(verb_of("/* hint */ SELECT 1"), "SQL");
    }

    #[test]
    fn strip_ansi_removes_csi_and_controls_but_keeps_text() {
        let line = "\u{1b}[32mDEBUG\u{1b}[0;39m [Thread:main] \u{1b}[35mid: N/A\u{1b}[0m hello\u{1b}[31m";
        assert_eq!(strip_ansi(line), "DEBUG [Thread:main] id: N/A hello");
        // OSC 标题（BEL 结尾）与非 CSI 的 ESC 序列
        assert_eq!(strip_ansi("\u{1b}]0;title\u{07}ok\u{1b}(B"), "ok");
        assert_eq!(strip_ansi("a\tb\u{07}c"), "a\tbc");
        assert_eq!(strip_ansi("plain 文本"), "plain 文本");
    }

    #[test]
    fn restore_handles_parameters_ending_with_ansi_reset() {
        let pending = Pending {
            sql: "SELECT o FROM t WHERE a = (SELECT x FROM e WHERE code = ? LIMIT 1), ?)".into(),
            ..Default::default()
        };
        // 末尾的 ESC[0m 曾导致最后一个参数把 "(String)" 当值整段插入
        let raw = "ZZZ24112113000007(String), ZZZ24112113000007(String)\u{1b}[0m";
        assert_eq!(
            restore(&pending, raw),
            "SELECT o FROM t WHERE a = (SELECT x FROM e WHERE code = 'ZZZ24112113000007' LIMIT 1), 'ZZZ24112113000007')"
        );
    }

    #[test]
    fn unwrap_msg_wrapper_removes_marker_and_closing_bracket() {
        let line = "2026-12-25 INFO logger(Base.java:1) [msg:==>  Preparing: SELECT 1 WHERE a = ?] ";
        assert_eq!(
            unwrap_msg_wrapper(line),
            "2026-12-25 INFO logger(Base.java:1) ==>  Preparing: SELECT 1 WHERE a = ?"
        );
        // 没有包装的普通日志不动
        assert_eq!(unwrap_msg_wrapper("plain [x] line"), "plain [x] line");
        // 正文里本来就有 `]` 时只去掉最外层收尾的那个
        assert_eq!(
            unwrap_msg_wrapper("[msg:SELECT arr[1]]"),
            "SELECT arr[1]"
        );
    }

    #[test]
    fn format_breaks_clauses_and_conditions() {
        let sql = "SELECT id, name FROM t_user WHERE id = ? AND status = ? ORDER BY id DESC LIMIT 10";
        let pretty = format_sql(sql);
        let lines: Vec<&str> = pretty.lines().collect();
        assert_eq!(lines[0], "SELECT id, name");
        assert_eq!(lines[1], "FROM t_user");
        assert_eq!(lines[2], "WHERE id = ?");
        assert_eq!(lines[3], "  AND status = ?");
        assert_eq!(lines[4], "ORDER BY id DESC");
        assert_eq!(lines[5], "LIMIT 10");
    }

    #[test]
    fn format_preserves_string_literals_and_function_calls() {
        let sql = "SELECT COUNT(*), 'a  b' FROM t WHERE x IN (1, 2) AND name = 'O''K'";
        let pretty = format_sql(sql);
        assert!(pretty.contains("COUNT(*), 'a  b'"));
        assert!(pretty.contains("WHERE x IN (1, 2)"));
        assert!(pretty.contains("AND name = 'O''K'"));
    }

    #[test]
    fn format_join_and_semicolon() {
        let sql = "SELECT a.id FROM t_a a LEFT OUTER JOIN t_b b ON a.id = b.a_id WHERE a.id = 1;";
        let pretty = format_sql(sql);
        assert!(pretty.contains("\nFROM t_a a\n"));
        assert!(pretty.contains("\nLEFT OUTER JOIN t_b b ON a.id = b.a_id\n"));
        assert!(pretty.ends_with("WHERE a.id = 1;"));
    }

    #[test]
    fn format_is_idempotent_for_already_pretty_sql() {
        let sql = "SELECT id, name FROM t_user WHERE id = 1 AND status = 'ok'";
        let once = format_sql(sql);
        let twice = format_sql(&once);
        assert_eq!(once, twice);
    }

    #[test]
    fn entry_has_verb_and_pretty() {
        let e = Entry::new(1, "prefix".into(), "SELECT 1 FROM t WHERE a = 1".into(), 99);
        assert_eq!(e.verb, "SELECT");
        assert!(e.pretty.contains('\n'));
        assert_eq!(e.time, 99);
    }
}
