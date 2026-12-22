//! Local environment discovery for installed coding-agent harnesses and workspaces.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use amazme_core::{DiscoveredHarness, HarnessCapabilities, HarnessKind, HarnessProtocol};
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
    discover_harnesses_with_custom(&BTreeMap::new())
}

/// Local discovery honoring user-configured `Preferences.custom_harness_paths`.
pub fn discover_harnesses_with_custom(
    custom_paths: &BTreeMap<String, PathBuf>,
) -> Vec<DiscoveredHarness> {
    let extra_dirs = common_search_dirs();
    let mut results = Vec::new();

    // 1. Pi (`pi --mode rpc`)
    let pi_custom = custom_executable(custom_paths, "pi");
    let pi_candidates = bin_candidates("pi", &extra_dirs);
    let pi_bin = pi_custom.or_else(|| resolve_executable("pi", &pi_candidates));
    results.push(DiscoveredHarness {
        kind: HarnessKind::Pi,
        display_name: "Pi".to_owned(),
        protocol: HarnessProtocol::PiRpc,
        available: pi_bin.is_some(),
        command: pi_bin.clone(),
        args: vec!["--mode".to_owned(), "rpc".to_owned()],
        version: None,
        endpoint: None,
        capabilities: pi_capabilities(),
        note: if pi_bin.is_some() {
            Some("JSONL RPC over stdio".to_owned())
        } else {
            Some("`pi` not found in PATH or ~/.local/bin".to_owned())
        },
    });

    // 2. DeepSeek Harness (`dsh --profile acp` or local workspace checkout via `pnpm --dir <repo> run --silent dsh --profile acp`)
    let dsh_custom = custom_executable(custom_paths, "dsh")
        .or_else(|| custom_executable(custom_paths, "deepseek-harness"));
    let dsh_bin =
        dsh_custom.or_else(|| resolve_executable("dsh", &bin_candidates("dsh", &extra_dirs)));
    if let Some(bin) = dsh_bin {
        results.push(DiscoveredHarness {
            kind: HarnessKind::DeepSeekHarness,
            display_name: "DeepSeek Harness".to_owned(),
            protocol: HarnessProtocol::DshAcp,
            available: true,
            command: Some(bin),
            args: vec!["--profile".to_owned(), "acp".to_owned()],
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
            args: vec!["--profile".to_owned(), "acp".to_owned()],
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
        custom_paths,
        "claude",
        &extra_dirs,
    ));

    // 4. Codex (requires ACP stdio adapter `codex-acp`)
    results.push(probe_adapter_acp_harness(
        HarnessKind::Codex,
        "Codex",
        &["codex-acp"],
        "codex",
        custom_paths,
        "codex",
        &extra_dirs,
    ));

    // 5. Gemini CLI (`gemini --experimental-acp`)
    results.push(probe_acp_harness(
        HarnessKind::Custom("gemini".to_owned()),
        "Gemini CLI",
        "gemini",
        &["--experimental-acp"],
        custom_executable(custom_paths, "gemini"),
        &extra_dirs,
    ));

    // 6. OpenCode (`opencode acp`)
    results.push(probe_acp_harness(
        HarnessKind::Custom("opencode".to_owned()),
        "OpenCode",
        "opencode",
        &["acp"],
        custom_executable(custom_paths, "opencode"),
        &extra_dirs,
    ));

    // 7. User-configured generic ACP or custom ACP executables from `Preferences.custom_harness_paths`
    if let Some(acp_bin) = custom_executable(custom_paths, "acp") {
        results.push(DiscoveredHarness {
            kind: HarnessKind::Acp,
            display_name: "Custom ACP".to_owned(),
            protocol: HarnessProtocol::Acp,
            available: true,
            command: Some(acp_bin),
            args: Vec::new(),
            version: None,
            endpoint: None,
            capabilities: acp_capabilities(),
            note: Some("Configured custom ACP stdio agent".to_owned()),
        });
    }

    for (key, path) in custom_paths {
        let lower = key.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "pi" | "dsh" | "deepseek-harness" | "claude" | "codex" | "gemini" | "opencode" | "acp"
        ) {
            continue;
        }
        if is_executable_file(path) {
            results.push(DiscoveredHarness {
                kind: HarnessKind::Custom(key.clone()),
                display_name: key.clone(),
                protocol: HarnessProtocol::Acp,
                available: true,
                command: Some(path.clone()),
                args: Vec::new(),
                version: None,
                endpoint: None,
                capabilities: acp_capabilities(),
                note: Some("Configured custom ACP executable".to_owned()),
            });
        }
    }

    results
}

/// Async discovery that also probes `--version` for each available harness with a short timeout
/// (preserving pre-resolved metadata such as local DSH `package.json` version).
pub async fn discover_harnesses_async() -> Vec<DiscoveredHarness> {
    discover_harnesses_async_with_custom(&BTreeMap::new()).await
}

/// Async discovery honoring `Preferences.custom_harness_paths`.
pub async fn discover_harnesses_async_with_custom(
    custom_paths: &BTreeMap<String, PathBuf>,
) -> Vec<DiscoveredHarness> {
    let harnesses = discover_harnesses_with_custom(custom_paths);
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

fn custom_executable(custom_paths: &BTreeMap<String, PathBuf>, key: &str) -> Option<PathBuf> {
    custom_paths
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, p)| p.clone())
        .filter(|p| is_executable_file(p))
}

fn probe_adapter_acp_harness(
    kind: HarnessKind,
    display_name: &str,
    adapter_bins: &[&str],
    raw_cli_bin: &str,
    custom_paths: &BTreeMap<String, PathBuf>,
    custom_key: &str,
    extra_dirs: &[PathBuf],
) -> DiscoveredHarness {
    let custom_bin = custom_executable(custom_paths, custom_key);
    let adapter_bin = custom_bin.or_else(|| {
        adapter_bins
            .iter()
            .find_map(|bin| resolve_executable(bin, &bin_candidates(bin, extra_dirs)))
    });

    if let Some(bin) = adapter_bin {
        return DiscoveredHarness {
            kind,
            display_name: display_name.to_owned(),
            protocol: HarnessProtocol::Acp,
            available: true,
            command: Some(bin),
            args: Vec::new(),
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
    custom_override: Option<PathBuf>,
    extra_dirs: &[PathBuf],
) -> DiscoveredHarness {
    let found = custom_override
        .or_else(|| resolve_executable(bin_name, &bin_candidates(bin_name, extra_dirs)));
    let available = found.is_some();
    DiscoveredHarness {
        kind,
        display_name: display_name.to_owned(),
        protocol: HarnessProtocol::Acp,
        available,
        command: found,
        args: default_args.iter().map(|s| (*s).to_owned()).collect(),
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
}
