//! Google Sign-In cookie authentication (`SAPISIDHASH`), rotation, Android WebView UA
//! sanitization (`; wv` stripping), and OS Keystore / atomic file AuthStore.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use resonance_contract::{AuthError, AuthSession, AuthStore};
use sha1::{Digest, Sha1};

use crate::innertube::clients::ClientConfig;

/// Standard mobile Chrome User-Agent fallback for Android WebView Google Sign-In.
pub const MOBILE_CHROME_UA: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Mobile Safari/537.36";

/// Desktop Chrome UA for HTML discovery (`iframe_api`, consent pages) that serve a
/// degraded shell with no player/`visitorData` payload to UA-less clients.
pub const DESKTOP_CHROME_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Strips the `; wv` WebView marker and `Version/X.Y` token from an Android WebView
/// User-Agent to prevent Google's `403: disallowed_useragent` rejection during Sign-In.
pub fn sanitize_android_webview_ua(raw_ua: &str) -> String {
    if raw_ua.trim().is_empty() {
        return MOBILE_CHROME_UA.to_owned();
    }
    let cleaned = raw_ua
        .replace("; wv)", ")")
        .replace("; wv;", ";")
        .replace("; wv", "");
    // Also remove Android WebView's `Version/4.0 ` marker if present.
    let mut parts = Vec::new();
    for token in cleaned.split_whitespace() {
        if token.starts_with("Version/") {
            continue;
        }
        parts.push(token);
    }
    let out = parts.join(" ");
    if out.contains("Chrome/") {
        out
    } else {
        MOBILE_CHROME_UA.to_owned()
    }
}

/// Extracts a cookie value by name from a `Cookie` header string.
pub fn extract_cookie<'a>(cookie_header: &'a str, name: &str) -> Option<&'a str> {
    cookie_header
        .split(';')
        .find_map(|kv| kv.trim().strip_prefix(name)?.strip_prefix('='))
        .filter(|v| !v.is_empty())
}

/// Computes `SAPISIDHASH` (+ `SAPISID1PHASH` / `SAPISID3PHASH` when present)
/// for `origin` at `timestamp_secs`.
pub fn compute_sapisidhash(
    cookie_header: &str,
    origin: &str,
    timestamp_secs: u64,
) -> Result<String, AuthError> {
    let schemes = [
        ("SAPISIDHASH", "SAPISID"),
        ("SAPISID1PHASH", "__Secure-1PAPISID"),
        ("SAPISID3PHASH", "__Secure-3PAPISID"),
    ];
    let mut parts = Vec::new();
    for (scheme, cookie_name) in schemes {
        if let Some(sid) = extract_cookie(cookie_header, cookie_name) {
            let input = format!("{timestamp_secs} {sid} {origin}");
            let digest = Sha1::digest(input.as_bytes());
            parts.push(format!("{scheme} {timestamp_secs}_{}", hex::encode(digest)));
        }
    }
    if parts.is_empty() {
        return Err(AuthError::MissingCookie(
            "SAPISID or __Secure-3PAPISID".to_owned(),
        ));
    }
    Ok(parts.join(" "))
}

/// Builds authenticated headers ONLY if `client.allows_browser_cookies()` is true.
/// Enforces Protocol Rule #1: strict per-client auth isolation.
pub fn build_auth_headers(
    client: &ClientConfig,
    session: &AuthSession,
    timestamp_secs: u64,
) -> Result<Vec<(&'static str, String)>, AuthError> {
    if !client.allows_browser_cookies() {
        return Err(AuthError::IsolationViolation(format!(
            "refused to attach browser cookies/SAPISIDHASH to client {} ({:?})",
            client.client_name, client.auth_mode
        )));
    }
    let auth_header = compute_sapisidhash(&session.cookie_header, client.origin, timestamp_secs)?;
    let mut headers = vec![
        ("Cookie", session.cookie_header.clone()),
        ("Authorization", auth_header),
        ("X-Goog-AuthUser", session.auth_user.to_string()),
    ];
    if let Some(page_id) = &session.page_id {
        headers.push(("X-Goog-PageId", page_id.clone()));
    }
    Ok(headers)
}

