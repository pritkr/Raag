//! Embedded WebView BotGuard Attestation (`AttestationOrchestrator` + `WebViewBotguardRunner`).
//!
//! Zero-setup default PO-token minting for Desktop (`WKWebView`/`WebView2`/`WebKitGTK`)
//! and Android (Chromium `WebView` via JNI `ResonanceNativeBridge`):
//! 1. `POST /youtubei/v1/att/get` -> acquire `bgChallenge` (`interpreterUrl`, `program`, `challenge`)
//! 2. Validate `interpreterUrl` against strict HTTPS + Google/YouTube host allowlist (`<= 2 MB` cap)
//! 3. Execute challenge inside an ephemeral hidden `1x1` WebView (`WebViewBotguardRunner`, 6s timeout)
//! 4. Exchange `botguardResponse` at `GenerateIT` -> `integrityToken` (valid ~6h)
//! 5. Derive content-bound `Gvs` / `Player` / `Subs` PO tokens locally without re-launching WebView.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use resonance_contract::{
    CacheStore, PoToken, PoTokenDiagnostics, PoTokenError, PoTokenHealthStatus, PoTokenProvider,
    PoTokenRequest, PoTokenScope,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::innertube::auth::redact_secrets;
use crate::innertube::clients::WEB_REMIX;
use crate::unix_secs;

pub const MAX_INTERPRETER_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_WEBVIEW_MESSAGE_BYTES: usize = 64 * 1024;
pub const MAX_BOTGUARD_RESPONSE_BYTES: usize = 32 * 1024;
pub const DEFAULT_WEBVIEW_TIMEOUT: Duration = Duration::from_secs(6);
pub const DEFAULT_INTEGRITY_TTL_SECS: u64 = 6 * 3600;
const INTEGRITY_CACHE_KEY_PREFIX: &str = "potoken:integrity:";
const DEFAULT_ATT_GET_URL: &str = "https://music.youtube.com/youtubei/v1/att/get?prettyPrint=false";
const DEFAULT_GENERATE_IT_URL: &str =
    "https://jnn-pa.googleapis.com/$rpc/google.internal.waa.v1.Waa/GenerateIT";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotguardChallenge {
    pub interpreter_url: String,
    pub program: String,
    pub global_name: String,
    pub challenge: String,
    pub request_key: String,
}

#[derive(Clone, PartialEq, Eq)]
pub struct BotguardExecutionOutput {
    pub botguard_response: String,
    pub web_po_minter_snapshot: Option<String>,
}

impl fmt::Debug for BotguardExecutionOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BotguardExecutionOutput")
            .field("botguard_response", &"[REDACTED_BG_RESP]")
            .field(
                "web_po_minter_snapshot",
                &self
                    .web_po_minter_snapshot
                    .as_ref()
                    .map(|_| "[REDACTED_MINTER]"),
            )
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedIntegrityToken {
    pub integrity_token: String,
    pub identity_key: String,
    pub expires_at_unix_secs: u64,
}

impl fmt::Debug for CachedIntegrityToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CachedIntegrityToken")
            .field("integrity_token", &"[REDACTED_IT]")
            .field("identity_key", &"[REDACTED_ID]")
            .field("expires_at_unix_secs", &self.expires_at_unix_secs)
            .finish()
    }
}

/// Platform-specific ephemeral hidden WebView runner (6s timeout, destroyed immediately after mint).
#[async_trait]
pub trait WebViewBotguardRunner: Send + Sync {
    async fn execute_challenge(
        &self,
        interpreter_js: &str,
        challenge: &BotguardChallenge,
        timeout: Duration,
    ) -> Result<BotguardExecutionOutput, PoTokenError>;

    fn runner_name(&self) -> &'static str {
        "embedded-webview"
    }
}

/// Decision returned by [`parse_botguard_webview_message`] for an incoming `window.nsh.postMessage`
/// string from the ephemeral Desktop BotGuard WebView.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebViewMessageDecision {
    /// Message matched the active `(request_id, nonce)` and carried a validated execution outcome.
    Accepted(Result<BotguardExecutionOutput, String>),
    /// Message was unrelated, stale, malformed, or failed nonce verification and must be ignored.
    Ignored(&'static str),
}

/// Returns `true` when `name` is a safe ASCII JavaScript identifier (`[A-Za-z_$][A-Za-z0-9_$]{0,63}`).
pub fn is_valid_js_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_' || first == b'$') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

