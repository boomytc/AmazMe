//! Local environment discovery for installed coding-agent harnesses and workspaces.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use amazme_core::{
    CoreError, CoreResult, CustomHarnessConfig, DiscoveredHarness, HarnessCapabilities,
    HarnessKind, HarnessProtocol,
};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::process::Command;

/// Capabilities advertised by the Pi RPC driver.
pub fn pi_capabilities() -> HarnessCapabilities {
    HarnessCapabilities {
        supports_fork: true,
        supports_tree: true,
        supports_steer: true,
        supports_follow_up: true,
        supports_thinking_level: true,
        supports_approval: true,
        supports_compaction: true,
        supports_bash: true,
    }
}

/// Honest capabilities advertised by the DeepSeek Harness ACP driver.
pub fn dsh_capabilities() -> HarnessCapabilities {
    HarnessCapabilities {
        supports_fork: false,
        supports_tree: false,
        supports_steer: false,
        supports_follow_up: false,
        supports_thinking_level: true,
        supports_approval: true,
        supports_compaction: false,
        supports_bash: false,
    }
}

/// Honest capabilities advertised by generic ACP stdio agents.
pub fn acp_capabilities() -> HarnessCapabilities {
    HarnessCapabilities {
        supports_fork: false,
        supports_tree: false,
        supports_steer: false,
        supports_follow_up: false,
        supports_thinking_level: false,
        supports_approval: true,
        supports_compaction: false,
        supports_bash: false,
    }
}

/// Fast, non-blocking local discovery scanning `PATH` and well-known installation locations.
pub fn discover_harnesses() -> Vec<DiscoveredHarness> {
    discover_harnesses_with_configs(&BTreeMap::new())
}

