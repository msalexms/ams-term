//! SSH authentication cascade, default key discovery, and error formatting.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use ams_core::OpenSshRequest;
use ams_core::storage::{AuthMethod, expand_tilde, home_dir};
use russh::client::{Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{PrivateKey, PrivateKeyWithHashAlg, load_secret_key};

use crate::handler::SshHandler;

const DEFAULT_KEY_NAMES: [&str; 3] = ["id_ed25519", "id_ecdsa", "id_rsa"];
const MAX_KEYBOARD_INTERACTIVE_ROUNDS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthStep {
    ExplicitKey,
    Password,
    DefaultKeys,
}

/// Returns existing unencrypted-capable default key files in `~/.ssh`
/// (in preference order).
pub(crate) fn discover_default_ssh_keys() -> Vec<PathBuf> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    discover_default_ssh_keys_in(&home.join(".ssh"))
}

/// Returns existing default key files in `ssh_dir` in preference order:
/// `id_ed25519`, `id_ecdsa`, `id_rsa`. Missing directories yield an empty list.
pub(crate) fn discover_default_ssh_keys_in(ssh_dir: &Path) -> Vec<PathBuf> {
    if !ssh_dir.is_dir() {
        return Vec::new();
    }
    DEFAULT_KEY_NAMES
        .iter()
        .map(|name| ssh_dir.join(name))
        .filter(|path| path.is_file())
        .collect()
}

pub(crate) fn load_private_key(path: &str, passphrase: Option<&str>) -> anyhow::Result<PrivateKey> {
    let expanded = expand_tilde(path);
    match load_secret_key(Path::new(&expanded), passphrase) {
        Ok(key) => Ok(key),
        Err(err) => Err(anyhow::anyhow!(format_key_load_error(
            &expanded,
            passphrase.is_some(),
            &err
        ))),
    }
}

pub(crate) fn format_key_load_error(
    path: &str,
    passphrase_provided: bool,
    error: &dyn std::fmt::Display,
) -> String {
    format!(
        "Failed to load SSH private key '{path}'{}: {error}",
        if passphrase_provided {
            " (using the provided passphrase)"
        } else {
            " (no passphrase provided; encrypted keys require a passphrase)"
        }
    )
}

pub(crate) fn format_auth_failure(
    username: &str,
    host: &str,
    port: u16,
    tried: &[String],
    details: &[String],
) -> String {
    let attempted = if tried.is_empty() {
        "no authentication methods".to_string()
    } else {
        tried.join(", ")
    };
    let mut message =
        format!("SSH authentication failed for {username}@{host}:{port}. Attempted: {attempted}.");
    if !details.is_empty() {
        message.push_str(" Details: ");
        message.push_str(&details.join("; "));
        message.push('.');
    }
    message.push_str(
        " Check the username, password/passphrase, and that the private key is authorized on \
         the server.",
    );
    let had_explicit_credentials = tried
        .iter()
        .any(|method| method.contains("password") || method.contains("public key"));
    if !had_explicit_credentials {
        message.push_str(
            " No password or private key was provided; supply credentials or configure an \
             unencrypted default key in ~/.ssh (id_ed25519, id_ecdsa, id_rsa).",
        );
    }
    message
}

