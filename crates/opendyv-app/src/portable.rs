//! Single-tool build. No launcher, self-update, account management or background login.
use std::path::Path;
use std::process::ExitCode;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use opendyv_auth::{AuthError, Credentials, inspect_token_freshness, resolve_from_auth_file};
use opendyv_protocol::ClientEvent;

use crate::{McpArgs, mcp};

const ACTION_GUIDANCE: &str = concat!(
    "When consistent with the task and permissions, batch independent, reversible actions on the current screen ",
    "in one sequence. Enter each field as a single text string, preserving case. Avoid waiting between known ",
    "fields. Check the new screen after transitions and verify the values and selections before submitting. ",
    "Stop if uncertain and respect all confirmation requirements."
);

/// The caller's validated prompt takes priority over the optional execution advice.
pub fn guide_task(prompt: &mut String) {
    if prompt.ends_with(ACTION_GUIDANCE) {
        return;
    }
    let original_len = prompt.len();
    prompt.push(' ');
    prompt.push_str(ACTION_GUIDANCE);
    if ClientEvent::text_prompt(prompt.as_str()).to_wire_bytes().is_err() {
        prompt.truncate(original_len);
    }
}

pub fn prepare() -> Result<()> {
    // MinGW already embeds its own manifest. Select PerMonitorV2 before creating any windows.
    #[cfg(all(feature = "portable-mcp", windows, target_env = "gnu"))]
    {
        use windows_sys::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        // SAFETY: valid predefined DPI context. No worker threads or windows exist yet.
        if unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) } == 0 {
            return Err(std::io::Error::last_os_error()).context("setting per-monitor DPI awareness");
        }
    }
    let exe = std::env::current_exe()?;
    let root = exe.parent().context("missing executable directory")?;
    let temp = root.join("temp");
    std::fs::create_dir_all(&temp)?;
    ensure!(temp.canonicalize()? == root.canonicalize()?.join("temp"), "unexpected temp directory");
    // SAFETY: Called before starting Tokio or any worker threads. Child process environment only.
    unsafe {
        for key in ["TEMP", "TMP", "TMPDIR"] {
            std::env::set_var(key, &temp);
        }
        std::env::set_var("OPENDYV_CONFIG_DIR", root.join("config"));
        std::env::set_var("OPENDYV_NO_UPDATE_CHECK", "1");
    }
    Ok(())
}

pub fn credentials(path: &Path) -> Result<Credentials, AuthError> {
    let creds = resolve_from_auth_file(path)?;
    let freshness = inspect_token_freshness(&creds.access_token);
    if !freshness.is_valid() && !freshness.is_near_expiry() {
        return Err(AuthError::NotSignedIn("Renew your ChatGPT login in Codex and retry.".into()));
    }
    Ok(creds)
}

#[derive(Parser)]
struct Defaults {
    #[command(flatten)]
    args: McpArgs,
}

#[tokio::main]
pub async fn run() -> Result<ExitCode> {
    ensure!(std::env::args_os().skip(1).eq(["mcp"]), "usage: opendyv mcp");
    let args = Defaults::try_parse_from(["opendyv"])?.args;
    ensure!(args.session.signaling_url.is_none() && args.session.backend_url.is_none(), "endpoint overrides disabled");
    args.privacy.check_profile()?;
    mcp::run_portable(args.into()).await?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guidance_preserves_original_and_respects_the_encoded_size_limit() {
        let original = "Only inspect the form. Do not submit.";
        let mut task = original.to_owned();
        guide_task(&mut task);
        guide_task(&mut task);
        assert_eq!(task, format!("{original} {ACTION_GUIDANCE}"));

        let mut large = "界".repeat((opendyv_protocol::MAX_EVENT_BYTES - 320) / 3);
        assert!(ClientEvent::text_prompt(large.as_str()).to_wire_bytes().is_ok());
        let before = large.clone();
        guide_task(&mut large);
        assert_eq!(large, before);
    }

    #[test]
    fn reads_current_session_without_creating_or_refreshing_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("auth.json");
        assert!(credentials(&path).is_err());
        assert!(!path.exists());
        for (payload, valid) in [("eyJleHAiOjF9", false), ("eyJleHAiOjQxMDI0NDQ4MDB9", true)] {
            let auth = format!(r#"{{"tokens":{{"access_token":"e30.{payload}.eA"}}}}"#);
            std::fs::write(&path, &auth).unwrap();
            assert_eq!(credentials(&path).is_ok(), valid);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), auth);
        }
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }
}