/// Local discovery honoring `Preferences.effective_custom_harnesses()`, respecting custom
/// `command`, `args`, and `enabled` toggles.
pub fn discover_harnesses_with_configs(
    custom: &BTreeMap<String, CustomHarnessConfig>,
) -> Vec<DiscoveredHarness> {
    let extra_dirs = common_search_dirs();
    let mut results = Vec::new();

    // 1. Pi (`pi --mode rpc`)
    let pi_default_args = vec!["--mode".to_owned(), "rpc".to_owned()];
    if let Some(cfg) = find_custom_config(custom, &["pi"]) {
        results.push(build_configured_harness(
            HarnessKind::Pi,
            "Pi",
            HarnessProtocol::PiRpc,
            pi_capabilities(),
            cfg,
            &pi_default_args,
            || resolve_executable("pi", &bin_candidates("pi", &extra_dirs)),
            "JSONL RPC over stdio",
            "`pi` not found in PATH or ~/.local/bin",
        ));
    } else {
        let pi_bin = resolve_executable("pi", &bin_candidates("pi", &extra_dirs));
        results.push(DiscoveredHarness {
            kind: HarnessKind::Pi,
            display_name: "Pi".to_owned(),
            protocol: HarnessProtocol::PiRpc,
            available: pi_bin.is_some(),
            command: pi_bin.clone(),
            args: pi_default_args,
            version: None,
            endpoint: None,
            capabilities: pi_capabilities(),
            note: if pi_bin.is_some() {
                Some("JSONL RPC over stdio".to_owned())
            } else {
                Some("`pi` not found in PATH or ~/.local/bin".to_owned())
            },
        });
    }

    // 2. DeepSeek Harness (`dsh --profile acp` or local workspace checkout via `pnpm --dir <repo> run --silent dsh --profile acp`)
    let dsh_default_args = vec!["--profile".to_owned(), "acp".to_owned()];
    if let Some(cfg) = find_custom_config(custom, &["deepseek-harness", "dsh"]) {
        if !cfg.enabled {
            results.push(disabled_harness(
                HarnessKind::DeepSeekHarness,
                "DeepSeek Harness",
                HarnessProtocol::DshAcp,
                dsh_capabilities(),
                cfg,
                &dsh_default_args,
            ));
        } else if !cfg.command.as_os_str().is_empty() {
            results.push(build_configured_harness(
                HarnessKind::DeepSeekHarness,
                "DeepSeek Harness",
                HarnessProtocol::DshAcp,
                dsh_capabilities(),
                cfg,
                &dsh_default_args,
                || None,
                "Configured DSH ACP over stdio",
                "Configured DSH command not found or not executable",
            ));
        } else if let Some(bin) = resolve_executable("dsh", &bin_candidates("dsh", &extra_dirs)) {
            let args = if cfg.args.is_empty() {
                dsh_default_args
            } else {
                cfg.args.clone()
            };
            results.push(DiscoveredHarness {
                kind: HarnessKind::DeepSeekHarness,
                display_name: "DeepSeek Harness".to_owned(),
                protocol: HarnessProtocol::DshAcp,
                available: true,
                command: Some(bin),
                args,
                version: None,
                endpoint: None,
                capabilities: dsh_capabilities(),
                note: Some("DSH ACP over stdio (`dsh --profile acp`)".to_owned()),
            });
        } else if let Some((repo_root, runtime_bin, default_repo_args, repo_version)) =
            discover_dsh_local_repo(&extra_dirs)
        {
            let args = if cfg.args.is_empty() {
                default_repo_args
            } else {
                cfg.args.clone()
            };
            results.push(DiscoveredHarness {
                kind: HarnessKind::DeepSeekHarness,
                display_name: "DeepSeek Harness".to_owned(),
                protocol: HarnessProtocol::DshAcp,
                available: true,
                command: Some(runtime_bin),
                args,
                version: repo_version,
                endpoint: None,
                capabilities: dsh_capabilities(),
                note: Some(format!("DSH workspace at {}", repo_root.display())),
            });
        } else {
            results.push(DiscoveredHarness {
                kind: HarnessKind::DeepSeekHarness,
                display_name: "DeepSeek Harness".to_owned(),
                protocol: HarnessProtocol::DshAcp,
                available: false,
                command: None,
                args: if cfg.args.is_empty() {
                    dsh_default_args
                } else {
                    cfg.args.clone()
                },
                version: None,
                endpoint: None,
                capabilities: dsh_capabilities(),
                note: Some("`dsh` not found in PATH or ~/workspace/deepseek-harness".to_owned()),
            });
        }
    } else if let Some(bin) = resolve_executable("dsh", &bin_candidates("dsh", &extra_dirs)) {
        results.push(DiscoveredHarness {
            kind: HarnessKind::DeepSeekHarness,
            display_name: "DeepSeek Harness".to_owned(),
            protocol: HarnessProtocol::DshAcp,
            available: true,
            command: Some(bin),
            args: dsh_default_args,
            version: None,
            endpoint: None,
            capabilities: dsh_capabilities(),
            note: Some("DSH ACP over stdio (`dsh --profile acp`)".to_owned()),
        });
    } else if let Some((repo_root, runtime_bin, args, repo_version)) =
        discover_dsh_local_repo(&extra_dirs)
    {
        results.push(DiscoveredHarness {
            kind: HarnessKind::DeepSeekHarness,
            display_name: "DeepSeek Harness".to_owned(),
            protocol: HarnessProtocol::DshAcp,
            available: true,
            command: Some(runtime_bin),
            args,
            version: repo_version,
            endpoint: None,
            capabilities: dsh_capabilities(),
            note: Some(format!("DSH workspace at {}", repo_root.display())),
        });
    } else {
        results.push(DiscoveredHarness {
            kind: HarnessKind::DeepSeekHarness,
            display_name: "DeepSeek Harness".to_owned(),
            protocol: HarnessProtocol::DshAcp,
            available: false,
            command: None,
            args: dsh_default_args,
            version: None,
            endpoint: None,
            capabilities: dsh_capabilities(),
            note: Some("`dsh` not found in PATH or ~/workspace/deepseek-harness".to_owned()),
        });
    }

    // 3. Claude Code (requires ACP stdio adapter `claude-agent-acp` / `claude-code-acp`)
    results.push(probe_adapter_acp_harness(
        HarnessKind::ClaudeCode,
        "Claude Code",
        &["claude-agent-acp", "claude-code-acp"],
        "claude",
        find_custom_config(custom, &["claude-code", "claude"]),
        &extra_dirs,
    ));

    // 4. Codex (requires ACP stdio adapter `codex-acp`)
    results.push(probe_adapter_acp_harness(
        HarnessKind::Codex,
        "Codex",
        &["codex-acp"],
        "codex",
        find_custom_config(custom, &["codex"]),
        &extra_dirs,
    ));

    // 5. Gemini CLI (`gemini --experimental-acp`)
    results.push(probe_acp_harness(
        HarnessKind::Custom("gemini".to_owned()),
        "Gemini CLI",
        "gemini",
        &["--experimental-acp"],
        find_custom_config(custom, &["gemini"]),
        &extra_dirs,
    ));

    // 6. OpenCode (`opencode acp`)
    results.push(probe_acp_harness(
        HarnessKind::Custom("opencode".to_owned()),
        "OpenCode",
        "opencode",
        &["acp"],
        find_custom_config(custom, &["opencode"]),
        &extra_dirs,
    ));

    // 7. User-configured generic ACP or arbitrary custom ACP executables.
    if let Some(cfg) = find_custom_config(custom, &["acp"]) {
        results.push(build_configured_harness(
            HarnessKind::Acp,
            "Custom ACP",
            HarnessProtocol::Acp,
            acp_capabilities(),
            cfg,
            &[],
            || None,
            "Configured custom ACP stdio agent",
            "Configured ACP command not found or not executable",
        ));
    }

    for (key, cfg) in custom {
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "pi" | "dsh"
                | "deepseek-harness"
                | "claude"
                | "claude-code"
                | "codex"
                | "gemini"
                | "opencode"
                | "acp"
        ) {
            continue;
        }
        results.push(build_configured_harness(
            HarnessKind::Custom(key.clone()),
            key,
            HarnessProtocol::Acp,
            acp_capabilities(),
            cfg,
            &[],
            || None,
            "Configured custom ACP executable",
            "Configured custom command not found or not executable",
        ));
    }

    results
}