pub(crate) async fn authenticate_handle(
    handle: &mut Handle<SshHandler>,
    username: &str,
    host: &str,
    port: u16,
    req: &OpenSshRequest,
    auth_method: AuthMethod,
) -> anyhow::Result<()> {
    let mut tried: Vec<String> = Vec::new();
    let mut details: Vec<String> = Vec::new();
    let mut authenticated = false;

    let explicit_key_path = req
        .key_path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string);
    let password = req
        .password
        .as_deref()
        .filter(|password| !password.is_empty())
        .map(str::to_string);

    let steps: &[AuthStep] = match auth_method {
        AuthMethod::KeyFile => &[
            AuthStep::ExplicitKey,
            AuthStep::DefaultKeys,
            AuthStep::Password,
        ],
        AuthMethod::Password => &[AuthStep::Password, AuthStep::ExplicitKey],
        AuthMethod::Agent => &[
            AuthStep::ExplicitKey,
            AuthStep::DefaultKeys,
            AuthStep::Password,
        ],
        AuthMethod::Auto => &[
            AuthStep::ExplicitKey,
            AuthStep::Password,
            AuthStep::DefaultKeys,
        ],
    };

    if auth_method == AuthMethod::Agent {
        details.push(
            "SSH agent authentication is not supported; trying key files and password instead"
                .to_string(),
        );
    }

    for step in steps {
        if authenticated {
            break;
        }
        match step {
            AuthStep::ExplicitKey => {
                let Some(path) = explicit_key_path.as_deref() else {
                    if auth_method == AuthMethod::KeyFile {
                        details.push(
                            "key-file authentication was selected but no key_path was provided"
                                .to_string(),
                        );
                    }
                    continue;
                };
                tried.push(format!("public key '{path}'"));
                match load_private_key(path, req.passphrase.as_deref()) {
                    Ok(key) => match try_public_key(handle, username, key).await {
                        Ok(true) => authenticated = true,
                        Ok(false) => {
                            details.push(format!("public key '{path}' was rejected by the server"))
                        }
                        Err(err) => details.push(format!("public key '{path}' failed: {err}")),
                    },
                    Err(err) => details.push(err.to_string()),
                }
            }
            AuthStep::Password => {
                let Some(password) = password.as_deref() else {
                    if auth_method == AuthMethod::Password {
                        details.push(
                            "password authentication was selected but no password was provided"
                                .to_string(),
                        );
                    }
                    continue;
                };
                tried.push("password".to_string());
                tried.push("keyboard-interactive".to_string());
                match try_password_auth(handle, username, password).await {
                    Ok(true) => authenticated = true,
                    Ok(false) => details.push(
                        "password and keyboard-interactive authentication were rejected"
                            .to_string(),
                    ),
                    Err(err) => details.push(format!(
                        "password/keyboard-interactive authentication failed: {err}"
                    )),
                }
            }
            AuthStep::DefaultKeys => {
                let default_keys = discover_default_ssh_keys();
                if default_keys.is_empty() {
                    if auth_method == AuthMethod::KeyFile || auth_method == AuthMethod::Auto {
                        details.push(
                            "no default SSH keys were found in ~/.ssh (looked for id_ed25519, \
                             id_ecdsa, id_rsa)"
                                .to_string(),
                        );
                    }
                    continue;
                }
                for key_path in default_keys {
                    let display = key_path.display().to_string();
                    tried.push(format!("default key '{display}'"));
                    match load_secret_key(&key_path, None) {
                        Ok(key) => match try_public_key(handle, username, key).await {
                            Ok(true) => {
                                authenticated = true;
                                break;
                            }
                            Ok(false) => details.push(format!(
                                "default key '{display}' was rejected by the server"
                            )),
                            Err(err) => {
                                details.push(format!("default key '{display}' failed: {err}"))
                            }
                        },
                        Err(err) => {
                            tracing::debug!(
                                "Skipping default SSH key {}: {err}",
                                key_path.display()
                            );
                            details.push(format!(
                                "default key '{display}' could not be loaded (encrypted or \
                                 invalid): {err}"
                            ));
                        }
                    }
                }
            }
        }
    }

    if !authenticated {
        tried.push("none".to_string());
        match handle.authenticate_none(username).await {
            Ok(result) => {
                if result.success() {
                    authenticated = true;
                } else {
                    details.push("none authentication was rejected".to_string());
                }
            }
            Err(err) => details.push(format!("none authentication failed: {err}")),
        }
    }

    if authenticated {
        Ok(())
    } else {
        Err(anyhow::anyhow!(format_auth_failure(
            username, host, port, &tried, &details
        )))
    }
}

async fn try_public_key(
    handle: &mut Handle<SshHandler>,
    username: &str,
    key: PrivateKey,
) -> anyhow::Result<bool> {
    let rsa_hash = handle.best_supported_rsa_hash().await?.flatten();
    let result = handle
        .authenticate_publickey(
            username,
            PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash),
        )
        .await?;
    Ok(result.success())
}

