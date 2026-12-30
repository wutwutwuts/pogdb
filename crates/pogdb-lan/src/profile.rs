//! Host-local preferences. A branch or snapshot never copies LAN credentials.
use anyhow::{Context, Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn load(dir: &Path) -> Value {
    fs::read(dir.join("lan.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

pub fn defaults(dir: &Path) -> Value {
    let p = load(dir);
    json!({"ip":p["ip"], "user":p["user"], "tls":p["tls"],
           "remember":p["protected"].is_string()})
}

pub fn password(profile: &Value) -> Result<String> {
    let data = STANDARD.decode(profile["protected"].as_str().context("No saved password")?)?;
    Ok(String::from_utf8(protect(&data, false).context(
        "Cannot unlock saved password. Choose new settings.",
    )?)?)
}

pub fn save(dir: &Path, status: &Value, password: Option<&str>) -> Result<()> {
    let mut p = json!({"ip":status["ip"], "user":status["user"], "tls":status["tls"]});
    if let Some(secret) = password {
        p["protected"] = STANDARD.encode(protect(secret.as_bytes(), true)?).into();
    }
    let tmp = dir.join("lan.json.tmp");
    fs::write(&tmp, serde_json::to_vec(&p)?)?;
    fs::rename(tmp, dir.join("lan.json"))?;
    Ok(())
}

#[cfg(not(windows))]
fn protect(_: &[u8], _: bool) -> Result<Vec<u8>> {
    anyhow::bail!("Remembering passwords requires Windows")
}

#[cfg(windows)]
fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // SAFETY: DPAPI reads the live input slice, allocates output on success,
    // and requires LocalFree after we copy the returned bytes.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}
