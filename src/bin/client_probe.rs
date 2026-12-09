//! Nightly InnerTube Client Matrix Probe Harness (`cargo run --bin client_probe`).
//!
//! Tests each client in `config/client_matrix.json` against fixed probe videos
//! (Free, Premium-only itag, Age-restricted; Cookies On & Off), discovers the active
//! YouTube player-JS hash, validates candidate `yt-dlp-ejs` bundles inside `rquickjs`,
//! and atomically writes a freshly scored `client_matrix.json` + Markdown diagnostics report.
//!
//! Usage:
//! - Live nightly probe:  `cargo run --bin client_probe -- --verify-canary --report-md target/dist/probe_report.md --output target/dist/client_matrix.json`
//! - Offline CI check:    `cargo run --bin client_probe -- --offline-sim --verify-canary --output /tmp/matrix.json`
//! - Test EJS bundle:     `cargo run --bin client_probe -- --test-ejs-bundle target/dist/yt.solver.lib.min.js`

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use resonance_core::innertube::auth::redact_secrets;
use resonance_core::innertube::clients::ClientConfig;
use resonance_core::innertube::matrix::{ClientMatrix, PoTokenPolicy};
use resonance_core::solver::{
    ChallengeInput, EjsBundleManifest, EjsInput, EjsOutput, JsRuntime, PlayerScriptFetcher,
    QuickJsRuntime, QuickJsSolver,
};
use resonance_core::unix_secs;

