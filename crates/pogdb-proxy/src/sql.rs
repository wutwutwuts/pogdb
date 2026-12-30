//! Conservative SQL lexer and wire-batch classifier for MVCC read/write routing.
//!
//! Safety invariant: a batch is classified as [`BatchClass::ReadOnly`] ONLY when
//! every statement in the batch is positively proven to be a pure, non-locking
//! read. Anything ambiguous or mutating is routed to the Primary writer (and the
//! Read-Snapshot session additionally enforces `default_transaction_read_only = on`
//! with transparent retry on `SQLSTATE 25006`).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::OnceLock;

use crate::session::{split_frames, statement_name};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchClass {
    /// Single-statement `BEGIN` / `START TRANSACTION`.
    Begin { sql: String, is_simple: bool },
    /// Single-statement `COMMIT` / `END`.
    Commit { is_simple: bool },
    /// Single-statement `ROLLBACK` / `ABORT` (not `ROLLBACK TO SAVEPOINT`).
    Rollback { is_simple: bool },
    /// Single-statement `SET LOCAL ...` / `SET TRANSACTION ...`.
    SetLocal {
        sql: String,
        /// `Some(Some(ms))` sets a nonzero lock timeout; `Some(None)` disables (`0`/`DEFAULT`).
        lock_timeout: Option<Option<u64>>,
        is_simple: bool,
    },
    /// Every statement in the batch is a pure non-locking read (or statement `Close`/`Sync`).
    ReadOnly {
        /// The result depends on the surrounding transaction (`now()`, cursors).
        needs_tx: bool,
    },
    /// Needs the Primary write lease (DML, DDL, `FOR UPDATE`/`FOR SHARE`, sequences, locks, etc.).
    WriteOrLock {
        nowait: bool,
        starts_tx: bool,
        /// Session-level `SET lock_timeout` / `RESET lock_timeout` / `DISCARD ALL`.
        lock_timeout: Option<Option<u64>>,
        /// May change session settings, directly or inside a function.
        session: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// Unquoted SQL keyword/identifier, normalized to ASCII uppercase.
    Word(String),
    /// Double-quoted identifier (`"Update"`), never treated as a SQL keyword.
    QuotedIdent(String),
    /// Single-quoted or dollar-quoted string literal (`'150ms'`).
    Literal(String),
    /// `=` or other single punctuation relevant to `SET`.
    Punct(char),
}

/// Classify a framed Postgres v3 frontend batch (`Q` or extended-protocol frames).
pub fn classify_batch(request: &[u8], saved_plans: &HashMap<Vec<u8>, Vec<u8>>) -> BatchClass {
    let fallback = BatchClass::WriteOrLock {
        nowait: false,
        starts_tx: false,
        lock_timeout: None,
        session: true,
    };
    if request.is_empty() {
        return fallback;
    }

    let mut rest = request;
    let mut last_tag = 0u8;
    let mut is_simple = false;
    let mut needs_tx = false;
    let mut flush = false;
    let mut batch_plans: HashMap<&[u8], &str> = HashMap::new();
    let mut sql_chunks: Vec<&str> = Vec::new();

    while !rest.is_empty() {
        if rest.len() < 5 {
            return fallback;
        }
        let tag = rest[0];
        let len = u32::from_be_bytes([rest[1], rest[2], rest[3], rest[4]]) as usize;
        if len < 4 || len >= rest.len() {
            return fallback;
        }
        let payload = &rest[5..1 + len];
        rest = &rest[1 + len..];
        last_tag = tag;

        match tag {
            b'Q' => {
                is_simple = true;
                let raw = payload.split(|b| *b == 0).next().unwrap_or_default();
                let Ok(sql) = std::str::from_utf8(raw) else {
                    return fallback;
                };
                sql_chunks.push(sql);
            }
            b'P' => {
                let Some(nul) = payload.iter().position(|b| *b == 0) else {
                    return fallback;
                };
                let name = &payload[..nul];
                let after = &payload[nul + 1..];
                let raw_sql = after.split(|b| *b == 0).next().unwrap_or_default();
                let Ok(sql) = std::str::from_utf8(raw_sql) else {
                    return fallback;
                };
                batch_plans.insert(name, sql);
                sql_chunks.push(sql);
            }
            b'B' => {
                // Bind: portal\0 stmt_name\0 ...
                let Some(p_end) = payload.iter().position(|b| *b == 0) else {
                    return fallback;
                };
                // A named portal can be fetched again until the transaction ends.
                needs_tx |= p_end > 0;
                let after_portal = &payload[p_end + 1..];
                let Some(s_end) = after_portal.iter().position(|b| *b == 0) else {
                    return fallback;
                };
                let stmt_name = &after_portal[..s_end];
                if !batch_plans.contains_key(stmt_name) {
                    let Some(saved_frame) = saved_plans.get(stmt_name) else {
                        return fallback;
                    };
                    let Some(sql) = extract_parse_sql(saved_frame) else {
                        return fallback;
                    };
                    sql_chunks.push(sql);
                }
            }
            // Execute with a row limit leaves the portal open for more rows.
            b'E' => needs_tx |= !payload.ends_with(&[0; 4]),
            // The engine must keep its state until the matching Sync.
            b'H' => flush = true,
            b'D' | b'C' | b'S' | b'd' | b'c' | b'f' => {}
            // FunctionCall ('F'), etc.
            _ => return fallback,
        }
    }

    if !matches!(last_tag, b'Q' | b'S' | b'H' | b'c' | b'f') {
        return fallback;
    }

    let mut stmts: Vec<(String, Vec<Token>)> = Vec::new();
    for chunk in sql_chunks {
        for (raw_stmt, toks) in lex_statements(chunk) {
            if !toks.is_empty() {
                stmts.push((raw_stmt, toks));
            }
        }
    }

    if stmts.is_empty() && !flush {
        return BatchClass::ReadOnly { needs_tx };
    }

    if stmts.len() == 1 && !flush {
        let (raw_sql, toks) = &stmts[0];
        if is_begin_stmt(toks) {
            return BatchClass::Begin {
                sql: raw_sql.trim().to_owned(),
                is_simple,
            };
        }
        if is_commit_stmt(toks) {
            return BatchClass::Commit { is_simple };
        }
        if is_rollback_stmt(toks) {
            return BatchClass::Rollback { is_simple };
        }
        if is_set_local_stmt(toks) {
            return BatchClass::SetLocal {
                sql: raw_sql.trim().to_owned(),
                lock_timeout: parse_set_lock_timeout(toks, true),
                is_simple,
            };
        }
    }

    if !flush && stmts.iter().all(|(_, toks)| is_pure_read_stmt(toks)) {
        needs_tx |= stmts.iter().any(|(_, toks)| reads_transaction_state(toks));
        return BatchClass::ReadOnly { needs_tx };
    }

    let mut nowait = false;
    let mut starts_tx = false;
    let mut lock_timeout = None;
    for (_, toks) in &stmts {
        if is_begin_stmt(toks) {
            starts_tx = true;
        }
        if toks
            .iter()
            .any(|t| matches!(t, Token::Word(w) if w == "NOWAIT"))
        {
            nowait = true;
        }
        if let Some(lt) = parse_set_lock_timeout(toks, false) {
            lock_timeout = Some(lt);
        }
    }

    BatchClass::WriteOrLock {
        nowait,
        starts_tx,
        lock_timeout,
        session: stmts.iter().any(|(_, toks)| may_change_session(toks)),
    }
}

/// Functions without side effects and keywords that may precede `(`.
/// Generated from `pg_proc` and `pg_get_keywords()` of the bundled PostgreSQL.
fn is_pure_call(name: &str) -> bool {
    static NAMES: OnceLock<HashSet<&str>> = OnceLock::new();
    NAMES
        .get_or_init(|| include_str!("sql/pure_calls.txt").lines().collect())
        .contains(name)
}

/// True if the statement calls anything not known to be free of side effects.
fn has_unknown_call(toks: &[Token]) -> bool {
    toks.iter().enumerate().any(|(i, tok)| {
        if toks.get(i + 1) != Some(&Token::Punct('(')) {
            return false;
        }
        // Walk back to the start of a qualified name.
        let mut start = i;
        while start >= 2 && toks[start - 1] == Token::Punct('.') {
            start -= 2;
        }
        let (name, unquoted) = match tok {
            Token::Word(w) => (w.as_str(), true),
            Token::QuotedIdent(q) => (q.as_str(), false),
            _ => return false,
        };
        // `INSERT INTO t (...)` and `AS t (...)` are not calls.
        if start > 0 && (is_word(&toks[start - 1], "INTO") || is_word(&toks[start - 1], "AS")) {
            return false;
        }
        let system = start == i
            || (start + 2 == i
                && match &toks[start] {
                    Token::Word(w) => w == "PG_CATALOG",
                    Token::QuotedIdent(q) => q == "pg_catalog",
                    _ => false,
                });
        !(unquoted && system && is_pure_call(name))
    })
}

fn may_change_session(toks: &[Token]) -> bool {
    let Some(Token::Word(first)) = toks.first() else {
        return true;
    };
    match first.as_str() {
        "SET" | "RESET" | "DISCARD" | "DO" | "CALL" | "EXECUTE" => true,
        "SELECT" | "WITH" | "VALUES" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "EXPLAIN" => {
            has_unknown_call(toks)
        }
        _ => false,
    }
}

fn reads_transaction_state(toks: &[Token]) -> bool {
    toks.iter().any(|tok| match tok {
        Token::Word(w) => matches!(
            w.as_str(),
            "NOW"
                | "AGE"
                | "CURRENT_TIMESTAMP"
                | "CURRENT_DATE"
                | "CURRENT_TIME"
                | "LOCALTIME"
                | "LOCALTIMESTAMP"
                | "TRANSACTION_TIMESTAMP"
                | "PG_CURRENT_SNAPSHOT"
                | "TXID_CURRENT_SNAPSHOT"
        ),
        Token::Literal(l) => ["now", "today", "tomorrow", "yesterday"]
            .iter()
            .any(|word| l.trim().eq_ignore_ascii_case(word)),
        _ => false,
    })
}

fn frame_sql(frame: &[u8]) -> Option<&str> {
    let raw = match frame[0] {
        b'Q' => frame[5..].split(|b| *b == 0).next()?,
        _ => return extract_parse_sql(frame),
    };
    std::str::from_utf8(raw).ok()
}

/// Name of the statement removed by a single `DEALLOCATE name`.
pub(crate) fn deallocated(request: &[u8]) -> Option<Vec<u8>> {
    if request.len() > 1024 {
        return None;
    }
    let frames = split_frames(request).ok()?;
    let sql = frames.iter().find_map(|frame| frame_sql(frame))?;
    let stmts = lex_statements(sql);
    let [(_, toks)] = stmts.as_slice() else {
        return None;
    };
    let name = match toks.as_slice() {
        [first, name] if is_word(first, "DEALLOCATE") => name,
        [first, second, name] if is_word(first, "DEALLOCATE") && is_word(second, "PREPARE") => name,
        _ => return None,
    };
    match name {
        Token::Word(w) if w != "ALL" => Some(w.to_ascii_lowercase().into_bytes()),
        Token::QuotedIdent(q) => Some(q.clone().into_bytes()),
        _ => None,
    }
}

/// `app.tenant` style names, which PostgreSQL accepts but never lists.
fn custom_name(raw: &str) -> Option<String> {
    let valid = raw.len() <= 128
        && raw.contains('.')
        && raw.split('.').all(|part| {
            part.bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        });
    valid.then(|| raw.to_ascii_lowercase())
}

/// Collect custom setting names used by `SET a.b` and `set_config('a.b', ...)`.
pub(crate) fn custom_settings(
    request: &[u8],
    plans: &HashMap<Vec<u8>, Vec<u8>>,
    names: &mut BTreeSet<String>,
) {
    let Ok(frames) = split_frames(request) else {
        return;
    };
    for frame in frames {
        let sql = match frame[0] {
            b'Q' | b'P' => frame_sql(frame),
            b'B' => {
                names.extend(bind_values(frame).filter_map(custom_name));
                statement_name(frame)
                    .and_then(|name| plans.get(name))
                    .and_then(|saved| extract_parse_sql(saved))
            }
            _ => None,
        };
        for (_, toks) in sql.map(lex_statements).unwrap_or_default() {
            for tok in &toks {
                if let Token::Literal(l) = tok {
                    names.extend(custom_name(l));
                }
            }
            if toks.first().is_some_and(|t| is_word(t, "SET")) {
                let scoped = toks
                    .get(1)
                    .is_some_and(|t| is_word(t, "SESSION") || is_word(t, "LOCAL"));
                let name: String = toks[1 + scoped as usize..]
                    .iter()
                    .map_while(|tok| match tok {
                        Token::Punct('=') => None,
                        Token::Word(w) if w == "TO" => None,
                        Token::Word(w) | Token::QuotedIdent(w) => Some(w.as_str()),
                        Token::Punct('.') => Some("."),
                        _ => None,
                    })
                    .collect();
                names.extend(custom_name(&name));
            }
        }
    }
}

/// Text-looking parameter values of a Bind frame.
fn bind_values(frame: &[u8]) -> impl Iterator<Item = &str> {
    let mut rest = &frame[5..];
    let mut count = 0;
    for _ in 0..2 {
        let end = rest
            .iter()
            .position(|b| *b == 0)
            .map_or(rest.len(), |n| n + 1);
        rest = &rest[end..];
    }
    let short = |rest: &mut &[u8]| {
        let (head, tail) = rest.split_at_checked(2)?;
        *rest = tail;
        Some(u16::from_be_bytes([head[0], head[1]]) as usize)
    };
    if let Some(formats) = short(&mut rest) {
        rest = rest.get(formats * 2..).unwrap_or_default();
        count = short(&mut rest).unwrap_or(0);
    }
    (0..count).filter_map(move |_| {
        let (head, tail) = rest.split_at_checked(4)?;
        let len = i32::from_be_bytes(head.try_into().ok()?).max(0) as usize;
        let (value, tail) = tail.split_at_checked(len)?;
        rest = tail;
        std::str::from_utf8(value).ok()
    })
}

/// A batch that starts `COPY ... FROM STDIN`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CopyIn {
    /// 0 for text, 1 for binary.
    pub format: u8,
    /// Replies that precede CopyInResponse in the extended protocol.
    pub prelude: Vec<u8>,
}

