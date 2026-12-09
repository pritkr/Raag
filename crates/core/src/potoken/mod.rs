//! Layered PO Token (`PoTokenProvider`) acquisition pipeline and `&pot=` URL attachment.
//!
//! Modules:
//! - [`bgutil`] — External/Local HTTP PO provider (`bgutil-ytdlp-pot-provider` `/get_pot` + `/ping`)
//! - [`attestation`] — Embedded WebView / Platform Attestation Bridge + QuickJS-NG VM fallback
//! - [`chain`] — Layered [`ChainedPoTokenProvider`] with automatic failover & degraded diagnostics
//! - [`cache`] — TTL-aware [`CachingPoTokenProvider`] keyed by `(visitor_data | session_hash, video_id, scope)`

pub mod attestation;
pub mod bgutil;
pub mod cache;
pub mod chain;
pub mod rustypipe_bg;
pub mod webview_attestation;

use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use async_trait::async_trait;
use resonance_contract::{
    CacheStore, CoreError, CoreResult, PoToken, PoTokenDiagnostics, PoTokenError,
    PoTokenHealthStatus, PoTokenProvider, PoTokenRequest, PoTokenScope,
};

use crate::unix_secs;

pub use attestation::QuickJsVmAttestationBridge;
pub use bgutil::{BgutilHttpPoTokenProvider, SidecarPoTokenProvider};
pub use cache::CachingPoTokenProvider;
pub use chain::ChainedPoTokenProvider;
pub use rustypipe_bg::{RustyPipeBotguardProvider, validate_botguard_binding};
pub use webview_attestation::{
    AttestationOrchestrator, BotguardChallenge, BotguardExecutionOutput, CachedIntegrityToken,
    DEFAULT_WEBVIEW_TIMEOUT, EmbeddedWebViewAttestationProvider, WebViewBotguardRunner,
    WebViewMessageDecision, build_botguard_harness_html, is_valid_js_identifier,
    parse_botguard_webview_message, validate_interpreter_url,
};

/// Declarative configuration for assembling Resonance's layered PO-Token acquisition pipeline.
#[derive(Default)]
pub struct PoTokenPipelineConfig {
    /// Optional explicit `bgutil-ytdlp-pot-provider` HTTP URL (defaults to `RESONANCE_POTOKEN_URL` / `RESONANCE_BGUTIL_URL` env or `127.0.0.1:4416`).
    pub bgutil_url: Option<String>,
    /// Optional platform hidden WebView runner for zero-setup BotGuard attestation.
    pub webview_runner: Option<Arc<dyn WebViewBotguardRunner>>,
    /// Optional SQLite `CacheStore` for persisting `CachedIntegrityToken` across cold restarts.
    pub cache: Option<Arc<dyn CacheStore>>,
    /// Optional custom platform [`PoTokenProvider`] (e.g. Android Play Integrity).
    pub custom_provider: Option<Arc<dyn PoTokenProvider>>,
    /// Optional operator-supplied QuickJS-NG attestation script fallback.
    pub quickjs_script: Option<String>,
    /// Optional explicit path to `rustypipe-botguard` binary (`None` disables unless `probe_rustypipe_botguard` is true).
    pub rustypipe_botguard_bin: Option<PathBuf>,
    /// When `true`, probes `PATH` for `rustypipe-botguard` if no explicit path is provided.
    pub probe_rustypipe_botguard: bool,
}

/// Builds a single cached, failover-chained [`PoTokenProvider`] from declarative configuration.
pub fn build_po_token_pipeline(config: PoTokenPipelineConfig) -> Arc<dyn PoTokenProvider> {
    let mut tiers: Vec<Arc<dyn PoTokenProvider>> = Vec::new();

    let explicit_bgutil = config
        .bgutil_url
        .or_else(|| std::env::var("RESONANCE_POTOKEN_URL").ok())
        .or_else(|| std::env::var("RESONANCE_BGUTIL_URL").ok())
        .filter(|s| !s.trim().is_empty());

    if let Some(bgutil_url) = explicit_bgutil.as_deref()
        && let Ok(sidecar) = SidecarPoTokenProvider::new(bgutil_url.to_owned())
    {
        tiers.push(Arc::new(sidecar));
    }

    if let Some(runner) = config.webview_runner {
        let provider = match config.cache {
            Some(cache) => EmbeddedWebViewAttestationProvider::with_cache(runner, cache),
            None => EmbeddedWebViewAttestationProvider::new(runner),
        };
        tiers.push(Arc::new(provider));
    }

    if let Some(provider) = config.custom_provider {
        tiers.push(provider);
    }

    if explicit_bgutil.is_none()
        && let Ok(sidecar) = SidecarPoTokenProvider::new("http://127.0.0.1:4416".to_owned())
    {
        tiers.push(Arc::new(sidecar));
    }

    if let Some(bin_path) = config.rustypipe_botguard_bin {
        tiers.push(Arc::new(RustyPipeBotguardProvider::new(bin_path)));
    } else if config.probe_rustypipe_botguard
        && let Some(rp_bg) = RustyPipeBotguardProvider::discover(None)
    {
        tiers.push(Arc::new(rp_bg));
    }

    if let Some(script) = config.quickjs_script {
        tiers.push(Arc::new(QuickJsVmAttestationBridge::new(script)));
    }

    if tiers.is_empty() {
        return Arc::new(NoopPoTokenProvider);
    }

    let chain = ChainedPoTokenProvider::new(tiers);
    Arc::new(CachingPoTokenProvider::new(chain))
}

