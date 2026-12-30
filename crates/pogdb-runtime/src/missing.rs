//! Functions that PGlite's side modules import but its main module does not
//! export.
//!
//! The character set converters need `UtfToLocal` and `LocalToUtf`; they are
//! ported here from PostgreSQL's `conv.c`, so clients such as psql on Windows
//! (WIN874, WIN1252, ...) work. Anything else that is missing raises a normal SQL
//! error instead of returning a made-up zero.

use wasmtime::{Caller, Func, FuncType, Val};

use crate::host::HostState;

type Result<T> = wasmtime::Result<T>;
type Ctx<'a> = Caller<'a, HostState>;

/// `pg_enc` order in PostgreSQL 18.
const ENCODINGS: [&str; 42] = [
    "SQL_ASCII",
    "EUC_JP",
    "EUC_CN",
    "EUC_KR",
    "EUC_TW",
    "EUC_JIS_2004",
    "UTF8",
    "MULE_INTERNAL",
    "LATIN1",
    "LATIN2",
    "LATIN3",
    "LATIN4",
    "LATIN5",
    "LATIN6",
    "LATIN7",
    "LATIN8",
    "LATIN9",
    "LATIN10",
    "WIN1256",
    "WIN1258",
    "WIN866",
    "WIN874",
    "KOI8R",
    "WIN1251",
    "WIN1252",
    "ISO_8859_5",
    "ISO_8859_6",
    "ISO_8859_7",
    "ISO_8859_8",
    "WIN1250",
    "WIN1253",
    "WIN1254",
    "WIN1255",
    "WIN1257",
    "KOI8U",
    "SJIS",
    "BIG5",
    "GBK",
    "UHC",
    "GB18030",
    "JOHAB",
    "SHIFT_JIS_2004",
];
const UTF8: i32 = 6;

fn encoding_name(encoding: i32) -> &'static str {
    ENCODINGS
        .get(encoding as usize)
        .copied()
        .unwrap_or("unknown")
}

/// Length of the character at the start of `bytes`, from its leading bytes.
fn char_len(encoding: i32, bytes: &[u8]) -> usize {
    let first = bytes[0];
    if first < 0x80 {
        return 1;
    }
    match encoding_name(encoding) {
        "UTF8" => match first {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        },
        "EUC_JP" | "EUC_JIS_2004" if first == 0x8F => 3,
        "EUC_TW" if first == 0x8E => 4,
        "EUC_TW" if first == 0x8F => 3,
        "SJIS" | "SHIFT_JIS_2004" if (0xA1..=0xDF).contains(&first) => 1,
        "GB18030" if matches!(bytes.get(1), Some(0x30..=0x39)) => 4,
        "EUC_JP" | "EUC_CN" | "EUC_KR" | "EUC_TW" | "EUC_JIS_2004" | "SJIS" | "BIG5" | "GBK"
        | "UHC" | "GB18030" | "JOHAB" | "SHIFT_JIS_2004" => 2,
        _ => 1,
    }
}

/// The character at the start of `bytes`, or `None` when it is malformed.
fn next_char(encoding: i32, bytes: &[u8]) -> Option<&[u8]> {
    let char = bytes.get(..char_len(encoding, bytes))?;
    let valid = if encoding == UTF8 {
        std::str::from_utf8(char).is_ok()
    } else {
        !char.contains(&0)
    };
    valid.then_some(char)
}

fn code(char: &[u8]) -> u32 {
    char.iter()
        .fold(0, |code, byte| code << 8 | u32::from(*byte))
}

fn push_code(out: &mut Vec<u8>, code: u32) {
    let bytes = code.to_be_bytes();
    let skip = bytes.iter().take(3).take_while(|b| **b == 0).count();
    out.extend_from_slice(&bytes[skip..]);
}