/// Async discovery honoring `Preferences.effective_custom_harnesses()`, probing `--version`
/// for each available harness with a short timeout (preserving pre-resolved metadata such as
/// local DSH `package.json` version).
pub async fn discover_harnesses_async_with_configs(
    custom: &BTreeMap<String, CustomHarnessConfig>,
) -> Vec<DiscoveredHarness> {
    let harnesses = discover_harnesses_with_configs(custom);
    let futures = harnesses.into_iter().map(|mut item| async move {
        if item.available
            && item.version.is_none()
            && let Some(cmd) = item.command.clone()
        {
            item.version = probe_binary_version(&cmd).await;
        }
        item
    });
    futures::future::join_all(futures).await
}

fn has_flag_pair(args: &[String], flag: &str, value: &str) -> bool {
    args.windows(2)
        .any(|pair| pair[0] == flag && pair[1] == value)
}

fn is_acp_stdio_args(args: &[String]) -> bool {
    has_flag_pair(args, "--profile", "acp")
        || args
            .iter()
            .any(|a| a == "--experimental-acp" || a == "--acp")
        || args.last().is_some_and(|a| a == "acp")
}

/// Probe a user-configured harness command and arguments with a short timeout and zero
/// lingering child processes.
///
/// Used by Settings > Harnesses "Test Connection" to verify that the command resolves and runs.
pub async fn test_harness_command(command: &Path, args: &[String]) -> CoreResult<String> {
    if command.as_os_str().is_empty() {
        return Err(CoreError::InvalidArgument(
            "harness command cannot be empty".to_owned(),
        ));
    }

    let resolved =
        resolve_custom_command(command).ok_or_else(|| CoreError::HarnessUnavailable {
            harness: command.display().to_string(),
            reason: format!(
                "executable `{}` not found or not executable",
                command.display()
            ),
        })?;

    // For ACP stdio invocations (including wrapper launchers like `pnpm --dir ... dsh --profile acp`),
    // perform a live JSON-RPC `initialize` handshake so the server responds immediately instead of hanging on stdin.
    if is_acp_stdio_args(args) {
        match probe_acp_initialize(&resolved, args, Duration::from_secs(8)).await {
            Ok(msg) => return Ok(msg),
            Err(acp_err) => {
                // Fall back to `--version` only for direct binary invocations without wrapper args.
                let is_direct_flag = args == ["--profile", "acp"]
                    || args == ["--experimental-acp"]
                    || args == ["--acp"]
                    || args == ["acp"];
                if is_direct_flag
                    && let Ok(ver_out) = run_command_with_timeout(
                        &resolved,
                        &["--version".to_owned()],
                        Duration::from_secs(3),
                    )
                    .await
                {
                    return Ok(ver_out);
                }
                return Err(acp_err);
            }
        }
    }

    // For bare commands or Pi RPC flags (`--mode rpc`, optionally with extra flags), probe
    // `--version` first because the RPC server waits indefinitely on stdin.
    let has_pi_rpc_flag = args.windows(2).any(|w| w[0] == "--mode" && w[1] == "rpc");
    let prefer_version_probe = args.is_empty() || has_pi_rpc_flag;

    if prefer_version_probe
        && let Ok(ver_out) =
            run_command_with_timeout(&resolved, &["--version".to_owned()], Duration::from_secs(3))
                .await
    {
        return Ok(ver_out);
    }

    run_command_with_timeout(&resolved, args, Duration::from_secs(3)).await
}