/// PGlite reads COPY data inside one call, so the gateway must collect the data
/// before it runs the statement.
pub(crate) fn copy_in(request: &[u8], plans: &HashMap<Vec<u8>, Vec<u8>>) -> Option<CopyIn> {
    let frames = split_frames(request).ok()?;
    let mut parsed: HashMap<&[u8], &[u8]> = HashMap::new();
    let mut prelude = Vec::new();
    let mut sql = None;
    for frame in &frames {
        match frame[0] {
            b'Q' => sql = frame_sql(frame),
            b'P' => {
                parsed.insert(statement_name(frame)?, frame);
                prelude.extend_from_slice(b"1\0\0\0\x04");
            }
            b'B' => {
                let name = statement_name(frame)?;
                let saved = parsed
                    .get(name)
                    .copied()
                    .or_else(|| plans.get(name).map(Vec::as_slice))?;
                sql = extract_parse_sql(saved);
                prelude.extend_from_slice(b"2\0\0\0\x04");
            }
            b'D' => {
                if frame.get(5) == Some(&b'S') {
                    prelude.extend_from_slice(b"t\0\0\0\x06\0\0");
                }
                prelude.extend_from_slice(b"n\0\0\0\x04");
            }
            b'E' | b'S' => {}
            _ => return None,
        }
    }
    // A Parse without Execute only prepares the statement.
    if !frames.iter().any(|frame| matches!(frame[0], b'Q' | b'E')) {
        return None;
    }
    lex_statements(sql?).iter().find_map(|(_, toks)| {
        if !toks.first().is_some_and(|t| is_word(t, "COPY")) {
            return None;
        }
        let stdin = toks
            .windows(2)
            .position(|w| is_word(&w[0], "FROM") && is_word(&w[1], "STDIN"))?;
        let binary = toks[stdin..].iter().any(|t| match t {
            Token::Word(w) | Token::Literal(w) => w.eq_ignore_ascii_case("binary"),
            _ => false,
        });
        Some(CopyIn {
            format: binary as u8,
            prelude: prelude.clone(),
        })
    })
}

