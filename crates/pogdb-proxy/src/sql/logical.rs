//! Expose logical names in client SQL, leaving the on-disk catalog untouched.
use super::{Token, scan};
use std::path::Path;

// Only Query and Parse contain SQL. Never interpret Bind values, statement
// names, parameter type OIDs or COPY data as SQL text.
pub(crate) fn rewrite(request: Vec<u8>, name: &str, user: &str, root: Option<&Path>) -> Vec<u8> {
    let mut offset = 0;
    let mut copied = 0;
    let mut out = Vec::new();
    while offset < request.len() {
        let frame = &request[offset..];
        if frame.len() < 5 {
            return request;
        }
        let len = u32::from_be_bytes(frame[1..5].try_into().unwrap()) as usize;
        if len < 4 || len >= frame.len() {
            return request;
        }
        let payload = &frame[5..=len];
        let sql = match frame[0] {
            b'Q' => Some(payload),
            b'P' => payload
                .iter()
                .position(|b| *b == 0)
                .map(|i| &payload[i + 1..]),
            _ => None,
        };
        if let Some(sql) = sql
            && let Some(n) = sql.iter().position(|b| *b == 0)
            && let Ok(text) = std::str::from_utf8(&sql[..n])
            && let Some(replacement) = logical_sql(text, name, user, root)
        {
            let Ok(new_len) = u32::try_from(len - n + replacement.len()) else {
                return request;
            };
            out.extend_from_slice(&request[copied..=offset]);
            out.extend_from_slice(&new_len.to_be_bytes());
            out.extend_from_slice(&payload[..payload.len() - sql.len()]);
            out.extend_from_slice(replacement.as_bytes());
            copied = offset + 1 + len - sql.len() + n;
        }
        offset += len + 1;
    }
    if copied == 0 {
        return request;
    }
    out.extend_from_slice(&request[copied..]);
    out
}

fn literal(name: &str) -> String {
    format!("E'{}'", name.replace('\\', "\\\\").replace('\'', "''"))
}

fn catalog(name: &str, root: Option<&Path>) -> String {
    let mut names = root
        .and_then(|p| pogdb_workspace::list_clusters(p).ok())
        .unwrap_or_default();
    names.retain(|n| pogdb_workspace::validate_label(n).is_ok());
    names.retain(|n| n != "postgres");
    names.push(name.to_owned());
    names.sort();
    names.dedup();
    let values = names
        .iter()
        .map(|n| format!("({})", literal(n)))
        .collect::<Vec<_>>()
        .join(",");
    // Retain the physical OID for the connected database so local catalog
    // joins work. Other workspaces have no physical row in this engine.
    format!(
        "(SELECT (pg_catalog.jsonb_populate_record(d, pg_catalog.jsonb_build_object(
        'datname', w.n, 'oid', CASE WHEN w.n={} THEN d.oid
        ELSE (2147483648 + (pg_catalog.hashtext(w.n)::bigint & 2147483647))::oid END))).*
        FROM pg_catalog.pg_database d CROSS JOIN (VALUES {values}) w(n)
        WHERE d.datname='postgres')",
        literal(name)
    )
}