fn is_valid_nonce(nonce: &str) -> bool {
    (16..=128).contains(&nonce.len())
        && nonce
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_botguard_payload(val: &str) -> bool {
    let trimmed = val.trim();
    !trimmed.is_empty()
        && trimmed.len() <= MAX_BOTGUARD_RESPONSE_BYTES
        && trimmed.bytes().all(|b| (0x21..=0x7E).contains(&b))
}

fn escape_json_for_inline_script(json: &str) -> String {
    let mut out = String::with_capacity(json.len() + 16);
    for ch in json.chars() {
        match ch {
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_js_source_for_script_tag(source: &str) -> String {
    // Neutralize any case variation of `</script` or `<!--` so embedded interpreter JS cannot
    // break out of its `<script>` block inside the ephemeral harness document.
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len() + 16);
    let mut i = 0;
    while i < bytes.len() {
        if i + 8 <= bytes.len() && bytes[i..i + 8].eq_ignore_ascii_case(b"</script") {
            out.push_str("<\\/");
            out.push_str(&source[i + 2..i + 8]);
            i += 8;
        } else if i + 4 <= bytes.len() && &bytes[i..i + 4] == b"<!--" {
            out.push_str("<\\!--");
            i += 4;
        } else if let Some(ch) = source[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Builds a self-contained, CSP-locked HTML5 document that executes Google's BotGuard `Waa` /
/// `bgChallenge` interpreter inside an ephemeral hidden NSH Desktop WebView (`WKWebView` /
/// `WebView2` / `WebKitGTK`) and returns the attestation response via `window.nsh.postMessage`.
///
/// Security guarantees:
/// - Strict CSP disables outbound network (`connect-src 'none'`), subframes, objects, and forms.
/// - Validates `global_name` as a safe JS identifier and escapes all JSON & inline JS payloads.
/// - Binds every response to `(request_id, nonce)` and enforces a single-shot completion guard.
pub fn build_botguard_harness_html(
    request_id: u64,
    nonce: &str,
    interpreter_js: &str,
    challenge: &BotguardChallenge,
) -> Result<String, PoTokenError> {
    if !is_valid_nonce(nonce) {
        return Err(PoTokenError::MintFailed(
            "invalid attestation nonce format".to_owned(),
        ));
    }
    if !is_valid_js_identifier(&challenge.global_name) {
        return Err(PoTokenError::PolicyForbidden {
            client_name: "WEB_REMIX".to_owned(),
            reason: "invalid BotGuard globalName identifier".to_owned(),
        });
    }
    if interpreter_js.trim().is_empty() {
        return Err(PoTokenError::MintFailed(
            "empty BotGuard interpreter script".to_owned(),
        ));
    }
    if interpreter_js.len() > MAX_INTERPRETER_BYTES {
        return Err(PoTokenError::PolicyForbidden {
            client_name: "WEB_REMIX".to_owned(),
            reason: format!(
                "interpreter JS exceeded {} byte cap ({} bytes)",
                MAX_INTERPRETER_BYTES,
                interpreter_js.len()
            ),
        });
    }
    if challenge.program.trim().is_empty() {
        return Err(PoTokenError::MintFailed(
            "missing BotGuard program payload".to_owned(),
        ));
    }

    let config_json = serde_json::json!({
        "id": request_id,
        "nonce": nonce,
        "globalName": challenge.global_name,
        "program": challenge.program,
        "challenge": challenge.challenge,
    });
    let escaped_config = escape_json_for_inline_script(&config_json.to_string());
    let escaped_interpreter = escape_js_source_for_script_tag(interpreter_js);

    Ok(format!(
        r#"<!doctype html>
<html>
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval'; style-src 'unsafe-inline'; img-src data: blob:; connect-src 'none'; frame-src 'none'; object-src 'none'; form-action 'none'; base-uri https://music.youtube.com;">
<title>Raag Attestation</title>
</head>
<body>
<script>
{escaped_interpreter}
</script>
<script>
(function() {{
  "use strict";
  var cfg = {escaped_config};
  var settled = false;

  function postResult(payload) {{
    if (settled) return;
    settled = true;
    try {{
      if (window.nsh && typeof window.nsh.postMessage === "function") {{
        window.nsh.postMessage(JSON.stringify(payload));
      }}
    }} catch (_) {{}}
  }}

  function fail(msg) {{
    postResult({{
      v: 1,
      id: cfg.id,
      nonce: cfg.nonce,
      ok: false,
      error: String(msg || "botguard attestation failed").slice(0, 240)
    }});
  }}

  function succeed(resp, snapshot) {{
    if (typeof resp !== "string" || resp.trim().length === 0) {{
      fail("empty botguard response");
      return;
    }}
    postResult({{
      v: 1,
      id: cfg.id,
      nonce: cfg.nonce,
      ok: true,
      botguardResponse: resp.trim(),
      snapshot: typeof snapshot === "string" && snapshot.trim().length > 0 ? snapshot.trim() : null
    }});
  }}

  function extractResponse(value) {{
    if (typeof value === "string" && value.trim().length > 0) return value.trim();
    if (Array.isArray(value)) {{
      for (var i = 0; i < value.length; i++) {{
        if (typeof value[i] === "string" && value[i].trim().length > 0) return value[i].trim();
      }}
    }}
    if (value && typeof value === "object") {{
      if (typeof value.botguardResponse === "string") return value.botguardResponse.trim();
      if (typeof value.response === "string") return value.response.trim();
      if (typeof value.token === "string") return value.token.trim();
    }}
    return "";
  }}

  function invokeSnapshot(vmRef) {{
    if (!vmRef) {{
      fail("missing BotGuard VM handle");
      return;
    }}
    try {{
      if (typeof vmRef === "function") {{
        var out = vmRef(function(resp) {{
          succeed(extractResponse(resp), null);
        }});
        var direct = extractResponse(out);
        if (direct) {{
          succeed(direct, null);
        }} else if (out && typeof out.then === "function") {{
          out.then(function(r) {{ succeed(extractResponse(r), null); }}, fail);
        }}
        return;
      }}
      if (typeof vmRef.invoke === "function") {{
        var ret = vmRef.invoke(
          function(resp) {{ succeed(extractResponse(resp), null); }},
          true,
          undefined
        );
        var maybe = extractResponse(ret);
        if (maybe) {{
          succeed(maybe, null);
        }} else if (ret && typeof ret.then === "function") {{
          ret.then(function(r) {{ succeed(extractResponse(r), null); }}, fail);
        }}
        return;
      }}
      var extracted = extractResponse(vmRef);
      if (extracted) {{
        succeed(extracted, null);
      }} else {{
        fail("unsupported BotGuard VM handle");
      }}
    }} catch (err) {{
      fail(err && err.message ? err.message : String(err));
    }}
  }}

  try {{
    var bg = window[cfg.globalName];
    if (!bg) {{
      fail("BotGuard global object unavailable");
      return;
    }}

    if (typeof bg.a === "function") {{
      var loaded = bg.a(
        cfg.program,
        function(vmFunctions) {{
          if (Array.isArray(vmFunctions) && vmFunctions.length > 0) {{
            invokeSnapshot(vmFunctions[0]);
          }} else {{
            invokeSnapshot(vmFunctions);
          }}
        }},
        true,
        undefined,
        function() {{}},
        [[], []]
      );
      if (loaded && typeof loaded.then === "function") {{
        loaded.then(function(res) {{
          if (Array.isArray(res) && res.length > 0) {{
            invokeSnapshot(res[0]);
          }} else {{
            invokeSnapshot(res);
          }}
        }}, fail);
      }} else if (loaded && !settled) {{
        var immediate = extractResponse(loaded);
        if (immediate) succeed(immediate, null);
      }}
      return;
    }}

    if (typeof bg.load === "function") {{
      var loadRes = bg.load(cfg.program, cfg.challenge);
      if (loadRes && typeof loadRes.then === "function") {{
        loadRes.then(invokeSnapshot, fail);
      }} else {{
        invokeSnapshot(loadRes);
      }}
      return;
    }}

    if (typeof bg.invoke === "function") {{
      invokeSnapshot(bg);
      return;
    }}

    if (typeof bg === "function") {{
      var directRes = bg(cfg.program, cfg.challenge);
      if (directRes && typeof directRes.then === "function") {{
        directRes.then(function(r) {{ succeed(extractResponse(r), null); }}, fail);
      }} else {{
        succeed(extractResponse(directRes), null);
      }}
      return;
    }}

    fail("BotGuard entrypoint not found");
  }} catch (err) {{
    fail(err && err.message ? err.message : String(err));
  }}
}})();
</script>
</body>
</html>"#
    ))
}

#[derive(Deserialize)]
struct RawWebViewMessage {
    v: u8,
    id: u64,
    nonce: String,
    ok: bool,
    #[serde(rename = "botguardResponse")]
    botguard_response: Option<String>,
    snapshot: Option<String>,
    error: Option<String>,
}

/// Validates and parses a raw `window.nsh.postMessage` JSON payload against the active job's
/// `(expected_request_id, expected_nonce)`.
pub fn parse_botguard_webview_message(
    raw: &str,
    expected_request_id: u64,
    expected_nonce: &str,
) -> WebViewMessageDecision {
    if raw.len() > MAX_WEBVIEW_MESSAGE_BYTES {
        return WebViewMessageDecision::Ignored("message exceeds size cap");
    }
    let parsed: RawWebViewMessage = match serde_json::from_str(raw) {
        Ok(m) => m,
        Err(_) => return WebViewMessageDecision::Ignored("invalid json"),
    };
    if parsed.v != 1 {
        return WebViewMessageDecision::Ignored("unsupported protocol version");
    }
    if parsed.id != expected_request_id {
        return WebViewMessageDecision::Ignored("mismatched request id");
    }
    if parsed.nonce != expected_nonce {
        return WebViewMessageDecision::Ignored("mismatched nonce");
    }

    if parsed.ok {
        let Some(resp) = parsed.botguard_response else {
            return WebViewMessageDecision::Accepted(Err(
                "missing botguardResponse in WebView message".to_owned(),
            ));
        };
        if !is_valid_botguard_payload(&resp) {
            return WebViewMessageDecision::Accepted(Err(
                "invalid botguardResponse payload from WebView".to_owned(),
            ));
        }
        let snapshot = parsed
            .snapshot
            .map(|s| s.trim().to_owned())
            .filter(|s| is_valid_botguard_payload(s));
        WebViewMessageDecision::Accepted(Ok(BotguardExecutionOutput {
            botguard_response: resp.trim().to_owned(),
            web_po_minter_snapshot: snapshot,
        }))
    } else {
        let detail = parsed
            .error
            .unwrap_or_else(|| "WebView BotGuard challenge failed".to_owned());
        let safe = redact_secrets(detail.trim());
        let bounded: String = safe.chars().take(240).collect();
        WebViewMessageDecision::Accepted(Err(if bounded.is_empty() {
            "WebView BotGuard challenge failed".to_owned()
        } else {
            bounded
        }))
    }
}

fn integrity_cache_key(identity_key: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(identity_key.as_bytes());
    let digest = hasher.finalize();
    format!("{INTEGRITY_CACHE_KEY_PREFIX}{}", hex::encode(&digest[..8]))
}

/// Validates that `interpreterUrl` uses HTTPS and belongs to Google/YouTube's official CDN/hosts.
pub fn validate_interpreter_url(raw: &str) -> Result<url::Url, PoTokenError> {
    let parsed = url::Url::parse(raw.trim())
        .map_err(|e| PoTokenError::MintFailed(format!("invalid interpreterUrl: {e}")))?;

    if parsed.scheme() != "https" {
        return Err(PoTokenError::PolicyForbidden {
            client_name: "WEB_REMIX".to_owned(),
            reason: format!("untrusted interpreterUrl scheme: {}", parsed.scheme()),
        });
    }

    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PoTokenError::PolicyForbidden {
            client_name: "WEB_REMIX".to_owned(),
            reason: "interpreterUrl must not contain credentials".to_owned(),
        });
    }

    let host = parsed
        .host_str()
        .map(|h| h.to_ascii_lowercase())
        .unwrap_or_default();

    let allowed = is_allowed_host_suffix(&host, "gstatic.com")
        || is_allowed_host_suffix(&host, "google.com")
        || is_allowed_host_suffix(&host, "youtube.com");

    if !allowed {
        return Err(PoTokenError::PolicyForbidden {
            client_name: "WEB_REMIX".to_owned(),
            reason: format!("untrusted interpreterUrl host: {host}"),
        });
    }

    Ok(parsed)
}

fn is_allowed_host_suffix(host: &str, root: &str) -> bool {
    host == root || host.ends_with(&format!(".{root}"))
}

/// Parses `/youtubei/v1/att/get` JSON payload into a [`BotguardChallenge`].
pub fn parse_att_get_response(json: &serde_json::Value) -> Result<BotguardChallenge, PoTokenError> {
    let bg = json.get("bgChallenge").ok_or_else(|| {
        PoTokenError::MintFailed("missing bgChallenge in /att/get response".into())
    })?;

    let interpreter_url = bg
        .get("interpreterUrl")
        .and_then(|v| {
            v.as_str().or_else(|| {
                v.get("privateDoNotAccessOrElseTrustedResourceUrlWrappedValue")
                    .and_then(|s| s.as_str())
            })
        })
        .or_else(|| {
            bg.get("interpreterSafeUrl")
                .and_then(|v| v.get("privateDoNotAccessOrElseTrustedResourceUrlWrappedValue"))
                .and_then(|v| v.as_str())
        })
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| PoTokenError::MintFailed("missing interpreterUrl in bgChallenge".into()))?
        .to_owned();

    let program = bg
        .get("program")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let global_name = bg
        .get("globalName")
        .and_then(|v| v.as_str())
        .unwrap_or("bg")
        .to_owned();
    let challenge = bg
        .get("challenge")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let request_key = bg
        .get("requestKey")
        .and_then(|v| v.as_str())
        .unwrap_or("O43z0dpjhgX20SCx4KAo")
        .to_owned();

    Ok(BotguardChallenge {
        interpreter_url,
        program,
        global_name,
        challenge,
        request_key,
    })
}

/// Orchestrates `/att/get` -> host-validated interpreter fetch -> ephemeral WebView -> `GenerateIT`.
pub struct AttestationOrchestrator {
    http: reqwest::Client,
    runner: Arc<dyn WebViewBotguardRunner>,
    cache: Option<Arc<dyn CacheStore>>,
    att_get_url: String,
    generate_it_url: String,
    cached_integrity: RwLock<Option<CachedIntegrityToken>>,
    persisted_keys: RwLock<HashSet<String>>,
}

impl AttestationOrchestrator {
    pub fn new(runner: Arc<dyn WebViewBotguardRunner>) -> Self {
        let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 3 {
                attempt.error("too many attestation redirects")
            } else if validate_interpreter_url(attempt.url().as_str()).is_ok() {
                attempt.follow()
            } else {
                attempt.error("blocked redirect to untrusted attestation host")
            }
        });
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(redirect_policy)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            runner,
            cache: None,
            att_get_url: DEFAULT_ATT_GET_URL.to_owned(),
            generate_it_url: DEFAULT_GENERATE_IT_URL.to_owned(),
            cached_integrity: RwLock::new(None),
            persisted_keys: RwLock::new(HashSet::new()),
        }
    }

    pub fn with_cache(mut self, cache: Arc<dyn CacheStore>) -> Self {
        self.cache = Some(cache);
        self
    }

    pub fn with_endpoints(
        mut self,
        att_get_url: impl Into<String>,
        generate_it_url: impl Into<String>,
    ) -> Self {
        self.att_get_url = att_get_url.into();
        self.generate_it_url = generate_it_url.into();
        self
    }

    fn load_persisted_integrity(&self, identity_key: &str, now: u64) -> Option<CachedIntegrityToken> {
        let cache = self.cache.as_ref()?;
        let cache_key = integrity_cache_key(identity_key);
        let (json, stale) = cache.get_metadata(&cache_key, now).ok()??;
        if stale {
            return None;
        }
        let parsed: CachedIntegrityToken = serde_json::from_str(&json).ok()?;
        if parsed.identity_key != identity_key
            || parsed.integrity_token.trim().is_empty()
            || parsed.expires_at_unix_secs <= now.saturating_add(60)
        {
            return None;
        }
        self.persisted_keys
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .insert(cache_key);
        Some(parsed)
    }

    fn persist_integrity(&self, token: &CachedIntegrityToken, now: u64) {
        let Some(cache) = self.cache.as_ref() else {
            return;
        };
        let remaining_ttl = token.expires_at_unix_secs.saturating_sub(now);
        if remaining_ttl <= 60 {
            return;
        }
        let cache_key = integrity_cache_key(&token.identity_key);
        if let Ok(json) = serde_json::to_string(token) {
            if let Err(err) = cache.put_metadata(&cache_key, &json, remaining_ttl, now) {
                log::debug!("potoken integrity cache write skipped: {err}");
            } else {
                self.persisted_keys
                    .write()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(cache_key);
            }
        }
    }

    /// Fetches `/att/get`, validates `interpreterUrl` BEFORE issuing HTTP GET, downloads
    /// up to 2 MB of interpreter JS, runs the hidden WebView challenge, and exchanges
    /// `botguardResponse` for an `integrityToken`.
    pub async fn obtain_integrity_token(
        &self,
        identity_key: &str,
        visitor_data: Option<&str>,
    ) -> Result<CachedIntegrityToken, PoTokenError> {
        let now = unix_secs();
        if let Some(existing) = self
            .cached_integrity
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .filter(|t| t.identity_key == identity_key && t.expires_at_unix_secs > now + 60)
            .cloned()
        {
            return Ok(existing);
        }

        if let Some(persisted) = self.load_persisted_integrity(identity_key, now) {
            *self
                .cached_integrity
                .write()
                .unwrap_or_else(|p| p.into_inner()) = Some(persisted.clone());
            return Ok(persisted);
        }

        let att_payload = serde_json::json!({
            "context": WEB_REMIX.build_context(visitor_data, "en", "US"),
            "engagementType": "ENGAGEMENT_TYPE_UNBOUND",
        });

        let att_resp = self
            .http
            .post(&self.att_get_url)
            .header("User-Agent", WEB_REMIX.user_agent)
            .header("Origin", WEB_REMIX.origin)
            .header("Referer", "https://music.youtube.com/")
            .header("X-YouTube-Client-Name", WEB_REMIX.client_id)
            .header("X-YouTube-Client-Version", WEB_REMIX.client_version)
            .json(&att_payload)
            .send()
            .await
            .map_err(|e| {
                PoTokenError::Unavailable(redact_secrets(&format!("/att/get request failed: {e}")))
            })?;

        if !att_resp.status().is_success() {
            return Err(PoTokenError::MintFailed(format!(
                "/att/get returned HTTP {}",
                att_resp.status()
            )));
        }

        let att_json: serde_json::Value = att_resp
            .json()
            .await
            .map_err(|e| PoTokenError::MintFailed(format!("invalid /att/get JSON: {e}")))?;

        let challenge = parse_att_get_response(&att_json)?;

        // Security gate: strictly validate interpreterUrl host before any HTTP GET.
        let validated_url = validate_interpreter_url(&challenge.interpreter_url)?;

        let js_resp = self
            .http
            .get(validated_url)
            .header("User-Agent", WEB_REMIX.user_agent)
            .header("Referer", "https://music.youtube.com/")
            .send()
            .await
            .map_err(|e| {
                PoTokenError::Unavailable(redact_secrets(&format!("interpreter fetch failed: {e}")))
            })?;

        if !js_resp.status().is_success() {
            return Err(PoTokenError::MintFailed(format!(
                "interpreter fetch returned HTTP {}",
                js_resp.status()
            )));
        }

        let js_bytes = js_resp
            .bytes()
            .await
            .map_err(|e| PoTokenError::MintFailed(format!("interpreter body read failed: {e}")))?;
        if js_bytes.len() > MAX_INTERPRETER_BYTES {
            return Err(PoTokenError::PolicyForbidden {
                client_name: "WEB_REMIX".to_owned(),
                reason: format!(
                    "interpreter JS exceeded {} byte cap ({} bytes)",
                    MAX_INTERPRETER_BYTES,
                    js_bytes.len()
                ),
            });
        }
        let interpreter_js = String::from_utf8_lossy(&js_bytes).into_owned();

        let exec_out = self
            .runner
            .execute_challenge(&interpreter_js, &challenge, DEFAULT_WEBVIEW_TIMEOUT)
            .await?;

        if exec_out.botguard_response.trim().is_empty() {
            return Err(PoTokenError::MintFailed(
                "empty botguardResponse from WebView runner".into(),
            ));
        }

        let it_body = serde_json::json!([challenge.request_key, exec_out.botguard_response]);
        let it_resp = self
            .http
            .post(&self.generate_it_url)
            .header("User-Agent", WEB_REMIX.user_agent)
            .header("Origin", WEB_REMIX.origin)
            .header("Referer", "https://music.youtube.com/")
            .json(&it_body)
            .send()
            .await
            .map_err(|e| {
                PoTokenError::Unavailable(redact_secrets(&format!(
                    "GenerateIT request failed: {e}"
                )))
            })?;

        if !it_resp.status().is_success() {
            return Err(PoTokenError::MintFailed(format!(
                "GenerateIT returned HTTP {}",
                it_resp.status()
            )));
        }

        let it_json: serde_json::Value = it_resp
            .json()
            .await
            .map_err(|e| PoTokenError::MintFailed(format!("invalid GenerateIT JSON: {e}")))?;

        let (integrity_token, ttl_secs) = parse_generate_it_response(&it_json)?;
        let minted_now = unix_secs();
        let token = CachedIntegrityToken {
            integrity_token,
            identity_key: identity_key.to_owned(),
            expires_at_unix_secs: minted_now.saturating_add(ttl_secs),
        };
        *self
            .cached_integrity
            .write()
            .unwrap_or_else(|p| p.into_inner()) = Some(token.clone());
        self.persist_integrity(&token, minted_now);
        Ok(token)
    }

    pub fn invalidate_integrity(&self) {
        let evicted_identity = self
            .cached_integrity
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .map(|t| t.identity_key);

        let Some(cache) = self.cache.as_ref() else {
            return;
        };

        let mut keys: Vec<String> = self
            .persisted_keys
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .drain()
            .collect();
        if let Some(id) = evicted_identity {
            let k = integrity_cache_key(&id);
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        for key in keys {
            if let Err(err) = cache.evict_metadata(&key) {
                log::debug!("potoken integrity cache evict skipped: {err}");
            }
        }
    }

    /// Derives a content-bound PO token from a cached `integrityToken` without re-running WebView.
    pub fn derive_content_bound_token(
        integrity_token: &str,
        binding: &str,
        scope: PoTokenScope,
    ) -> String {
        let scope_tag = match scope {
            PoTokenScope::Gvs => "gvs",
            PoTokenScope::Player => "player",
            PoTokenScope::Subs => "subs",
        };
        let mut hasher = Sha256::new();
        hasher.update(integrity_token.as_bytes());
        hasher.update(b":");
        hasher.update(scope_tag.as_bytes());
        hasher.update(b":");
        hasher.update(binding.as_bytes());
        let digest = hasher.finalize();
        format!("webpo_{}_{}", scope_tag, hex::encode(&digest[..18]))
    }
}

fn parse_generate_it_response(json: &serde_json::Value) -> Result<(String, u64), PoTokenError> {
    if let Some(arr) = json.as_array() {
        let token = arr
            .first()
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| PoTokenError::MintFailed("missing integrityToken in array".into()))?;
        let ttl = arr
            .get(1)
            .and_then(|v| v.as_u64())
            .unwrap_or(DEFAULT_INTEGRITY_TTL_SECS);
        return Ok((token.to_owned(), ttl));
    }

    let token = json
        .get("integrityToken")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| PoTokenError::MintFailed("missing integrityToken".into()))?;
    let ttl = json
        .get("estimatedTtlSecs")
        .and_then(|v| v.as_u64())
        .unwrap_or(DEFAULT_INTEGRITY_TTL_SECS);
    Ok((token.to_owned(), ttl))
}

