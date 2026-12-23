//! Conservative SQL lexer and wire-batch classifier for MVCC read/write routing.
//!
//! Safety invariant: a batch is classified as [`BatchClass::ReadOnly`] ONLY when
//! every statement in the batch is positively proven to be a pure, non-locking
//! read. Anything ambiguous or mutating is routed to the Primary writer (and the
//! Read-Snapshot session additionally enforces `default_transaction_read_only = on`
//! with transparent retry on `SQLSTATE 25006`).

use std::collections::HashMap;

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
    ReadOnly,
    /// Needs the Primary write lease (DML, DDL, `FOR UPDATE`/`FOR SHARE`, sequences, locks, etc.).
    WriteOrLock {
        nowait: bool,
        starts_tx: bool,
        /// Session-level `SET lock_timeout` / `RESET lock_timeout` / `DISCARD ALL`.
        lock_timeout: Option<Option<u64>>,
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
    };
    if request.is_empty() {
        return fallback;
    }

    let mut rest = request;
    let mut last_tag = 0u8;
    let mut is_simple = false;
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
            b'D' | b'E' | b'C' | b'S' => {}
            // Flush ('H'), CopyData/Done/Fail ('d'/'c'/'f'), FunctionCall ('F'), etc.
            _ => return fallback,
        }
    }

    if !matches!(last_tag, b'Q' | b'S') {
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

    if stmts.is_empty() {
        return BatchClass::ReadOnly;
    }

    if stmts.len() == 1 {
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

    if stmts.iter().all(|(_, toks)| is_pure_read_stmt(toks)) {
        return BatchClass::ReadOnly;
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
    }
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
    true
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
        assert_eq!(classify_simple("SELECT 1"), BatchClass::ReadOnly);
        assert_eq!(
            classify_simple(
                "SELECT \"id\", \"update\", \"for\" FROM \"public\".\"CreditCard\" WHERE note = 'FOR UPDATE'"
            ),
            BatchClass::ReadOnly
        );
        assert_eq!(
            classify_simple("WITH c AS (SELECT 1 AS n) SELECT * FROM c"),
            BatchClass::ReadOnly
        );
        assert_eq!(
            classify_simple("SELECT substring('abcdef' FROM 1 FOR 3)"),
            BatchClass::ReadOnly
        );

        assert_eq!(
            classify_simple("SELECT * FROM cards WHERE id = 1 FOR UPDATE"),
            BatchClass::WriteOrLock {
                nowait: false,
                starts_tx: false,
                lock_timeout: None
            }
        );
        assert_eq!(
            classify_simple("SELECT * FROM cards WHERE id = 1 FOR UPDATE NOWAIT"),
            BatchClass::WriteOrLock {
                nowait: true,
                starts_tx: false,
                lock_timeout: None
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
            }
        );
        assert_eq!(
            classify_simple("RESET lock_timeout"),
            BatchClass::WriteOrLock {
                nowait: false,
                starts_tx: false,
                lock_timeout: Some(None),
            }
        );
    }
}