fn extract_parse_sql(frame: &[u8]) -> Option<&str> {
    if frame.len() < 6 || frame[0] != b'P' {
        return None;
    }
    let payload = &frame[5..];
    let nul = payload.iter().position(|b| *b == 0)?;
    let after = &payload[nul + 1..];
    let raw_sql = after.split(|b| *b == 0).next()?;
    std::str::from_utf8(raw_sql).ok()
}

fn is_word(tok: &Token, expected: &str) -> bool {
    matches!(tok, Token::Word(w) if w == expected)
}

fn words_only(toks: &[Token]) -> Option<Vec<&str>> {
    let mut out = Vec::with_capacity(toks.len());
    for t in toks {
        match t {
            Token::Word(w) => out.push(w.as_str()),
            _ => return None,
        }
    }
    Some(out)
}

fn is_begin_stmt(toks: &[Token]) -> bool {
    let first = toks.first();
    if first.is_some_and(|t| is_word(t, "BEGIN")) {
        return true;
    }
    toks.len() >= 2 && is_word(&toks[0], "START") && is_word(&toks[1], "TRANSACTION")
}

fn is_commit_stmt(toks: &[Token]) -> bool {
    let Some(w) = words_only(toks) else {
        return false;
    };
    matches!(
        w.as_slice(),
        ["COMMIT"]
            | ["COMMIT", "TRANSACTION"]
            | ["COMMIT", "WORK"]
            | ["END"]
            | ["END", "TRANSACTION"]
            | ["END", "WORK"]
    )
}