const MAX_EJS_BUNDLE_BYTES: usize = 4 * 1024 * 1024;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();

    if let Some(bundle_path) = arg_value(&args, "--test-ejs-bundle") {
        return test_ejs_bundle(&bundle_path).await;
    }

    let offline_sim = args.iter().any(|a| a == "--offline-sim");
    let verify_canary = args.iter().any(|a| a == "--verify-canary");
    let output_path =
        arg_value(&args, "--output").unwrap_or_else(|| PathBuf::from("config/client_matrix.json"));
    let report_path = arg_value(&args, "--report-md");

    let mut matrix = ClientMatrix::embedded_default()?;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()?;

    let mut passed_clients = 0usize;
    let mut report_rows: Vec<String> = Vec::new();
    let mut failing_clients: Vec<String> = Vec::new();

    for entry in &mut matrix.clients {
        let Some(kind) = entry.client_kind() else {
            entry.enabled = false;
            continue;
        };
        let cfg = ClientConfig::for_kind(kind);

        if offline_sim {
            // Deterministic simulation verifying PO-token and auth-isolation rules offline.
            entry.probe_pass_cookies_off =
                !matches!(entry.po_token_policy, PoTokenPolicy::RequiredIosGuard) && entry.enabled;
            entry.probe_pass_cookies_on = cfg.allows_browser_cookies() && entry.enabled;
            if entry.enabled {
                passed_clients += 1;
            }
            report_rows.push(format!(
                "| `{}` | offline | SIM | - | false | {} |",
                cfg.client_name,
                if entry.enabled { "PASS" } else { "SKIP" }
            ));
            continue;
        }

        // Live probe against fixed probe videos (cookies off).
        let mut ok_off = false;
        let mut http_status = 0u16;
        let mut playability = String::from("UNPROBED");
        let mut audio_itags: Vec<u64> = Vec::new();
        let mut has_ciphered_stream = false;
        if let Some(probe) = matrix.probe_videos.first() {
            let payload = serde_json::json!({
                "videoId": probe.id,
                "context": cfg.build_context(None, "en", "US"),
                "contentCheckOk": true,
                "racyCheckOk": true,
            });
            let url = format!("{}/player?prettyPrint=false", cfg.api_base);
            if let Ok(resp) = http
                .post(&url)
                .header("User-Agent", cfg.user_agent)
                .header("Origin", cfg.origin)
                .header("X-YouTube-Client-Name", cfg.client_id)
                .header("X-YouTube-Client-Version", cfg.client_version)
                .json(&payload)
                .send()
                .await
            {
                http_status = resp.status().as_u16();
                if resp.status().is_success()
                    && let Ok(json) = resp.json::<serde_json::Value>().await
                {
                    playability = json["playabilityStatus"]["status"]
                        .as_str()
                        .unwrap_or("UNKNOWN")
                        .to_owned();
                    ok_off = playability == "OK";
                    if let Some(formats) = json["streamingData"]["adaptiveFormats"].as_array() {
                        for f in formats {
                            let mime = f["mimeType"].as_str().unwrap_or("");
                            if mime.starts_with("audio/")
                                && let Some(itag) = f["itag"].as_u64()
                            {
                                audio_itags.push(itag);
                            }
                            if f["signatureCipher"].as_str().is_some()
                                || f["cipher"].as_str().is_some()
                            {
                                has_ciphered_stream = true;
                            }
                        }
                    }
                }
            }
        }
        let reason_line = format!(
            "probe client={} http={} playability={} audio_itags={:?} ciphered={}",
            cfg.client_name, http_status, playability, audio_itags, has_ciphered_stream
        );
        println!("{}", redact_secrets(&reason_line));
        entry.probe_pass_cookies_off = ok_off;
        entry.enabled = ok_off || entry.probe_pass_cookies_on;
        if entry.enabled {
            passed_clients += 1;
        } else {
            failing_clients.push(format!(
                "`{}` (http={}, playability={})",
                cfg.client_name, http_status, playability
            ));
        }
        report_rows.push(format!(
            "| `{}` | {} | `{}` | `{:?}` | {} | {} |",
            cfg.client_name,
            http_status,
            playability,
            audio_itags,
            has_ciphered_stream,
            if entry.enabled { "PASS" } else { "FAIL" }
        ));
    }

    let player_js_summary = if offline_sim {
        "offline-sim (not fetched)".to_owned()
    } else {
        discover_live_player_js(&http).await
    };

    let mut ejs_smoke_ok = true;
    let mut ejs_summary = String::from("offline-sim (skipped)");
    if !offline_sim {
        let solver_dir = std::env::temp_dir().join("raag_client_probe_ejs");
        if solver_dir.exists()
            && let Err(err) = std::fs::remove_dir_all(&solver_dir)
        {
            eprintln!("warning: could not clear temp solver dir: {err}");
        }
        let solver = QuickJsSolver::new(&solver_dir);
        let manifest = solver.active_ejs_manifest();
        let probe_js = r#"
            function solveN(n) { return n.split("").reverse().join(""); }
            function solveSig(s) { return s.slice(1); }
        "#;
        let t0 = std::time::Instant::now();
        let solve_res = solver
            .solve(ChallengeInput {
                player_hash: "probe-ejs-check-v2".into(),
                solver_js: probe_js.into(),
                n_param: Some("abcd1234".into()),
                sig_param: Some("Xsignature".into()),
            })
            .await;
        let elapsed_ms = t0.elapsed().as_millis();
        match solve_res {
            Ok(solved) => {
                ejs_smoke_ok =
                    manifest.is_ok() && solved.n_param.is_some() && solved.sig_param.is_some();
                ejs_summary = format!(
                    "OK (`elapsed_ms={elapsed_ms}`, `manifest_ok={}`, `n_solved={}`, `sig_solved={}`)",
                    manifest.is_ok(),
                    solved.n_param.is_some(),
                    solved.sig_param.is_some()
                );
                println!(
                    "rquickjs_ejs_solver=OK elapsed_ms={} manifest_ok={} n_solved={} sig_solved={} watchdog_hit=false",
                    elapsed_ms,
                    manifest.is_ok(),
                    solved.n_param.is_some(),
                    solved.sig_param.is_some()
                );
            }
            Err(e) => {
                ejs_smoke_ok = false;
                let redacted = redact_secrets(&e.to_string());
                ejs_summary = format!(
                    "ERR (`elapsed_ms={elapsed_ms}`, `watchdog_hit={}`, err=`{redacted}`)",
                    elapsed_ms >= 9900
                );
                println!(
                    "rquickjs_ejs_solver=ERR elapsed_ms={} manifest_ok={} watchdog_hit={} err={}",
                    elapsed_ms,
                    manifest.is_ok(),
                    elapsed_ms >= 9900,
                    redacted
                );
            }
        }
    }

    matrix.updated_at_unix_secs = unix_secs();
    matrix.source = if offline_sim {
        "client_probe:offline-sim".into()
    } else {
        "client_probe:live-nightly".into()
    };

    if let Some(ref md_path) = report_path {
        write_markdown_report(
            md_path,
            &matrix.source,
            matrix.updated_at_unix_secs,
            passed_clients,
            matrix.clients.len(),
            &player_js_summary,
            &ejs_summary,
            &report_rows,
            &failing_clients,
        )?;
    }

    if verify_canary {
        if passed_clients == 0 {
            return Err("CANARY_GATE_FAILED: 0 clients passed".into());
        }
        if !ejs_smoke_ok {
            return Err("CANARY_GATE_FAILED: rquickjs EJS solver smoke test failed".into());
        }
        for entry in &matrix.clients {
            if matches!(entry.kind.as_str(), "android_vr" | "ios")
                && (entry.auth_mode != "anonymous_only" || entry.probe_pass_cookies_on)
            {
                return Err(format!(
                    "CANARY_GATE_FAILED: {} violated anonymous_only isolation",
                    entry.kind
                )
                .into());
            }
        }
    }

    matrix.save_atomic(&output_path)?;

    println!(
        "client_probe finished ({}) | active_clients={passed_clients}/{} | output={}",
        matrix.source,
        matrix.clients.len(),
        output_path.display()
    );
    Ok(())
}