fn read_u32(memory: &[u8], at: u64) -> u32 {
    let at = at as usize;
    memory
        .get(at..at.saturating_add(4))
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Look `char` up in a guest `pg_mb_radix_tree`. Zero means "no mapping".
fn radix(memory: &[u8], tree: u64, char: &[u8]) -> u32 {
    let (chars16, chars32) = (read_u32(memory, tree), read_u32(memory, tree + 4));
    let entry = |index: u32| {
        if chars32 != 0 {
            read_u32(memory, u64::from(chars32) + u64::from(index) * 4)
        } else {
            read_u32(memory, u64::from(chars16) + u64::from(index) * 2) & 0xFFFF
        }
    };
    let root = tree + [8, 16, 24, 36][char.len() - 1];
    let mut value = read_u32(memory, root);
    for (level, byte) in char.iter().enumerate() {
        let bounds = root as usize + 4 + level * 2;
        let Some(&[lower, upper]) = memory.get(bounds..bounds + 2) else {
            return 0;
        };
        if !(lower..=upper).contains(byte) {
            return 0;
        }
        value = entry(value.wrapping_add(u32::from(byte - lower)));
    }
    value
}

/// Row of a guest table of three `u32` columns whose first columns equal `key`.
fn combined(memory: &[u8], table: u64, rows: i32, key: &[u32]) -> Option<[u32; 3]> {
    let (mut low, mut high) = (0u64, rows.max(0) as u64);
    while low < high {
        let middle = (low + high) / 2;
        let row = [0, 4, 8].map(|column| read_u32(memory, table + middle * 12 + column));
        match row[..key.len()].cmp(key) {
            std::cmp::Ordering::Equal => return Some(row),
            std::cmp::Ordering::Less => low = middle + 1,
            std::cmp::Ordering::Greater => high = middle,
        }
    }
    None
}

/// Arguments shared by `UtfToLocal` and `LocalToUtf`.
struct Conversion {
    from: i32,
    to: i32,
    map: u64,
    combined: u64,
    combined_rows: i32,
    function: i32,
}

enum Stop {
    Done,
    Invalid,
    Untranslatable,
}

fn convert(caller: &mut Ctx<'_>, input: &[u8], how: &Conversion) -> Result<(Vec<u8>, usize, Stop)> {
    let memory = caller
        .data()
        .memory
        .ok_or_else(|| wasmtime::Error::msg("missing memory"))?;
    let mut out = Vec::with_capacity(input.len() + input.len() / 2);
    let mut at = 0;
    while at < input.len() {
        let rest = &input[at..];
        if rest[0] == 0 {
            return Ok((out, at, Stop::Invalid));
        }
        if rest[0] < 0x80 {
            out.push(rest[0]);
            at += 1;
            continue;
        }
        let Some(char) = next_char(how.from, rest) else {
            return Ok((out, at, Stop::Invalid));
        };
        let after = &rest[char.len()..];
        let data = memory.data(&*caller);
        // A few characters are written as two UTF-8 code points.
        if how.from == UTF8 && how.combined != 0 && !after.is_empty() {
            let Some(second) = next_char(UTF8, after) else {
                return Ok((out, at, Stop::Invalid));
            };
            let key = [code(char), code(second)];
            if second.len() > 1
                && let Some(row) = combined(data, how.combined, how.combined_rows, &key)
            {
                push_code(&mut out, row[2]);
                at += char.len() + second.len();
                continue;
            }
        }
        let mut converted = if how.map == 0 {
            0
        } else {
            radix(data, how.map, char)
        };
        if converted == 0
            && how.from != UTF8
            && how.combined != 0
            && let Some(row) = combined(data, how.combined, how.combined_rows, &[code(char)])
        {
            push_code(&mut out, row[1]);
            converted = row[2];
        }
        if converted == 0 && how.function != 0 {
            let function = caller
                .data()
                .table
                .and_then(|table| table.get(&mut *caller, how.function as u64))
                .and_then(|entry| entry.as_func().flatten().copied())
                .ok_or_else(|| wasmtime::Error::msg("missing conversion function"))?;
            let mut result = [Val::I32(0)];
            function.call(&mut *caller, &[Val::I32(code(char) as i32)], &mut result)?;
            converted = result[0].unwrap_i32() as u32;
        }
        if converted == 0 {
            return Ok((out, at, Stop::Untranslatable));
        }
        push_code(&mut out, converted);
        at += char.len();
    }
    Ok((out, at, Stop::Done))
}

/// Raise a PostgreSQL `ERROR` from host code. The error unwinds through the
/// guest like any other, so this always returns `Err`.
fn raise(caller: &mut Ctx<'_>, sqlstate: &str, message: &str) -> wasmtime::Error {
    let result = (|| -> Result<()> {
        let missing = || wasmtime::Error::msg(format!("cannot report: {message}"));
        let main = caller.data().main_instance.ok_or_else(missing)?;
        let malloc = caller.data().malloc.clone().ok_or_else(missing)?;
        // "%s", its argument, then the text.
        let text = malloc.call(&mut *caller, (8 + message.len() as i32 + 1,))?;
        let mut bytes = b"%s\0\0".to_vec();
        bytes.extend_from_slice(&(text + 8).to_le_bytes());
        bytes.extend_from_slice(message.as_bytes());
        bytes.push(0);
        let memory = caller.data().memory.ok_or_else(missing)?;
        memory.write(&mut *caller, text as usize, &bytes)?;
        let state = sqlstate
            .bytes()
            .rev()
            .fold(0, |code, c| code << 6 | (i32::from(c) - 0x30) & 0x3F);
        let start = main.get_typed_func::<(i32, i32), i32>(&mut *caller, "errstart")?;
        let code = main.get_typed_func::<i32, i32>(&mut *caller, "errcode")?;
        let detail = main.get_typed_func::<(i32, i32), i32>(&mut *caller, "errmsg_internal")?;
        let finish = main.get_typed_func::<(i32, i32, i32), ()>(&mut *caller, "errfinish")?;
        let free = main.get_typed_func::<i32, ()>(&mut *caller, "free")?;
        const ERROR: i32 = 21;
        start.call(&mut *caller, (ERROR, 0))?;
        code.call(&mut *caller, state)?;
        detail.call(&mut *caller, (text, text + 4))?;
        free.call(&mut *caller, text)?;
        finish.call(&mut *caller, (0, 0, 0))
    })();
    result
        .err()
        .unwrap_or_else(|| wasmtime::Error::msg(message.to_owned()))
}

fn hex(encoding: i32, bytes: &[u8]) -> String {
    let len = if bytes.is_empty() {
        0
    } else {
        char_len(encoding, bytes).min(bytes.len())
    };
    let hex: Vec<_> = bytes[..len].iter().map(|b| format!("0x{b:02x}")).collect();
    hex.join(" ")
}

fn invalid(caller: &mut Ctx<'_>, encoding: i32, bytes: &[u8]) -> wasmtime::Error {
    let message = format!(
        "invalid byte sequence for encoding \"{}\": {}",
        encoding_name(encoding),
        hex(encoding, bytes)
    );
    raise(caller, "22021", &message)
}

fn untranslatable(caller: &mut Ctx<'_>, from: i32, to: i32, bytes: &[u8]) -> wasmtime::Error {
    let message = format!(
        "character with byte sequence {} in encoding \"{}\" has no equivalent in encoding \"{}\"",
        hex(from, bytes),
        encoding_name(from),
        encoding_name(to)
    );
    raise(caller, "22P05", &message)
}

/// Body of `UtfToLocal` and `LocalToUtf`; returns the input bytes consumed.
fn convert_call(caller: &mut Ctx<'_>, args: &[i32], to_utf: bool) -> Result<i32> {
    let [
        input,
        len,
        output,
        map,
        combined,
        rows,
        function,
        encoding,
        no_error,
    ] = args
    else {
        return Err(wasmtime::Error::msg("unexpected conversion arguments"));
    };
    let input = caller
        .data()
        .read_bytes(&*caller, *input, (*len).max(0) as usize);
    let how = Conversion {
        from: if to_utf { *encoding } else { UTF8 },
        to: if to_utf { UTF8 } else { *encoding },
        map: u64::from(*map as u32),
        combined: u64::from(*combined as u32),
        combined_rows: *rows,
        function: *function,
    };
    let (mut out, used, stop) = convert(caller, &input, &how)?;
    if *no_error == 0 {
        match stop {
            Stop::Done => {}
            Stop::Invalid => return Err(invalid(caller, how.from, &input[used..])),
            Stop::Untranslatable => {
                return Err(untranslatable(caller, how.from, how.to, &input[used..]));
            }
        }
    }
    out.push(0);
    let memory = caller
        .data()
        .memory
        .ok_or_else(|| wasmtime::Error::msg("missing memory"))?;
    memory.write(&mut *caller, *output as u32 as usize, &out)?;
    Ok(used as i32)
}

/// Result of an operating system call that cannot work inside the engine.
fn inert(name: &str) -> Option<i32> {
    Some(match name {
        "accept" | "bind" | "connect" | "dladdr" | "dup2" | "execvp" | "fork" | "getaddrinfo"
        | "getnameinfo" | "getpeereid" | "getrlimit" | "getsockname" | "getsockopt" | "listen"
        | "mlock" | "mprotect" | "pgl_socket" | "pipe" | "recvfrom" | "select" | "sendto"
        | "setsockopt" | "shutdown" | "socket" | "tcgetattr" | "tcsetattr" | "vfork"
        | "waitpid" => -1,
        // Nothing to do, or a null pointer that callers already handle.
        "_exit"
        | "explicit_bzero"
        | "freopen"
        | "gethostbyname"
        | "madvise"
        | "pthread_attr_init"
        | "pthread_attr_setdetachstate"
        | "pthread_sigmask"
        | "pthread_spin_destroy"
        | "pthread_spin_init"
        | "pthread_spin_lock"
        | "pthread_spin_unlock"
        | "rewind"
        | "sched_yield"
        | "setbuf"
        | "sigaddset"
        | "sigemptyset"
        | "sigismember"
        | "signal"
        | "sigpending"
        | "sigwait"
        | "vprintf"
        | "vsyslog" => 0,
        _ => return None,
    })
}

fn call(caller: &mut Ctx<'_>, name: &str, args: &[i32]) -> Result<i32> {
    match (name, args) {
        ("UtfToLocal", _) => convert_call(caller, args, false),
        ("LocalToUtf", _) => convert_call(caller, args, true),
        ("pg_utf8_islegal", [text, len]) => {
            let bytes = caller
                .data()
                .read_bytes(&*caller, *text, (*len).max(0) as usize);
            Ok(i32::from(
                !bytes.is_empty() && std::str::from_utf8(&bytes).is_ok(),
            ))
        }
        ("report_invalid_encoding", [encoding, text, len]) => {
            let bytes = caller
                .data()
                .read_bytes(&*caller, *text, (*len).max(0) as usize);
            Err(invalid(caller, *encoding, &bytes))
        }
        ("report_untranslatable_char", [from, to, text, len]) => {
            let bytes = caller
                .data()
                .read_bytes(&*caller, *text, (*len).max(0) as usize);
            Err(untranslatable(caller, *from, *to, &bytes))
        }
        ("islower", [c]) => Ok(i32::from((0x61..=0x7A).contains(c))),
        ("atol", [text]) => {
            let text = caller.data().read_cstr(&*caller, *text);
            Ok(leading_integer(&text).clamp(i32::MIN.into(), i32::MAX.into()) as i32)
        }
        _ => {
            let message = format!("this statement needs \"{name}\", which PGlite does not include");
            Err(raise(caller, "0A000", &message))
        }
    }
}

/// C `atoll`: optional blanks, a sign and digits; anything after is ignored.
fn leading_integer(text: &str) -> i64 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
    let unsigned = text.strip_prefix(['-', '+']).unwrap_or(text);
    let digits = unsigned.bytes().take_while(u8::is_ascii_digit);
    let value = digits.fold(0i64, |n, d| {
        n.saturating_mul(10).saturating_add((d - b'0').into())
    });
    if text.starts_with('-') { -value } else { value }
}