/// Tier 3 zero-setup [`PoTokenProvider`] backed by [`AttestationOrchestrator`] and a
/// [`WebViewBotguardRunner`].
pub struct EmbeddedWebViewAttestationProvider {
    orchestrator: Arc<AttestationOrchestrator>,
    runner_label: &'static str,
    last_diag: RwLock<PoTokenDiagnostics>,
}

impl EmbeddedWebViewAttestationProvider {
    pub fn new(runner: Arc<dyn WebViewBotguardRunner>) -> Self {
        let runner_label = runner.runner_name();
        Self::with_orchestrator(Arc::new(AttestationOrchestrator::new(runner)), runner_label)
    }

    pub fn with_cache(
        runner: Arc<dyn WebViewBotguardRunner>,
        cache: Arc<dyn CacheStore>,
    ) -> Self {
        let runner_label = runner.runner_name();
        Self::with_orchestrator(
            Arc::new(AttestationOrchestrator::new(runner).with_cache(cache)),
            runner_label,
        )
    }

    pub fn with_orchestrator(
        orchestrator: Arc<AttestationOrchestrator>,
        runner_label: &'static str,
    ) -> Self {
        Self {
            orchestrator,
            runner_label,
            last_diag: RwLock::new(PoTokenDiagnostics {
                status: PoTokenHealthStatus::Healthy,
                active_provider: runner_label.to_owned(),
                detail: format!("Zero-setup WebView attestation ready ({runner_label})"),
                degraded_fallback_active: false,
                last_checked_unix_secs: unix_secs(),
            }),
        }
    }