async fn probe_acp_initialize(
    binary: &Path,
    args: &[String],
    timeout: Duration,
) -> CoreResult<String> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| CoreError::HarnessUnavailable {
        harness: binary.display().to_string(),
        reason: format!("failed to spawn `{}`: {err}", binary.display()),
    })?;

    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut err) = stderr {
            let _ = err.take(8192).read_to_end(&mut buf).await;
        }
        buf
    });

    if let Some(ref mut sin) = stdin {
        let init_req = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{},"clientInfo":{"name":"amazme-probe","version":""#,
            env!("CARGO_PKG_VERSION"),
            r#""}}}"#,
            "\n"
        );
        let _ = sin.write_all(init_req.as_bytes()).await;
        let _ = sin.flush().await;
    }

    let read_fut = async {
        let out = stdout?;
        let mut reader = BufReader::new(out);
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) => return None,
                Ok(_) => {
                    let trimmed = line.trim();
                    if !trimmed.starts_with('{') {
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
                        && val.get("id").and_then(Value::as_i64) == Some(1)
                    {
                        return Some(val);
                    }
                }
                Err(_) => return None,
            }
        }
    };

    let probe_result = tokio::time::timeout(timeout, read_fut).await;
    drop(stdin);
    // Give wrapper launchers (e.g. `pnpm` -> `node`/`dsh`) a brief window to exit cleanly on stdin EOF
    // before force-killing, preventing orphaned grandchildren.
    if tokio::time::timeout(Duration::from_millis(150), child.wait())
        .await
        .is_err()
    {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    let stderr_bytes = stderr_task.await.unwrap_or_default();
    let stderr_line = first_non_empty_line(&stderr_bytes);

    match probe_result {
        Ok(Some(val)) => {
            if let Some(err_obj) = val.get("error") {
                let detail = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("ACP initialize rejected");
                return Err(CoreError::HarnessUnavailable {
                    harness: binary.display().to_string(),
                    reason: detail.to_owned(),
                });
            }
            let info = val
                .get("result")
                .and_then(|r| r.get("agentInfo").or_else(|| r.get("serverInfo")));
            let name = info.and_then(|i| i.get("name")).and_then(Value::as_str);
            let version = info.and_then(|i| i.get("version")).and_then(Value::as_str);
            let summary = match (name, version) {
                (Some(n), Some(v)) if !v.is_empty() => format!("ACP OK ({n} {v})"),
                (Some(n), _) => format!("ACP OK ({n})"),
                _ => format!("ACP OK ({})", binary.display()),
            };
            Ok(summary)
        }
        Ok(None) => {
            let detail = stderr_line
                .unwrap_or_else(|| "process exited without ACP initialize response".to_owned());
            Err(CoreError::HarnessUnavailable {
                harness: binary.display().to_string(),
                reason: detail,
            })
        }
        Err(_) => Err(CoreError::Transport(format!(
            "harness command `{}` timed out after {}s",
            binary.display(),
            timeout.as_secs()
        ))),
    }
}

async fn run_command_with_timeout(
    binary: &Path,
    args: &[String],
    timeout: Duration,
) -> CoreResult<String> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn().map_err(|err| CoreError::HarnessUnavailable {
        harness: binary.display().to_string(),
        reason: format!("failed to spawn `{}`: {err}", binary.display()),
    })?;

    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut out) = stdout {
            let _ = out.take(8192).read_to_end(&mut buf).await;
        }
        buf
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut err) = stderr {
            let _ = err.take(8192).read_to_end(&mut buf).await;
        }
        buf
    });

    let status = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(err)) => {
            stdout_task.abort();
            stderr_task.abort();
            return Err(CoreError::Io(err));
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            stdout_task.abort();
            stderr_task.abort();
            return Err(CoreError::Transport(format!(
                "harness command `{}` timed out after {}s",
                binary.display(),
                timeout.as_secs()
            )));
        }
    };

    let stdout_bytes = stdout_task.await.unwrap_or_default();
    let stderr_bytes = stderr_task.await.unwrap_or_default();
    let stdout_line = first_non_empty_line(&stdout_bytes);
    let stderr_line = first_non_empty_line(&stderr_bytes);

    if status.success() {
        Ok(stdout_line
            .or(stderr_line)
            .unwrap_or_else(|| format!("OK ({})", binary.display())))
    } else {
        let detail = stderr_line
            .or(stdout_line)
            .unwrap_or_else(|| format!("exit status {status}"));
        Err(CoreError::HarnessUnavailable {
            harness: binary.display().to_string(),
            reason: format!("command exited with {status}: {detail}"),
        })
    }
}

fn first_non_empty_line(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| {
            let truncated: String = line.chars().take(160).collect();
            truncated
        })
}

fn find_custom_config<'a>(
    custom: &'a BTreeMap<String, CustomHarnessConfig>,
    keys: &[&str],
) -> Option<&'a CustomHarnessConfig> {
    for target in keys {
        if let Some((_, cfg)) = custom.iter().find(|(k, _)| k.eq_ignore_ascii_case(target)) {
            return Some(cfg);
        }
    }
    None
}