fn is_rollback_stmt(toks: &[Token]) -> bool {
    let Some(w) = words_only(toks) else {
        return false;
    };
    matches!(
        w.as_slice(),
        ["ROLLBACK"]
            | ["ROLLBACK", "TRANSACTION"]
            | ["ROLLBACK", "WORK"]
            | ["ABORT"]
            | ["ABORT", "TRANSACTION"]
            | ["ABORT", "WORK"]
    )
}

fn is_set_local_stmt(toks: &[Token]) -> bool {
    toks.len() >= 3
        && is_word(&toks[0], "SET")
        && (is_word(&toks[1], "LOCAL") || is_word(&toks[1], "TRANSACTION"))
}

fn parse_set_lock_timeout(toks: &[Token], allow_local: bool) -> Option<Option<u64>> {
    if toks.is_empty() {
        return None;
    }
    if is_word(&toks[0], "DISCARD") && toks.get(1).is_some_and(|t| is_word(t, "ALL")) {
        return Some(None);
    }
    if is_word(&toks[0], "RESET") {
        if let Some(t1) = toks.get(1)
            && (is_word(t1, "LOCK_TIMEOUT") || is_word(t1, "ALL"))
        {
            return Some(None);
        }
        return None;
    }
    if !is_word(&toks[0], "SET") {
        return None;
    }
    let mut idx = 1;
    if let Some(t1) = toks.get(1) {
        if is_word(t1, "LOCAL") {
            if !allow_local {
                return None;
            }
            idx = 2;
        } else if is_word(t1, "SESSION") {
            idx = 2;
        }
    }
    let name_matches = match toks.get(idx) {
        Some(Token::Word(w)) => w == "LOCK_TIMEOUT",
        Some(Token::QuotedIdent(q)) => q.eq_ignore_ascii_case("lock_timeout"),
        _ => false,
    };
    if !name_matches {
        return None;
    }
    idx += 1;
    if let Some(sep) = toks.get(idx)
        && (matches!(sep, Token::Punct('=')) || is_word(sep, "TO"))
    {
        idx += 1;
    }
    let raw_val = match toks.get(idx) {
        Some(Token::Literal(s) | Token::Word(s) | Token::QuotedIdent(s)) => s.as_str(),
        _ => return None,
    };
    if raw_val.eq_ignore_ascii_case("DEFAULT") {
        return Some(None);
    }
    let ms = parse_pg_duration_ms(raw_val)?;
    Some((ms > 0).then_some(ms))
}