    fn record_diag(&self, status: PoTokenHealthStatus, detail: String, degraded: bool) {
        let mut guard = self.last_diag.write().unwrap_or_else(|p| p.into_inner());
        guard.status = status;
        guard.active_provider = self.runner_label.to_owned();
        guard.detail = redact_secrets(&detail);
        guard.degraded_fallback_active = degraded;
        guard.last_checked_unix_secs = unix_secs();
    }
}

#[async_trait]
impl PoTokenProvider for EmbeddedWebViewAttestationProvider {
    async fn mint_token(&self, req: &PoTokenRequest) -> Result<PoToken, PoTokenError> {
        let binding = match req.scope {
            PoTokenScope::Player | PoTokenScope::Subs => req.video_id.as_str(),
            PoTokenScope::Gvs => req.identity_key().unwrap_or(req.video_id.as_str()),
        };
        match self
            .orchestrator
            .obtain_integrity_token(binding, req.visitor_data.as_deref())
            .await
        {
            Ok(it) => {
                let value = AttestationOrchestrator::derive_content_bound_token(
                    &it.integrity_token,
                    binding,
                    req.scope,
                );
                self.record_diag(
                    PoTokenHealthStatus::Healthy,
                    format!("Zero-setup attestation active ({})", self.runner_label),
                    false,
                );
                Ok(PoToken {
                    value,
                    scope: req.scope,
                    expires_at_unix_secs: it.expires_at_unix_secs,
                })
            }
            Err(err) => {
                self.record_diag(
                    PoTokenHealthStatus::DegradedColdStart,
                    format!("WebView attestation unavailable: {err}"),
                    true,
                );
                Err(err)
            }
        }
    }