fn resolve_custom_command(command: &Path) -> Option<PathBuf> {
    if command.as_os_str().is_empty() {
        return None;
    }
    if is_executable_file(command) {
        return Some(command.to_path_buf());
    }
    which::which(command).ok()
}

fn disabled_harness(
    kind: HarnessKind,
    display_name: &str,
    protocol: HarnessProtocol,
    capabilities: HarnessCapabilities,
    cfg: &CustomHarnessConfig,
    default_args: &[String],
) -> DiscoveredHarness {
    let command = if cfg.command.as_os_str().is_empty() {
        None
    } else {
        Some(cfg.command.clone())
    };
    let args = if cfg.args.is_empty() {
        default_args.to_vec()
    } else {
        cfg.args.clone()
    };
    DiscoveredHarness {
        kind,
        display_name: display_name.to_owned(),
        protocol,
        available: false,
        command,
        args,
        version: None,
        endpoint: None,
        capabilities,
        note: Some("Disabled in preferences".to_owned()),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_configured_harness<F>(
    kind: HarnessKind,
    display_name: &str,
    protocol: HarnessProtocol,
    capabilities: HarnessCapabilities,
    cfg: &CustomHarnessConfig,
    default_args: &[String],
    fallback_lookup: F,
    ok_note: &str,
    missing_note: &str,
) -> DiscoveredHarness
where
    F: FnOnce() -> Option<PathBuf>,
{
    if !cfg.enabled {
        return disabled_harness(
            kind,
            display_name,
            protocol,
            capabilities,
            cfg,
            default_args,
        );
    }

    let args = if cfg.args.is_empty() {
        default_args.to_vec()
    } else {
        cfg.args.clone()
    };

    let command = if cfg.command.as_os_str().is_empty() {
        fallback_lookup()
    } else {
        resolve_custom_command(&cfg.command)
    };
    let available = command.is_some();
    let note = if available {
        Some(ok_note.to_owned())
    } else if !cfg.command.as_os_str().is_empty() {
        Some(format!(
            "Configured command `{}` not found or not executable",
            cfg.command.display()
        ))
    } else {
        Some(missing_note.to_owned())
    };

    DiscoveredHarness {
        kind,
        display_name: display_name.to_owned(),
        protocol,
        available,
        command,
        args,
        version: None,
        endpoint: None,
        capabilities,
        note,
    }
}

fn probe_adapter_acp_harness(
    kind: HarnessKind,
    display_name: &str,
    adapter_bins: &[&str],
    raw_cli_bin: &str,
    custom_cfg: Option<&CustomHarnessConfig>,
    extra_dirs: &[PathBuf],
) -> DiscoveredHarness {
    if let Some(cfg) = custom_cfg {
        if !cfg.enabled {
            return disabled_harness(
                kind,
                display_name,
                HarnessProtocol::Acp,
                acp_capabilities(),
                cfg,
                &[],
            );
        }
        if !cfg.command.as_os_str().is_empty() {
            return build_configured_harness(
                kind,
                display_name,
                HarnessProtocol::Acp,
                acp_capabilities(),
                cfg,
                &[],
                || None,
                "Configured ACP stdio adapter",
                "Configured ACP adapter not found or not executable",
            );
        }
    }

    let adapter_bin = adapter_bins
        .iter()
        .find_map(|bin| resolve_executable(bin, &bin_candidates(bin, extra_dirs)));

    if let Some(bin) = adapter_bin {
        let args = custom_cfg.map(|c| c.args.clone()).unwrap_or_default();
        return DiscoveredHarness {
            kind,
            display_name: display_name.to_owned(),
            protocol: HarnessProtocol::Acp,
            available: true,
            command: Some(bin),
            args,
            version: None,
            endpoint: None,
            capabilities: acp_capabilities(),
            note: Some("ACP stdio adapter detected".to_owned()),
        };
    }

    // Be honest: raw `claude` / `codex` CLIs do not natively speak ACP v1 over stdio.
    let raw_cli = resolve_executable(raw_cli_bin, &bin_candidates(raw_cli_bin, extra_dirs));
    let expected_adapter = adapter_bins.first().copied().unwrap_or(raw_cli_bin);
    if let Some(cli_path) = raw_cli {
        DiscoveredHarness {
            kind,
            display_name: display_name.to_owned(),
            protocol: HarnessProtocol::Unknown,
            available: false,
            command: Some(cli_path),
            args: Vec::new(),
            version: None,
            endpoint: None,
            capabilities: HarnessCapabilities::default(),
            note: Some(format!(
                "`{raw_cli_bin}` CLI detected, but `{expected_adapter}` ACP adapter is not installed"
            )),
        }
    } else {
        DiscoveredHarness {
            kind,
            display_name: display_name.to_owned(),
            protocol: HarnessProtocol::Acp,
            available: false,
            command: None,
            args: Vec::new(),
            version: None,
            endpoint: None,
            capabilities: acp_capabilities(),
            note: Some(format!("`{expected_adapter}` not found in PATH")),
        }
    }
}

fn probe_acp_harness(
    kind: HarnessKind,
    display_name: &str,
    bin_name: &str,
    default_args: &[&str],
    custom_cfg: Option<&CustomHarnessConfig>,
    extra_dirs: &[PathBuf],
) -> DiscoveredHarness {
    let default_owned: Vec<String> = default_args.iter().map(|s| (*s).to_owned()).collect();
    if let Some(cfg) = custom_cfg {
        return build_configured_harness(
            kind,
            display_name,
            HarnessProtocol::Acp,
            acp_capabilities(),
            cfg,
            &default_owned,
            || resolve_executable(bin_name, &bin_candidates(bin_name, extra_dirs)),
            "ACP stdio agent detected",
            &format!("`{bin_name}` not found in PATH"),
        );
    }

    let found = resolve_executable(bin_name, &bin_candidates(bin_name, extra_dirs));
    let available = found.is_some();
    DiscoveredHarness {
        kind,
        display_name: display_name.to_owned(),
        protocol: HarnessProtocol::Acp,
        available,
        command: found,
        args: default_owned,
        version: None,
        endpoint: None,
        capabilities: acp_capabilities(),
        note: if available {
            Some("ACP stdio agent detected".to_owned())
        } else {
            Some(format!("`{bin_name}` not found in PATH"))
        },
    }
}

fn common_search_dirs() -> Vec<PathBuf> {
    let mut dirs_list = Vec::new();
    if let Some(home) = dirs::home_dir() {
        dirs_list.push(home.join(".local").join("bin"));
        dirs_list.push(home.join(".pi").join("agent").join("bin"));
        dirs_list.push(home.join(".cargo").join("bin"));
        dirs_list.push(home.join(".npm-global").join("bin"));
        dirs_list.push(home.join("bin"));
    }
    #[cfg(unix)]
    {
        dirs_list.push(PathBuf::from("/opt/homebrew/bin"));
        dirs_list.push(PathBuf::from("/usr/local/bin"));
    }
    dirs_list
}

fn bin_candidates(bin_name: &str, extra_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::with_capacity(extra_dirs.len() * 2);
    for dir in extra_dirs {
        out.push(dir.join(bin_name));
        #[cfg(windows)]
        {
            out.push(dir.join(format!("{bin_name}.exe")));
            out.push(dir.join(format!("{bin_name}.cmd")));
        }
    }
    out
}

fn resolve_executable(bin_name: &str, explicit_candidates: &[PathBuf]) -> Option<PathBuf> {
    if let Ok(found) = which::which(bin_name) {
        return Some(found);
    }
    for candidate in explicit_candidates {
        if is_executable_file(candidate) {
            return Some(candidate.clone());
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn read_dsh_package_version(repo: &Path) -> Option<String> {
    for pkg_json in [
        repo.join("package.json"),
        repo.join("packages")
            .join("acp")
            .join("acp")
            .join("package.json"),
    ] {
        if let Ok(raw) = std::fs::read_to_string(&pkg_json)
            && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(ver) = parsed.get("version").and_then(serde_json::Value::as_str)
            && !ver.trim().is_empty()
        {
            return Some(format!("{} (workspace)", ver.trim()));
        }
    }
    None
}

fn discover_dsh_local_repo(
    extra_dirs: &[PathBuf],
) -> Option<(PathBuf, PathBuf, Vec<String>, Option<String>)> {
    let mut repo_candidates = Vec::new();
    if let Ok(env_dir) = std::env::var("DSH_REPO_DIR")
        && !env_dir.trim().is_empty()
    {
        repo_candidates.push(PathBuf::from(env_dir));
    }
    if let Some(home) = dirs::home_dir() {
        repo_candidates.push(home.join("workspace").join("deepseek-harness"));
    }

    let pnpm = resolve_executable("pnpm", &bin_candidates("pnpm", extra_dirs))?;
    for repo in repo_candidates {
        let acp_pkg = repo.join("packages").join("acp").join("acp");
        if !acp_pkg.is_dir() {
            continue;
        }
        let version = read_dsh_package_version(&repo);
        let args = vec![
            "--dir".to_owned(),
            repo.display().to_string(),
            "run".to_owned(),
            "--silent".to_owned(),
            "dsh".to_owned(),
            "--profile".to_owned(),
            "acp".to_owned(),
        ];
        return Some((repo, pnpm, args, version));
    }
    None
}

async fn probe_binary_version(binary: &Path) -> Option<String> {
    let mut cmd = Command::new(binary);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_millis(1500), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_owned())
        .filter(|line| line.len() <= 120)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_returns_all_known_harnesses_without_panicking() {
        let discovered = discover_harnesses();
        assert!(discovered.len() >= 6);
        assert!(discovered.iter().any(|h| h.kind == HarnessKind::Pi));
        assert!(
            discovered
                .iter()
                .any(|h| h.kind == HarnessKind::DeepSeekHarness)
        );
        assert!(discovered.iter().any(|h| h.kind == HarnessKind::ClaudeCode));
        assert!(discovered.iter().any(|h| h.kind == HarnessKind::Codex));

        // Verify DSH never uses the broken `packages/acp/acp/lib/index.js` entry or bare `acp`.
        if let Some(dsh) = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::DeepSeekHarness)
        {
            assert!(
                dsh.args.windows(2).any(|w| w == ["--profile", "acp"]),
                "DSH args must include `--profile acp`, got {:?}",
                dsh.args
            );
            if dsh.available
                && let Some(ver) = &dsh.version
            {
                assert!(
                    !ver.starts_with('v'),
                    "DSH version should reflect DSH package metadata, not Node version: {ver}"
                );
            }
        }

        // Verify ClaudeCode/Codex are never falsely marked available with raw CLI and Unknown protocol.
        for item in &discovered {
            if matches!(item.kind, HarnessKind::ClaudeCode | HarnessKind::Codex)
                && item.protocol == HarnessProtocol::Unknown
            {
                assert!(!item.available);
            }
        }
    }

    #[test]
    fn capabilities_are_honest_per_protocol() {
        let pi = pi_capabilities();
        assert!(
            pi.supports_fork && pi.supports_tree && pi.supports_steer && pi.supports_compaction
        );

        let dsh = dsh_capabilities();
        assert!(!dsh.supports_fork && !dsh.supports_tree && dsh.supports_approval);

        let acp = acp_capabilities();
        assert!(!acp.supports_fork && acp.supports_approval);
    }

    #[test]
    fn discover_harnesses_with_configs_respects_command_args_and_enabled() {
        let python = which::which("python3").expect("python3 available");
        let mut custom = BTreeMap::new();
        custom.insert(
            "pi".to_owned(),
            CustomHarnessConfig {
                command: python.clone(),
                args: vec!["-u".to_owned(), "--mode".to_owned(), "rpc".to_owned()],
                enabled: true,
            },
        );
        custom.insert(
            "deepseek-harness".to_owned(),
            CustomHarnessConfig {
                command: python.clone(),
                args: vec!["--profile".to_owned(), "acp".to_owned()],
                enabled: false,
            },
        );
        custom.insert(
            "my-agent".to_owned(),
            CustomHarnessConfig {
                command: python.clone(),
                args: vec!["agent.py".to_owned(), "--acp".to_owned()],
                enabled: true,
            },
        );
        custom.insert(
            "disabled-agent".to_owned(),
            CustomHarnessConfig {
                command: python.clone(),
                args: vec!["disabled.py".to_owned()],
                enabled: false,
            },
        );

        let discovered = discover_harnesses_with_configs(&custom);

        let pi = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::Pi)
            .expect("pi entry");
        assert!(pi.available);
        assert_eq!(pi.command.as_ref(), Some(&python));
        assert_eq!(pi.args, vec!["-u", "--mode", "rpc"]);

        let dsh = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::DeepSeekHarness)
            .expect("dsh entry");
        assert!(!dsh.available);
        assert!(
            dsh.note
                .as_deref()
                .unwrap_or("")
                .to_ascii_lowercase()
                .contains("disabled")
        );

        let custom_agent = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::Custom("my-agent".to_owned()))
            .expect("custom agent entry");
        assert!(custom_agent.available);
        assert_eq!(custom_agent.command.as_ref(), Some(&python));
        assert_eq!(custom_agent.args, vec!["agent.py", "--acp"]);

        let disabled_agent = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::Custom("disabled-agent".to_owned()))
            .expect("disabled custom entry");
        assert!(!disabled_agent.available);
    }

    #[test]
    fn canonical_slug_overrides_legacy_alias_in_custom_configs() {
        let python = which::which("python3").expect("python3 available");
        let mut custom = BTreeMap::new();
        custom.insert(
            "dsh".to_owned(),
            CustomHarnessConfig {
                command: PathBuf::from("/legacy/missing/dsh"),
                args: vec!["--legacy".to_owned()],
                enabled: true,
            },
        );
        custom.insert(
            "deepseek-harness".to_owned(),
            CustomHarnessConfig {
                command: python.clone(),
                args: vec!["--profile".to_owned(), "acp".to_owned()],
                enabled: true,
            },
        );
        custom.insert(
            "claude".to_owned(),
            CustomHarnessConfig {
                command: PathBuf::from("/legacy/missing/claude-acp"),
                args: Vec::new(),
                enabled: true,
            },
        );
        custom.insert(
            "claude-code".to_owned(),
            CustomHarnessConfig {
                command: python.clone(),
                args: vec!["--acp".to_owned()],
                enabled: true,
            },
        );

        let discovered = discover_harnesses_with_configs(&custom);

        let dsh = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::DeepSeekHarness)
            .expect("dsh entry");
        assert!(dsh.available);
        assert_eq!(dsh.command.as_ref(), Some(&python));
        assert_eq!(dsh.args, vec!["--profile", "acp"]);

        let claude = discovered
            .iter()
            .find(|h| h.kind == HarnessKind::ClaudeCode)
            .expect("claude entry");
        assert!(claude.available);
        assert_eq!(claude.command.as_ref(), Some(&python));
        assert_eq!(claude.args, vec!["--acp"]);
    }

    #[tokio::test]
    async fn test_harness_command_verifies_valid_missing_and_failing_commands() {
        let python = which::which("python3").expect("python3 available");
        let ok_msg = test_harness_command(
            &python,
            &["-c".to_owned(), "print('harness-ok')".to_owned()],
        )
        .await
        .expect("valid command succeeds");
        assert_eq!(ok_msg, "harness-ok");

        let missing = test_harness_command(Path::new("/definitely/missing/amazme-bin"), &[]).await;
        assert!(matches!(missing, Err(CoreError::HarnessUnavailable { .. })));

        let failing = test_harness_command(
            &python,
            &["-c".to_owned(), "import sys; sys.exit(2)".to_owned()],
        )
        .await;
        assert!(matches!(failing, Err(CoreError::HarnessUnavailable { .. })));

        // Verify timeout kills and reaps the child cleanly.
        let timed_out = run_command_with_timeout(
            &python,
            &["-c".to_owned(), "import time; time.sleep(10)".to_owned()],
            Duration::from_millis(150),
        )
        .await;
        assert!(matches!(timed_out, Err(CoreError::Transport(_))));

        // Verify wrapped ACP stdio commands (like `pnpm --dir <repo> run --silent dsh --profile acp`)
        // perform a live JSON-RPC `initialize` probe and respond quickly without hanging.
        let acp_script = concat!(
            "import json, sys\n",
            "for line in sys.stdin:\n",
            "    req = json.loads(line)\n",
            "    if req.get('method') == 'initialize':\n",
            "        sys.stdout.write(json.dumps({'jsonrpc':'2.0','id':req['id'],'result':{'protocolVersion':1,'agentInfo':{'name':'mock-dsh','version':'1.2.3'}}}) + '\\n')\n",
            "        sys.stdout.flush()\n",
        );
        let acp_ok = test_harness_command(
            &python,
            &[
                "-c".to_owned(),
                acp_script.to_owned(),
                "--profile".to_owned(),
                "acp".to_owned(),
            ],
        )
        .await
        .expect("wrapped ACP initialize probe succeeds");
        assert!(acp_ok.contains("mock-dsh") && acp_ok.contains("1.2.3"));

        // Verify `--mode rpc` with additional custom args probes `--version` instead of hanging on stdin.
        let pi_ok = test_harness_command(
            &python,
            &[
                "--mode".to_owned(),
                "rpc".to_owned(),
                "--no-session".to_owned(),
            ],
        )
        .await
        .expect("pi rpc with extra flags probes --version cleanly");
        assert!(pi_ok.to_ascii_lowercase().contains("python"));
    }

    #[tokio::test]
    async fn real_discovered_dsh_test_harness_command_if_installed() {
        let discovered = discover_harnesses();
        let Some(dsh) = discovered
            .into_iter()
            .find(|h| h.kind == HarnessKind::DeepSeekHarness && h.available)
        else {
            return;
        };
        let Some(cmd) = dsh.command else {
            return;
        };
        let msg = test_harness_command(&cmd, &dsh.args)
            .await
            .expect("real discovered DSH test_harness_command should succeed");
        assert!(
            msg.contains("ACP OK"),
            "unexpected DSH probe message: {msg}"
        );
    }
}