pub fn parse_pg_duration_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let num: u64 = s[..split].parse().ok()?;
    let unit = s[split..].trim().to_ascii_lowercase();
    let ms = match unit.as_str() {
        "" | "ms" => num,
        "us" => num / 1000,
        "s" => num.saturating_mul(1000),
        "min" => num.saturating_mul(60_000),
        "h" => num.saturating_mul(3_600_000),
        "d" => num.saturating_mul(86_400_000),
        _ => return None,
    };
    Some(ms)
}

fn is_pure_read_stmt(toks: &[Token]) -> bool {
    let Some(Token::Word(first)) = toks.first() else {
        return false;
    };
    if !matches!(
        first.as_str(),
        "SELECT" | "VALUES" | "SHOW" | "EXPLAIN" | "WITH"
    ) {
        return false;
    }

    // The replica reports itself as read only.
    let asks_read_only = |tok: &Token| matches!(tok, Token::Literal(l) if l.to_ascii_lowercase().contains("read_only"));
    if toks.iter().any(asks_read_only) {
        return false;
    }
    for (i, tok) in toks.iter().enumerate() {
        let Token::Word(w) = tok else {
            continue;
        };
        if matches!(
            w.as_str(),
            "INSERT"
                | "UPDATE"
                | "DELETE"
                | "MERGE"
                | "CREATE"
                | "ALTER"
                | "DROP"
                | "TRUNCATE"
                | "COPY"
                | "LOCK"
                | "GRANT"
                | "REVOKE"
                | "VACUUM"
                | "ANALYZE"
                | "CLUSTER"
                | "REINDEX"
                | "REFRESH"
                | "CALL"
                | "DO"
                | "LISTEN"
                | "NOTIFY"
                | "UNLISTEN"
                | "SET"
                | "RESET"
                | "DISCARD"
                | "SAVEPOINT"
                | "RELEASE"
                | "PREPARE"
                | "EXECUTE"
                | "DEALLOCATE"
                | "INTO"
                | "NEXTVAL"
                | "SETVAL"
                | "CURRVAL"
                | "LASTVAL"
                | "TRANSACTION_READ_ONLY"
                | "DEFAULT_TRANSACTION_READ_ONLY"
                | "PG_PREPARED_STATEMENTS"
                | "PG_CURSORS"
        ) {
            return false;
        }
        if w.starts_with("PG_ADVISORY_")
            || w.starts_with("PG_TRY_ADVISORY_")
            || w.starts_with("PG_TERMINATE_")
            || w.starts_with("PG_CANCEL_")
            || w.starts_with("LO_")
        {
            return false;
        }
        // Row-level locking clauses: FOR UPDATE / FOR NO KEY UPDATE / FOR SHARE / FOR KEY SHARE.
        if w == "FOR"
            && let Some(Token::Word(next)) = toks.get(i + 1)
            && matches!(next.as_str(), "UPDATE" | "SHARE" | "NO" | "KEY")
        {
            return false;
        }
    }
    !has_unknown_call(toks)
}