/// Redacts cookies, SAPISIDHASH authorization headers, and signed googlevideo URLs
/// before writing diagnostics, logs, or QA artifacts.
pub fn redact_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.split_inclusive('\n') {
        let lower = line.to_ascii_lowercase();
        if lower.contains("sapisid")
            || lower.contains("authorization:")
            || lower.contains("cookie:")
            || lower.contains("googlevideo.com/videoplayback")
            || lower.contains("pot=")
            || lower.contains("potoken")
        {
            let has_nl = line.ends_with('\n');
            out.push_str("[REDACTED_SENSITIVE_LINE]");
            if has_nl {
                out.push('\n');
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Merges `Set-Cookie` rotation headers returned by Google into an existing `AuthSession`.
/// Returns `Some(updated_session)` if any cookie value changed.
pub fn apply_cookie_rotation<'a>(
    session: &AuthSession,
    set_cookies: impl IntoIterator<Item = &'a str>,
) -> Option<AuthSession> {
    let mut jar: BTreeMap<String, String> = session
        .cookie_header
        .split(';')
        .filter_map(|kv| {
            let (k, v) = kv.trim().split_once('=')?;
            Some((k.trim().to_owned(), v.trim().to_owned()))
        })
        .collect();

    let mut changed = false;
    for raw in set_cookies {
        let Some(first) = raw.split(';').next() else {
            continue;
        };
        let Some((name, val)) = first.trim().split_once('=') else {
            continue;
        };
        let name = name.trim();
        let val = val.trim();
        // Ignore deletion cookies (empty value / deleted marker); 401 handles real revocation.
        if name.is_empty() || val.is_empty() || val.eq_ignore_ascii_case("deleted") {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        if lower.contains("max-age=0") {
            continue;
        }
        if jar.get(name).map(String::as_str) != Some(val) {
            jar.insert(name.to_owned(), val.to_owned());
            changed = true;
        }
    }

    if !changed {
        return None;
    }

    let cookie_header = jar
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("; ");
    Some(AuthSession {
        cookie_header,
        ..session.clone()
    })
}

const VAULT_ENVELOPE_MAGIC: &[u8; 8] = b"RAAGV1\x00\x01";

fn sha256_hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for (i, &b) in key.iter().enumerate() {
        ipad[i] ^= b;
        opad[i] ^= b;
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    for p in parts {
        inner.update(p);
    }
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

fn xor_sha256_ctr(enc_key: &[u8; 32], nonce: &[u8; 16], data: &[u8]) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    let mut out = Vec::with_capacity(data.len());
    for (counter, chunk) in data.chunks(32).enumerate() {
        let mut h = Sha256::new();
        h.update(b"raag-auth-ctr-v1");
        h.update(enc_key);
        h.update(nonce);
        h.update((counter as u64).to_be_bytes());
        let keystream = h.finalize();
        for (i, &b) in chunk.iter().enumerate() {
            out.push(b ^ keystream[i]);
        }
    }
    out
}

fn derive_vault_subkeys(master: &[u8; 32], nonce: &[u8; 16]) -> ([u8; 32], [u8; 32]) {
    let enc_key = sha256_hmac(master, &[b"enc-v1", nonce]);
    let mac_key = sha256_hmac(master, &[b"mac-v1", nonce]);
    (enc_key, mac_key)
}

fn seal_vault_payload(master: &[u8; 32], plaintext: &[u8]) -> Vec<u8> {
    let nonce: [u8; 16] = rand::random();
    let (enc_key, mac_key) = derive_vault_subkeys(master, &nonce);
    let ciphertext = xor_sha256_ctr(&enc_key, &nonce, plaintext);
    let tag = sha256_hmac(&mac_key, &[VAULT_ENVELOPE_MAGIC, &nonce, &ciphertext]);
    let mut out = Vec::with_capacity(8 + 16 + ciphertext.len() + 32);
    out.extend_from_slice(VAULT_ENVELOPE_MAGIC);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    out.extend_from_slice(&tag);
    out
}

fn open_vault_payload(master: &[u8; 32], envelope: &[u8]) -> Result<Vec<u8>, AuthError> {
    if envelope.len() < 8 + 16 + 32 || &envelope[..8] != VAULT_ENVELOPE_MAGIC {
        return Err(AuthError::Keystore("invalid encrypted vault header".into()));
    }
    let mut nonce = [0u8; 16];
    nonce.copy_from_slice(&envelope[8..24]);
    let ciphertext = &envelope[24..envelope.len() - 32];
    let mut expected_tag = [0u8; 32];
    expected_tag.copy_from_slice(&envelope[envelope.len() - 32..]);

    let (enc_key, mac_key) = derive_vault_subkeys(master, &nonce);
    let actual_tag = sha256_hmac(&mac_key, &[VAULT_ENVELOPE_MAGIC, &nonce, ciphertext]);
    if !ct_eq_32(&actual_tag, &expected_tag) {
        return Err(AuthError::Keystore(
            "encrypted session store integrity check failed".into(),
        ));
    }
    Ok(xor_sha256_ctr(&enc_key, &nonce, ciphertext))
}

fn write_atomic_private_file(path: &Path, payload: &[u8]) -> Result<(), AuthError> {
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| AuthError::Keystore(e.to_string()))?;
    }
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("session");
    let tmp = path.with_file_name(format!("{base}.{}.{seq}.tmp", std::process::id()));

    let write_res = (|| -> Result<(), AuthError> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp)
            .map_err(|e| AuthError::Keystore(e.to_string()))?;
        file.write_all(payload)
            .map_err(|e| AuthError::Keystore(e.to_string()))?;
        file.sync_all()
            .map_err(|e| AuthError::Keystore(e.to_string()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(err) = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600)) {
                log::warn!("failed to set 0600 permissions on {}: {err}", tmp.display());
            }
        }
        Ok(())
    })();

    if let Err(e) = write_res {
        if let Err(err) = fs::remove_file(&tmp) {
            log::debug!("cleanup failed for {}: {err}", tmp.display());
        }
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        if let Err(err) = fs::remove_file(&tmp) {
            log::debug!("cleanup failed for {}: {err}", tmp.display());
        }
        return Err(AuthError::Keystore(e.to_string()));
    }
    Ok(())
}