/// Provide `env.<name>` for a side module when nothing else does.
pub fn function(caller: &mut Ctx<'_>, name: &str, ty: FuncType) -> Func {
    let symbol = name.to_owned();
    let inert = inert(name);
    Func::new(&mut *caller, ty, move |mut caller, args, results| {
        let value = match (symbol.as_str(), args) {
            _ if inert.is_some() => inert.unwrap_or(0),
            ("atoll", [Val::I32(text)]) => {
                let text = caller.data().read_cstr(&caller, *text);
                results[0] = Val::I64(leading_integer(&text));
                return Ok(());
            }
            ("hypotf", [Val::F32(x), Val::F32(y)]) => {
                results[0] = Val::F32(f32::from_bits(*x).hypot(f32::from_bits(*y)).to_bits());
                return Ok(());
            }
            ("__floatuntidf", [Val::I64(low), Val::I64(high)]) => {
                let value = u128::from(*high as u64) << 64 | u128::from(*low as u64);
                results[0] = Val::F64((value as f64).to_bits());
                return Ok(());
            }
            _ => {
                let args: Vec<i32> = args.iter().filter_map(Val::i32).collect();
                call(&mut caller, &symbol, &args)?
            }
        };
        for result in results.iter_mut() {
            *result = match result {
                Val::I64(_) => Val::I64(value.into()),
                Val::F32(_) => Val::F32(0),
                Val::F64(_) => Val::F64(0),
                _ => Val::I32(value),
            };
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_characters_by_encoding() {
        let id = |name: &str| ENCODINGS.iter().position(|n| *n == name).unwrap() as i32;
        assert_eq!(id("UTF8"), UTF8);
        assert_eq!(
            (id("WIN874"), id("SJIS"), id("SHIFT_JIS_2004")),
            (21, 35, 41)
        );
        assert_eq!(next_char(UTF8, "กข".as_bytes()), Some("ก".as_bytes()));
        assert_eq!(next_char(UTF8, &[0xE0, 0xB8]), None);
        assert_eq!(next_char(UTF8, &[0xA1]), None);
        assert_eq!(next_char(id("WIN874"), &[0xA1, 0xA2]), Some(&[0xA1][..]));
        assert_eq!(
            next_char(id("SJIS"), &[0x82, 0xA0, 0x41]),
            Some(&[0x82, 0xA0][..])
        );
        assert_eq!(next_char(id("SJIS"), &[0xB1, 0x41]), Some(&[0xB1][..]));
        assert_eq!(next_char(id("GB18030"), &[0x81, 0x30, 0x81]), None);
    }

    #[test]
    fn reads_guest_tables() {
        // One 1-byte entry: 0xA1 -> 0xE0B881, stored at index 3 of `chars32`.
        let mut memory = vec![0u8; 128];
        let mut put =
            |at: usize, value: u32| memory[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put(4, 64);
        put(8, 3);
        put(64 + 12, 0xE0_B8_81);
        for (row, value) in [1u32, 2, 30, 1, 3, 31].into_iter().enumerate() {
            put(96 + row * 4, value);
        }
        memory[12..14].copy_from_slice(&[0xA1, 0xA1]);
        assert_eq!(radix(&memory, 0, &[0xA1]), 0xE0_B8_81);
        assert_eq!(radix(&memory, 0, &[0xA2]), 0);
        assert_eq!(combined(&memory, 96, 2, &[1, 3]), Some([1, 3, 31]));
        assert_eq!(combined(&memory, 96, 2, &[1, 4]), None);
        let mut out = Vec::new();
        push_code(&mut out, 0xE0_B8_81);
        push_code(&mut out, 0x41);
        assert_eq!(out, [0xE0, 0xB8, 0x81, 0x41]);
    }

    #[test]
    fn parses_c_integers() {
        assert_eq!(leading_integer("  -42abc"), -42);
        assert_eq!(leading_integer("+7"), 7);
        assert_eq!(leading_integer("x"), 0);
    }
}