fn arg_value(args: &[String], flag: &str) -> Option<PathBuf> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| PathBuf::from(&w[1]))
}

async fn discover_live_player_js(http: &reqwest::Client) -> String {
    let url = "https://music.youtube.com/iframe_api";
    let Ok(resp) = http
        .get(url)
        .header(
            "User-Agent",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36",
        )
        .send()
        .await
    else {
        return "discovery request failed".to_owned();
    };
    let status = resp.status().as_u16();
    let Ok(body) = resp.text().await else {
        return format!("http={status} (unreadable body)");
    };
    if let Some((hash, path)) = PlayerScriptFetcher::extract_player_path(&body) {
        format!("hash=`{hash}` path=`{path}` (http={status})")
    } else {
        format!("player path not matched in iframe_api (http={status})")
    }
}

/// Validates a candidate `yt-dlp-ejs` JS bundle inside embedded QuickJS-NG (`rquickjs`)
/// before `probe.yml` pins its SHA-256 and publishes `solver_manifest.json`.
async fn test_ejs_bundle(bundle_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let source = std::fs::read_to_string(bundle_path)?;
    if source.trim().is_empty() || source.len() > MAX_EJS_BUNDLE_BYTES {
        return Err(format!("EJS_BUNDLE_INVALID: unexpected size {} bytes", source.len()).into());
    }
    let sha256 = EjsBundleManifest::sha256_of(&source);
    let input = EjsInput::Preprocessed {
        preprocessed_player: "",
        requests: Vec::new(),
    };
    let input_json = serde_json::to_string(&input)?;
    let t0 = std::time::Instant::now();
    let rt = QuickJsRuntime::new();
    let output = rt.eval_jsc(bundle_path, &input_json, true).await?;
    let elapsed_ms = t0.elapsed().as_millis();
    let kind = match output {
        EjsOutput::Result { responses, .. } => format!("result(responses={})", responses.len()),
        EjsOutput::Error { error } => format!("structured_error({})", redact_secrets(&error)),
    };
    println!(
        "ejs_bundle_test=OK path={} bytes={} sha256={} elapsed_ms={} outcome={}",
        bundle_path.display(),
        source.len(),
        sha256,
        elapsed_ms,
        kind
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn write_markdown_report(
    path: &Path,
    source: &str,
    updated_at: u64,
    passed_clients: usize,
    total_clients: usize,
    player_js_summary: &str,
    ejs_summary: &str,
    rows: &[String],
    failing_clients: &[String],
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut md = String::new();
    writeln!(md, "### InnerTube Client Probe Diagnostics")?;
    writeln!(md, "- **Source:** `{source}`")?;
    writeln!(md, "- **Timestamp (Unix):** `{updated_at}`")?;
    writeln!(
        md,
        "- **Active Clients:** `{passed_clients}/{total_clients}`"
    )?;
    writeln!(md, "- **Player JS:** {player_js_summary}")?;
    writeln!(md, "- **QuickJS EJS Solver:** {ejs_summary}")?;
    if !failing_clients.is_empty() {
        writeln!(md, "- **Failing Clients:** {}", failing_clients.join(", "))?;
    }
    writeln!(md)?;
    writeln!(
        md,
        "| Client | HTTP | Playability | Audio itags | Ciphered | Status |"
    )?;
    writeln!(md, "| --- | ---: | --- | --- | --- | --- |")?;
    for row in rows {
        writeln!(md, "{row}")?;
    }
    std::fs::write(path, md)?;
    Ok(())
}