/// File-backed atomic encrypted `AuthStore` (0600 permissions created atomically on Unix;
/// wrapped by OS Keystore on Android via JNI and Keychain/SecretService on Desktop).
pub struct FileAuthStore {
    path: PathBuf,
    key_path: PathBuf,
}

impl FileAuthStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            path: data_dir.join("keystore_session.json"),
            key_path: data_dir.join(".keystore_vault.key"),
        }
    }

    fn load_or_create_master_key(&self) -> Result<[u8; 32], AuthError> {
        if let Ok(raw) = fs::read(&self.key_path)
            && raw.len() == 32
        {
            let mut key = [0u8; 32];
            key.copy_from_slice(&raw);
            return Ok(key);
        }
        let key: [u8; 32] = rand::random();
        write_atomic_private_file(&self.key_path, &key)?;
        Ok(key)
    }

    fn load_master_key_if_present(&self) -> Result<Option<[u8; 32]>, AuthError> {
        if !self.key_path.exists() {
            return Ok(None);
        }
        let raw = fs::read(&self.key_path).map_err(|e| AuthError::Keystore(e.to_string()))?;
        if raw.len() != 32 {
            return Err(AuthError::Keystore("corrupt vault key length".into()));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&raw);
        Ok(Some(key))
    }
}