async fn try_password_auth(
    handle: &mut Handle<SshHandler>,
    username: &str,
    password: &str,
) -> anyhow::Result<bool> {
    let result = handle.authenticate_password(username, password).await?;
    if result.success() {
        return Ok(true);
    }

    let mut response = handle
        .authenticate_keyboard_interactive_start(username, None::<String>)
        .await?;
    for _ in 0..MAX_KEYBOARD_INTERACTIVE_ROUNDS {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                // Only fill prompts that actually ask for a password. Filling a
                // one-time PIN/OTP prompt with the password repeatedly can lock
                // the account out. For a single prompt we always answer; for
                // several we answer the password prompts (or the first prompt
                // when none obviously asks for a password) and leave the rest
                // empty for the user/system to provide.
                let responses = if prompts.len() == 1 {
                    vec![password.to_string()]
                } else {
                    let mut first_password_idx = None;
                    for (i, prompt) in prompts.iter().enumerate() {
                        if prompt.prompt.to_ascii_lowercase().contains("pass") {
                            first_password_idx = Some(i);
                            break;
                        }
                    }
                    let password_idx = first_password_idx.unwrap_or(0);
                    prompts
                        .iter()
                        .enumerate()
                        .map(|(i, _)| if i == password_idx { password.to_string() } else { String::new() })
                        .collect()
                };
                response = handle
                    .authenticate_keyboard_interactive_respond(responses)
                    .await?;
            }
        }
    }

    tracing::warn!(
        "Keyboard-interactive authentication exceeded {MAX_KEYBOARD_INTERACTIVE_ROUNDS} rounds"
    );
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir =
            std::env::temp_dir().join(format!("ams_ssh_{tag}_{}_{}", std::process::id(), nanos));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn default_ssh_key_discovery_handles_missing_dir() {
        let dir = unique_temp_dir("key_discovery");
        let missing = dir.join("does_not_exist");
        assert!(!missing.exists());
        assert!(discover_default_ssh_keys_in(&missing).is_empty());

        // Empty directory returns no keys.
        assert!(discover_default_ssh_keys_in(&dir).is_empty());

        // Create keys out of order plus a directory with a key name; only regular
        // key files are returned, in preference order.
        std::fs::write(dir.join("id_rsa"), "dummy rsa key").expect("write id_rsa");
        let ecdsa_dir = dir.join("id_ecdsa");
        std::fs::create_dir_all(&ecdsa_dir).expect("create id_ecdsa dir");
        std::fs::write(dir.join("id_ed25519"), "dummy ed25519 key").expect("write id_ed25519");

        let found = discover_default_ssh_keys_in(&dir);
        let names: Vec<String> = found
            .iter()
            .map(|path| {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        assert_eq!(names, vec!["id_ed25519".to_string(), "id_rsa".to_string()]);

        // File passed instead of directory is treated as missing.
        let file_path = dir.join("not_a_dir");
        std::fs::write(&file_path, "x").expect("write file");
        assert!(discover_default_ssh_keys_in(&file_path).is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn auth_error_messages_are_clear() {
        let tried = vec![
            "public key '/tmp/key' was rejected by the server".to_string(),
            "password".to_string(),
            "keyboard-interactive".to_string(),
            "none".to_string(),
        ];
        let details = vec![
            format_key_load_error("/tmp/missing_key", false, &"No such file or directory"),
            "password and keyboard-interactive authentication were rejected".to_string(),
        ];
        let message = format_auth_failure("alice", "example.com", 2222, &tried, &details);
        assert!(
            message.contains("alice@example.com:2222"),
            "message: {message}"
        );
        assert!(
            message.contains("SSH authentication failed"),
            "message: {message}"
        );
        assert!(message.contains("Attempted:"), "message: {message}");
        assert!(message.contains("password"), "message: {message}");
        assert!(
            message.contains("keyboard-interactive"),
            "message: {message}"
        );
        assert!(message.contains("none"), "message: {message}");
        assert!(message.contains("Details:"), "message: {message}");
        assert!(message.contains("/tmp/missing_key"), "message: {message}");
        assert!(message.contains("rejected"), "message: {message}");
        assert!(message.contains("Check the username"), "message: {message}");

        // Empty attempts still gives actionable guidance about missing credentials.
        let empty = format_auth_failure("bob", "host", 22, &[], &[]);
        assert!(empty.contains("bob@host:22"), "message: {empty}");
        assert!(
            empty.contains("no authentication methods"),
            "message: {empty}"
        );
        assert!(
            empty.contains("No password or private key was provided"),
            "message: {empty}"
        );
        assert!(empty.contains("id_ed25519"), "message: {empty}");

        // Loading a non-existent key produces an error that names the path and
        // mentions passphrases.
        let err = load_private_key("C:/definitely/missing/ams_ssh_test_key", None)
            .expect_err("missing key must fail")
            .to_string();
        assert!(err.contains("Failed to load SSH private key"), "err: {err}");
        assert!(err.contains("ams_ssh_test_key"), "err: {err}");
        assert!(err.to_lowercase().contains("passphrase"), "err: {err}");

        let with_passphrase = format_key_load_error("C:/keys/id_ed25519", true, &"decrypt failed");
        assert!(with_passphrase.contains("using the provided passphrase"));
        assert!(with_passphrase.contains("decrypt failed"));
    }
}