fn lex_statements(sql: &str) -> Vec<(String, Vec<Token>)> {
    let mut stmt_start = 0;
    let mut tokens = Vec::new();
    let mut out = Vec::new();
    scan(sql, |start, end, token| {
        if token == Token::Punct(';') {
            out.push((
                sql[stmt_start..start].to_owned(),
                std::mem::take(&mut tokens),
            ));
            stmt_start = end;
        } else {
            tokens.push(token);
        }
    });
    if !tokens.is_empty() {
        out.push((sql[stmt_start..].to_owned(), tokens));
    }
    out
}

pub(crate) mod logical;

fn scan(sql: &str, mut emit: impl FnMut(usize, usize, Token)) {
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        let b = bytes[i];
        // Whitespace
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Line comment `-- ...`
        if b == b'-' && bytes.get(i + 1) == Some(&b'-') {
            i += 2;
            while i < len && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        // Nested block comment `/* ... */`
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        let start = i;
        // Escape string literal E'...' or standard '...'
        if b == b'\'' || ((b == b'e' || b == b'E') && bytes.get(i + 1) == Some(&b'\'')) {
            let escaped = b != b'\'';
            if escaped {
                i += 1;
            }
            i += 1; // skip opening '
            let mut lit = String::new();
            while i < len {
                if escaped && bytes[i] == b'\\' {
                    i += 1;
                    if i < len {
                        let ch = sql[i..].chars().next().unwrap();
                        lit.push(ch);
                        i += ch.len_utf8();
                    }
                    continue;
                }
                if bytes[i] == b'\'' {
                    if bytes.get(i + 1) == Some(&b'\'') {
                        lit.push('\'');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                let ch = sql[i..].chars().next().unwrap_or('\0');
                lit.push(ch);
                i += ch.len_utf8();
            }
            emit(start, i, Token::Literal(lit));
            continue;
        }
        // Double-quoted identifier "..."
        if b == b'"' {
            i += 1;
            let mut ident = String::new();
            while i < len {
                if bytes[i] == b'"' {
                    if bytes.get(i + 1) == Some(&b'"') {
                        ident.push('"');
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                let ch = sql[i..].chars().next().unwrap_or('\0');
                ident.push(ch);
                i += ch.len_utf8();
            }
            emit(start, i, Token::QuotedIdent(ident));
            continue;
        }
        // Dollar-quoted string `$tag$...$tag$` (not `$1` parameter!)
        if b == b'$'
            && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit)
            && let Some(tag_end) = find_dollar_tag(&bytes[i..])
        {
            let tag = &sql[i..i + tag_end];
            i += tag_end;
            if let Some(close_rel) = sql[i..].find(tag) {
                let lit = sql[i..i + close_rel].to_owned();
                i += close_rel + tag.len();
                emit(start, i, Token::Literal(lit));
            } else {
                let lit = sql[i..].to_owned();
                i = len;
                emit(start, i, Token::Literal(lit));
            }
            continue;
        }
        // Word / keyword / parameter ($1) / number
        if !b.is_ascii() || b.is_ascii_alphanumeric() || b == b'_' || b == b'$' {
            let start = i;
            i += 1;
            while i < len
                && (!bytes[i].is_ascii()
                    || bytes[i].is_ascii_alphanumeric()
                    || bytes[i] == b'_'
                    || bytes[i] == b'$')
            {
                i += 1;
            }
            emit(start, i, Token::Word(sql[start..i].to_ascii_uppercase()));
            continue;
        }
        // Single-char punctuation
        let ch = sql[i..].chars().next().unwrap_or('\0');
        i += ch.len_utf8();
        emit(start, i, Token::Punct(ch));
    }
}

fn find_dollar_tag(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'$') {
        return None;
    }
    let mut j = 1usize;
    while j < bytes.len() {
        let c = bytes[j];
        if c == b'$' {
            return Some(j + 1);
        }
        if c.is_ascii() && !(c.is_ascii_alphanumeric() || c == b'_') {
            return None;
        }
        j += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pogdb_runtime::engine::encode_simple_query;

    const READ: BatchClass = BatchClass::ReadOnly { needs_tx: false };

    fn classify_simple(sql: &str) -> BatchClass {
        classify_batch(&encode_simple_query(sql), &HashMap::new())
    }

    #[test]
    fn classifies_tx_control_and_savepoints() {
        assert_eq!(
            classify_simple("BEGIN"),
            BatchClass::Begin {
                sql: "BEGIN".into(),
                is_simple: true
            }
        );
        assert_eq!(
            classify_simple("start transaction isolation level read committed;"),
            BatchClass::Begin {
                sql: "start transaction isolation level read committed".into(),
                is_simple: true
            }
        );
        assert_eq!(
            classify_simple("COMMIT"),
            BatchClass::Commit { is_simple: true }
        );
        assert_eq!(
            classify_simple("ROLLBACK"),
            BatchClass::Rollback { is_simple: true }
        );
        // ROLLBACK TO SAVEPOINT must NOT be treated as top-level ROLLBACK.
        assert!(matches!(
            classify_simple("ROLLBACK TO SAVEPOINT sp1"),
            BatchClass::WriteOrLock { .. }
        ));
    }

    #[test]
    fn classifies_reads_vs_row_locks_and_writes() {
        assert_eq!(classify_simple("SELECT 1"), READ);
        assert_eq!(
            classify_simple(
                "SELECT \"id\", \"update\", \"for\" FROM \"public\".\"CreditCard\" WHERE note = 'FOR UPDATE'"
            ),
            READ
        );
        assert_eq!(
            classify_simple("WITH c AS (SELECT 1 AS n) SELECT * FROM c"),
            READ
        );
        assert_eq!(
            classify_simple("SELECT substring('abcdef' FROM 1 FOR 3)"),
            READ
        );

        assert_eq!(
            classify_simple("SELECT * FROM cards WHERE id = 1 FOR UPDATE"),
            BatchClass::WriteOrLock {
                nowait: false,
                starts_tx: false,
                lock_timeout: None,
                session: false,
            }
        );
        assert_eq!(
            classify_simple("SELECT * FROM cards WHERE id = 1 FOR UPDATE NOWAIT"),
            BatchClass::WriteOrLock {
                nowait: true,
                starts_tx: false,
                lock_timeout: None,
                session: false,
            }
        );
        assert!(matches!(
            classify_simple("SELECT * FROM cards FOR NO KEY UPDATE"),
            BatchClass::WriteOrLock { .. }
        ));
        assert!(matches!(
            classify_simple("WITH ins AS (INSERT INTO t VALUES (1) RETURNING *) SELECT * FROM ins"),
            BatchClass::WriteOrLock { .. }
        ));
        assert!(matches!(
            classify_simple("SELECT nextval('cards_id_seq')"),
            BatchClass::WriteOrLock { .. }
        ));
        assert!(matches!(
            classify_simple("SELECT pg_advisory_xact_lock(42)"),
            BatchClass::WriteOrLock { .. }
        ));
    }

    #[test]
    fn unknown_calls_never_count_as_reads() {
        for sql in [
            "SELECT count(*), coalesce(max(n), 0) FROM t WHERE id IN (1, 2)",
            "SELECT pg_catalog.format_type(1, NULL)",
            "SELECT row_number() OVER (PARTITION BY a) FROM f AS f(a, b)",
            "SELECT CAST(a AS numeric(10,2)), gen_random_uuid() FROM t",
        ] {
            assert_eq!(classify_simple(sql), READ, "{sql}");
        }
        for sql in [
            "SELECT add_user('x')",
            "SELECT app.count(1)",
            "SELECT \"count\"(1)",
            "SELECT set_config('app.x', '1', false)",
            "SELECT current_setting('transaction_read_only')",
        ] {
            assert!(
                matches!(classify_simple(sql), BatchClass::WriteOrLock { .. }),
                "{sql}"
            );
        }
        assert_eq!(
            classify_simple("SELECT now()"),
            BatchClass::ReadOnly { needs_tx: true }
        );
        for (sql, expected) in [
            ("INSERT INTO app.t (a, b) VALUES (1, lower('X'))", false),
            ("INSERT INTO t SELECT add_user('x')", true),
            ("CREATE TABLE t (id int)", false),
            ("DO $$ BEGIN END $$", true),
        ] {
            assert!(
                matches!(classify_simple(sql), BatchClass::WriteOrLock { session, .. } if session == expected),
                "{sql}"
            );
        }
    }

    #[test]
    fn collects_custom_settings() {
        let mut names = BTreeSet::new();
        for sql in [
            "SET app.tenant = 'a.b c'",
            "SET LOCAL \"request\".jwt TO x",
            "SELECT set_config('My.Name', 'v', false)",
            "SET search_path = app",
        ] {
            custom_settings(&encode_simple_query(sql), &HashMap::new(), &mut names);
        }
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["app.tenant", "my.name", "request.jwt"]
        );
    }

    #[test]
    fn detects_copy_from_stdin() {
        let copy =
            |sql: &str| copy_in(&encode_simple_query(sql), &HashMap::new()).map(|c| c.format);
        assert_eq!(copy("COPY foo(a, b) FROM STDIN;"), Some(0));
        assert_eq!(copy("copy foo\n  from\n stdin csv"), Some(0));
        assert_eq!(
            copy("BEGIN; COPY foo FROM STDIN WITH (FORMAT binary)"),
            Some(1)
        );
        assert_eq!(copy("COPY foo TO STDOUT"), None);
        assert_eq!(copy("SELECT 'copy x from stdin'"), None);
    }

    #[test]
    fn parses_lock_timeout_settings() {
        assert_eq!(
            classify_simple("SET LOCAL lock_timeout = '150ms'"),
            BatchClass::SetLocal {
                sql: "SET LOCAL lock_timeout = '150ms'".into(),
                lock_timeout: Some(Some(150)),
                is_simple: true,
            }
        );
        assert_eq!(
            classify_simple("SET lock_timeout = '2s'"),
            BatchClass::WriteOrLock {
                nowait: false,
                starts_tx: false,
                lock_timeout: Some(Some(2000)),
                session: true,
            }
        );
        assert_eq!(
            classify_simple("RESET lock_timeout"),
            BatchClass::WriteOrLock {
                nowait: false,
                starts_tx: false,
                lock_timeout: Some(None),
                session: true,
            }
        );
    }
}