/// Assembles the standard runtime PO-Token pipeline using environment configuration and local discovery.
pub fn build_default_po_token_pipeline() -> Arc<dyn PoTokenProvider> {
    build_po_token_pipeline(PoTokenPipelineConfig {
        probe_rustypipe_botguard: true,
        ..Default::default()
    })
}

/// Default provider when no PO token backend is configured.
#[derive(Debug, Default)]
pub struct NoopPoTokenProvider;

#[async_trait]
impl PoTokenProvider for NoopPoTokenProvider {
    async fn mint_token(&self, _req: &PoTokenRequest) -> Result<PoToken, PoTokenError> {
        Err(PoTokenError::Unavailable("not configured".to_owned()))
    }

    fn invalidate(&self, _scope: PoTokenScope) {}

    fn provider_name(&self) -> &'static str {
        "noop"
    }

    fn diagnostics(&self) -> PoTokenDiagnostics {
        PoTokenDiagnostics {
            status: PoTokenHealthStatus::Unconfigured,
            active_provider: "noop".to_owned(),
            detail: "No PO token provider configured".to_owned(),
            degraded_fallback_active: true,
            last_checked_unix_secs: unix_secs(),
        }
    }
}

/// Static in-memory PO token provider backed by `RwLock<Option<PoToken>>`.
#[derive(Debug, Default)]
pub struct StaticPoTokenProvider {
    token: RwLock<Option<PoToken>>,
}

impl StaticPoTokenProvider {
    pub fn new(token: Option<PoToken>) -> Self {
        Self {
            token: RwLock::new(token),
        }
    }

    pub fn set(&self, token: Option<PoToken>) {
        *self.token.write().unwrap_or_else(|e| e.into_inner()) = token;
    }
}

#[async_trait]
impl PoTokenProvider for StaticPoTokenProvider {
    async fn mint_token(&self, _req: &PoTokenRequest) -> Result<PoToken, PoTokenError> {
        let guard = self.token.read().unwrap_or_else(|e| e.into_inner());
        let Some(tok) = guard.as_ref() else {
            return Err(PoTokenError::Unavailable(
                "static po token not configured".to_owned(),
            ));
        };
        if tok.expires_at_unix_secs > 0 && tok.expires_at_unix_secs <= unix_secs() {
            return Err(PoTokenError::Unavailable(
                "static po token expired".to_owned(),
            ));
        }
        Ok(tok.clone())
    }

    fn invalidate(&self, scope: PoTokenScope) {
        let mut guard = self.token.write().unwrap_or_else(|e| e.into_inner());
        if guard.as_ref().is_some_and(|t| t.scope == scope) {
            *guard = None;
        }
    }

    fn provider_name(&self) -> &'static str {
        "static"
    }
}

/// Attaches or replaces `&pot=<token>` on a resolved media stream URL.
///
/// Rejects non-HTTPS URLs (except loopback `http://127.0.0.1` / `localhost` / `[::1]`
/// for offline mock tests) and preserves all existing query parameters (`sig`, `n`, `expire`).
pub fn attach_pot_param(stream_url: &str, po_token: &str) -> CoreResult<String> {
    if po_token.trim().is_empty() {
        return Err(CoreError::PoToken(PoTokenError::MintFailed(
            "cannot attach empty poToken".to_owned(),
        )));
    }
    let mut parsed = url::Url::parse(stream_url).map_err(|e| {
        CoreError::PoToken(PoTokenError::MintFailed(format!(
            "invalid stream url for pot attachment: {e}"
        )))
    })?;

    let is_https = parsed.scheme() == "https";
    let is_loopback_http =
        parsed.scheme() == "http" && parsed.host_str().is_some_and(bgutil::is_loopback_host);
    if !is_https && !is_loopback_http {
        return Err(CoreError::PoToken(PoTokenError::MintFailed(format!(
            "refused to attach pot param to non-HTTPS non-loopback URL scheme {}",
            parsed.scheme()
        ))));
    }

    let existing_pot = parsed
        .query_pairs()
        .find(|(k, _)| k == "pot")
        .map(|(_, v)| v.into_owned());
    if existing_pot.as_deref() == Some(po_token) {
        return Ok(parsed.to_string());
    }

    let preserved: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, _)| k != "pot")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    {
        let mut qp = parsed.query_pairs_mut();
        qp.clear();
        for (k, v) in preserved {
            qp.append_pair(&k, &v);
        }
        qp.append_pair("pot", po_token);
    }
    Ok(parsed.to_string())
}