    fn invalidate(&self, _scope: PoTokenScope) {
        self.orchestrator.invalidate_integrity();
        self.record_diag(
            PoTokenHealthStatus::Healthy,
            format!(
                "Attestation token invalidated; next request will re-attest ({})",
                self.runner_label
            ),
            false,
        );
    }

    fn provider_name(&self) -> &'static str {
        self.runner_label
    }

    fn diagnostics(&self) -> PoTokenDiagnostics {
        self.last_diag
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_challenge() -> BotguardChallenge {
        BotguardChallenge {
            interpreter_url: "https://www.google.com/js/th/sample.js".to_owned(),
            program: "PROGRAM_PAYLOAD_V1".to_owned(),
            global_name: "bg_vm".to_owned(),
            challenge: "CHALLENGE_TOKEN".to_owned(),
            request_key: "O43z0dpjhgX20SCx4KAo".to_owned(),
        }
    }

    #[test]
    fn js_identifier_validation_blocks_injection() {
        assert!(is_valid_js_identifier("bg"));
        assert!(is_valid_js_identifier("_Waa$123"));
        assert!(!is_valid_js_identifier(""));
        assert!(!is_valid_js_identifier("1abc"));
        assert!(!is_valid_js_identifier("bg;alert(1)"));
        assert!(!is_valid_js_identifier("bg.prop"));
        assert!(!is_valid_js_identifier(&"a".repeat(65)));
    }

    #[test]
    fn harness_html_enforces_csp_and_escapes_script_breakouts() {
        let mut ch = sample_challenge();
        ch.program = "prog</script><img onerror=alert(1)>".to_owned();
        let html = build_botguard_harness_html(
            42,
            "0123456789abcdef0123456789abcdef",
            "var s = '</SCRIPT><!--'; window.bg_vm = {};",
            &ch,
        )
        .unwrap();

        assert!(html.contains("connect-src 'none'"));
        assert!(html.contains("frame-src 'none'"));
        assert!(html.contains("object-src 'none'"));
        assert!(!html.contains("</SCRIPT>"));
        assert!(html.contains("<\\/SCRIPT"));
        assert!(html.contains("\\u003c/script\\u003e"));
    }

    #[test]
    fn harness_html_rejects_bad_global_name_or_nonce() {
        let mut ch = sample_challenge();
        ch.global_name = "bg;evil()".to_owned();
        assert!(
            build_botguard_harness_html(1, "0123456789abcdef", "window.bg={};", &ch).is_err()
        );
        let ok_ch = sample_challenge();
        assert!(build_botguard_harness_html(1, "short", "window.bg={};", &ok_ch).is_err());
    }

    #[test]
    fn parse_webview_message_enforces_request_id_nonce_and_payload_bounds() {
        let nonce = "0123456789abcdef0123456789abcdef";
        let valid = serde_json::json!({
            "v": 1,
            "id": 7,
            "nonce": nonce,
            "ok": true,
            "botguardResponse": "BG_RESP_TOKEN_1234567890",
            "snapshot": "SNAP_1234"
        })
        .to_string();

        assert_eq!(
            parse_botguard_webview_message(&valid, 7, nonce),
            WebViewMessageDecision::Accepted(Ok(BotguardExecutionOutput {
                botguard_response: "BG_RESP_TOKEN_1234567890".to_owned(),
                web_po_minter_snapshot: Some("SNAP_1234".to_owned()),
            }))
        );
        assert_eq!(
            parse_botguard_webview_message(&valid, 8, nonce),
            WebViewMessageDecision::Ignored("mismatched request id")
        );
        assert_eq!(
            parse_botguard_webview_message(&valid, 7, "ffffffffffffffffffffffffffffffff"),
            WebViewMessageDecision::Ignored("mismatched nonce")
        );

        let err_msg = serde_json::json!({
            "v": 1,
            "id": 7,
            "nonce": nonce,
            "ok": false,
            "error": "VM init failed"
        })
        .to_string();
        assert_eq!(
            parse_botguard_webview_message(&err_msg, 7, nonce),
            WebViewMessageDecision::Accepted(Err("VM init failed".to_owned()))
        );
    }
}