impl AuthStore for FileAuthStore {
    fn load_session(&self) -> Result<Option<AuthSession>, AuthError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&self.path).map_err(|e| AuthError::Keystore(e.to_string()))?;
        if bytes.starts_with(VAULT_ENVELOPE_MAGIC) {
            let key = self.load_master_key_if_present()?.ok_or_else(|| {
                AuthError::Keystore("missing vault key for encrypted session store".into())
            })?;
            let plain = open_vault_payload(&key, &bytes)?;
            let session = serde_json::from_slice::<AuthSession>(&plain)
                .map_err(|e| AuthError::Keystore(format!("corrupt session store: {e}")))?;
            return Ok(Some(session));
        }
        // Backward-compatible read of legacy plaintext session files; migrated on next save.
        let session = serde_json::from_slice::<AuthSession>(&bytes)
            .map_err(|e| AuthError::Keystore(format!("corrupt session store: {e}")))?;
        Ok(Some(session))
    }

    fn save_session(&self, session: &AuthSession) -> Result<(), AuthError> {
        let payload =
            serde_json::to_vec(session).map_err(|e| AuthError::Keystore(e.to_string()))?;
        let key = self.load_or_create_master_key()?;
        let sealed = seal_vault_payload(&key, &payload);
        write_atomic_private_file(&self.path, &sealed)
    }

    fn clear_session(&self) -> Result<(), AuthError> {
        if self.path.exists() {
            fs::remove_file(&self.path).map_err(|e| AuthError::Keystore(e.to_string()))?;
        }
        if self.key_path.exists()
            && let Err(err) = fs::remove_file(&self.key_path)
        {
            log::debug!("failed to remove auth key file: {err}");
        }
        Ok(())
    }
}

/// Generic 0600 authenticated-encrypted secret file using the same `RAAGV1` envelope
/// (SHA-256-CTR + Encrypt-then-MAC HMAC-SHA256) as [`FileAuthStore`].
pub struct EncryptedSecretFile {
    path: PathBuf,
    key_path: PathBuf,
}

impl EncryptedSecretFile {
    pub fn new(data_dir: &Path, filename: &str, key_filename: &str) -> Self {
        Self {
            path: data_dir.join(filename),
            key_path: data_dir.join(key_filename),
        }
    }

    fn load_or_create_master_key(&self) -> Result<[u8; 32], AuthError> {
        if let Ok(raw) = fs::read(&self.key_path)
            && raw.len() == 32
        {
            let mut key = [0u8; 32];
            key.copy_from_slice(&raw);
            return Ok(key);
        }
        let key: [u8; 32] = rand::random();
        write_atomic_private_file(&self.key_path, &key)?;
        Ok(key)
    }

    pub fn save_bytes(&self, plaintext: &[u8]) -> Result<(), AuthError> {
        let key = self.load_or_create_master_key()?;
        let sealed = seal_vault_payload(&key, plaintext);
        write_atomic_private_file(&self.path, &sealed)
    }

    pub fn load_bytes(&self) -> Result<Option<Vec<u8>>, AuthError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let bytes = fs::read(&self.path).map_err(|e| AuthError::Keystore(e.to_string()))?;
        let raw_key = fs::read(&self.key_path).map_err(|e| AuthError::Keystore(e.to_string()))?;
        if raw_key.len() != 32 {
            return Err(AuthError::Keystore("corrupt secret vault key".into()));
        }
        let mut key = [0u8; 32];
        key.copy_from_slice(&raw_key);
        open_vault_payload(&key, &bytes).map(Some)
    }

    pub fn clear(&self) -> Result<(), AuthError> {
        if self.path.exists() {
            fs::remove_file(&self.path).map_err(|e| AuthError::Keystore(e.to_string()))?;
        }
        if self.key_path.exists()
            && let Err(err) = fs::remove_file(&self.key_path)
        {
            log::debug!("failed to remove auth key file: {err}");
        }
        Ok(())
    }
}