// PostgreSQL 18 view columns in ordinal order, from information_schema.columns.
// Project only non-null catalog names. Other fields keep their native types,
// privileges and planner pushdown (important for ORM introspection).
fn schema_view(view: &str, name: &str) -> Option<String> {
    let columns = include_str!("information_schema.txt")
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find(|(v, _)| *v == view)?
        .1;
    let fields = columns.split(',').map(|column| {
        let field = format!(r#"v."{column}""#);
        if column.ends_with("_catalog") || column == "catalog_name" {
            format!(r#"CASE WHEN {field} IS NOT NULL THEN {} END::information_schema.sql_identifier AS "{column}""#, literal(name))
        } else {
            field
        }
    }).collect::<Vec<_>>().join(",");
    Some(format!(
        r#"(SELECT {fields} FROM information_schema."{view}" v)"#
    ))
}

fn logical_sql(sql: &str, name: &str, user: &str, root: Option<&Path>) -> Option<String> {
    if user == "postgres"
        && !sql.as_bytes().windows(7).any(|w| {
            w.eq_ignore_ascii_case(b"current")
                || w.eq_ignore_ascii_case(b"pg_data")
                || w.eq_ignore_ascii_case(b"informa")
        })
    {
        return None;
    }
    let mut tokens = Vec::new();
    scan(sql, |start, end, token| tokens.push((start, end, token)));
    let word = |i: usize| match tokens.get(i).map(|t| &t.2) {
        Some(Token::Word(w)) => w.as_str(),
        Some(Token::Punct('.')) => ".",
        Some(Token::Punct('(')) => "(",
        Some(Token::Punct(')')) => ")",
        Some(Token::Punct(';')) => ";",
        Some(Token::QuotedIdent(w)) if w == "information_schema" => "INFORMATION_SCHEMA",
        Some(Token::QuotedIdent(w)) if w == "pg_catalog" => "PG_CATALOG",
        Some(Token::QuotedIdent(w)) if w == "pg_database" => "PG_DATABASE",
        Some(Token::QuotedIdent(w)) if w == "current_database" => "CURRENT_DATABASE",
        Some(Token::QuotedIdent(_)) => "quoted",
        _ => "",
    };
    let needs_alias = |next: usize| {
        matches!(
            word(next),
            "" | ";"
                | ")"
                | "WHERE"
                | "ORDER"
                | "GROUP"
                | "LIMIT"
                | "OFFSET"
                | "FETCH"
                | "HAVING"
                | "UNION"
                | "EXCEPT"
                | "INTERSECT"
                | "JOIN"
                | "INNER"
                | "LEFT"
                | "RIGHT"
                | "FULL"
                | "CROSS"
                | "ON"
                | "USING"
                | "FOR"
        )
    };
    let mut output = String::new();
    let mut copied = 0;
    let mut i = 0;
    let mut enabled = false;
    let mut cte = false;
    let mut catalog_sql = None;
    while i < tokens.len() {
        let prev = if i == 0 { ";" } else { word(i - 1) };
        if prev == ";" {
            cte = false;
            enabled = matches!(
                word(i),
                "SELECT"
                    | "WITH"
                    | "VALUES"
                    | "EXPLAIN"
                    | "PREPARE"
                    | "INSERT"
                    | "UPDATE"
                    | "DELETE"
                    | "("
            );
        }
        if word(i) == "PG_DATABASE" && word(i + 1) == "AS" && prev != "FROM" {
            cte = true;
        }
        if !enabled
            || (prev == "."
                && !(i >= 2 && word(i - 2) == "PG_CATALOG" && word(i) == "COL_DESCRIPTION"))
        {
            i += 1;
            continue;
        }
        // TypeORM builds a three-part regclass for col_description. The
        // regclass input function resolves the physical database internally.
        if name != "postgres" && word(i) == "COL_DESCRIPTION" && word(i + 1) == "(" {
            const CAST: &str = r#"('"' || table_catalog || '"."' || table_schema || '"."' || table_name || '"')::regclass"#;
            let mut pattern = Vec::new();
            scan(CAST, |_, _, t| pattern.push(t));
            let start = i + 2;
            if let Some(span) = tokens.get(start..start + pattern.len())
                && span.iter().map(|t| &t.2).eq(pattern.iter())
            {
                output.push_str(&sql[copied..span[0].0]);
                output.push_str(
                    "pg_catalog.format('%I.%I',table_schema,table_name)::pg_catalog.regclass",
                );
                copied = span.last().unwrap().1;
                i = start + span.len();
                continue;
            }
        }
        if name != "postgres"
            && matches!(prev, "FROM" | "JOIN")
            && word(i) == "INFORMATION_SCHEMA"
            && word(i + 1) == "."
        {
            let view = match tokens.get(i + 2).map(|t| &t.2) {
                Some(Token::Word(w)) => w.to_ascii_lowercase(),
                Some(Token::QuotedIdent(w)) => w.clone(),
                _ => String::new(),
            };
            if let Some(mut relation) = schema_view(&view, name) {
                if needs_alias(i + 3) {
                    relation.push_str(&format!(r#" AS "{view}""#));
                }
                output.push_str(&sql[copied..tokens[i].0]);
                output.push_str(&relation);
                copied = tokens[i + 2].1;
                i += 3;
                continue;
            }
        }
        let qualified = word(i) == "PG_CATALOG" && word(i + 1) == ".";
        let j = if qualified { i + 2 } else { i };
        let (last, replacement) = match word(j) {
            "CURRENT_DATABASE" if word(j + 1) == "(" && word(j + 2) == ")" => (
                j + 2,
                format!(
                    "(SELECT {}::pg_catalog.name AS current_database)",
                    literal(name)
                ),
            ),
            // Display the authenticated LAN identity or the local startup user.
            // Never change the engine role or persist identity in shared sessions.
            keyword @ ("CURRENT_USER" | "SESSION_USER" | "CURRENT_ROLE" | "USER")
                if user != "postgres" && !qualified && prev != "AS" =>
            {
                (
                    j,
                    format!(
                        "(SELECT {}::pg_catalog.name AS \"{}\")",
                        literal(user),
                        keyword.to_ascii_lowercase()
                    ),
                )
            }
            "CURRENT_CATALOG" if !qualified && prev != "AS" => (
                j,
                format!(
                    "(SELECT {}::pg_catalog.name AS current_catalog)",
                    literal(name)
                ),
            ),
            "PG_DATABASE" if matches!(prev, "FROM" | "JOIN") && (qualified || !cte) => {
                let mut relation = catalog_sql
                    .get_or_insert_with(|| catalog(name, root))
                    .clone();
                if needs_alias(j + 1) {
                    relation.push_str(" AS pg_database");
                }
                (j, relation)
            }
            _ => {
                i += 1;
                continue;
            }
        };
        output.push_str(&sql[copied..tokens[i].0]);
        output.push_str(&replacement);
        copied = tokens[last].1;
        i = last + 1;
    }
    if copied == 0 {
        return None;
    }
    output.push_str(&sql[copied..]);
    Some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pogdb_runtime::engine::encode_simple_query;

    #[test]
    fn leaves_non_code_and_other_schemas_intact() {
        let sql = r#"SELECT 'current_database()', E'current_catalog', $tag$FROM pg_database$tag$,
            "current_catalog", app.current_database(), my_current_database(), ชื่อcurrent_catalog
            /* current_catalog /* current_database() */ */ -- current_database()
            FROM app.pg_database"#;
        assert!(logical_sql(sql, "helpdesk", "postgres", None).is_none());
        let sql = "WITH pg_database AS (SELECT 1 AS x) SELECT * FROM pg_database";
        assert!(logical_sql(sql, "helpdesk", "postgres", None).is_none());
    }

    #[test]
    fn multiple_statements_keep_text_and_framing() {
        let sql = "SELECT current_database /* comment */ (); SELECT 'postgres', current_catalog";
        let query = encode_simple_query(sql);
        let rewritten = rewrite(query, "a'b", "postgres", None);
        let expected = "SELECT (SELECT E'a''b'::pg_catalog.name AS current_database); SELECT 'postgres', (SELECT E'a''b'::pg_catalog.name AS current_catalog)";
        assert_eq!(rewritten, encode_simple_query(expected));
    }

    #[test]
    fn identity_rewrite_preserves_quoted_tokens() {
        let sql = r#"SELECT 'current_user', "session_user", $$USER$$, x.user /* CURRENT_ROLE */"#;
        assert!(logical_sql(sql, "helpdesk", "dev", None).is_none());
        let sql = "SELECT session_user";
        let changed = logical_sql(sql, "helpdesk", "o'brien", None).unwrap();
        assert!(changed.contains("E'o''brien'"));
    }

    #[test]
    fn malformed_batches_are_not_partially_rewritten() {
        let mut request = encode_simple_query("select current_catalog");
        request.extend_from_slice(b"P\0\0\0\x10bad");
        assert_eq!(
            rewrite(request.clone(), "helpdesk", "postgres", None),
            request
        );
    }
}
