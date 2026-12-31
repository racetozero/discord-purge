//! `discord update` and `discord-purge update`: replace both commands with the
//! latest GitHub release.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Context;

const REPOSITORY: &str = "racetozero/discord-toolkit";
const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const INSTALLER: &str = if cfg!(windows) {
    "install.ps1"
} else {
    "install.sh"
};

/// Returns the version that is now installed. `name` is the command that the
/// messages name. In agent mode nothing is printed.
pub async fn run(name: &str, agent: bool) -> anyhow::Result<String> {
    macro_rules! say {
        ($($arg:tt)*) => { if !agent { println!($($arg)*); } };
    }
    anyhow::ensure!(
        !cfg!(debug_assertions),
        "You ran `update` from a debug build, which it must not replace. Install a release, then run it again."
    );
    let executable = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .context("Cannot find this executable. Install the release by hand with the command in the README.")?;
    anyhow::ensure!(
        !installed_by_homebrew(&executable),
        "You ran `update` on a copy that Homebrew installed, and Homebrew must replace it. Run `brew upgrade racetozero/tap/discord-toolkit`."
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("discord-toolkit/", env!("CARGO_PKG_VERSION")))
        .build()
        .context("Cannot prepare the update request. Retry, or install the release again.")?;
    let release: serde_json::Value = client
        .get(format!(
            "https://api.github.com/repos/{REPOSITORY}/releases/latest"
        ))
        .header("accept", "application/vnd.github+json")
        .send()
        .await
        .context(
            "Cannot reach GitHub to find the latest release. Check your connection and retry.",
        )?
        .error_for_status()
        .context("GitHub did not return the latest release. Wait a few minutes and retry.")?
        .json()
        .await
        .context("GitHub returned invalid release data. Wait a few minutes and retry.")?;
    let tag = release["tag_name"]
        .as_str()
        .context("The latest GitHub release has no tag. Wait a few minutes and retry.")?;
    let latest = version_parts(tag).with_context(|| {
        format!("The latest GitHub release has the tag {tag:?}, but a tag must look like v1.2.3. Install a release by hand.")
    })?;
    let current = version_parts(CURRENT_VERSION).with_context(|| {
        format!("This build has the version {CURRENT_VERSION:?}, but a version must look like 1.2.3. Install a release by hand.")
    })?;
    if latest <= current {
        say!("{name} v{CURRENT_VERSION} is up to date.");
        return Ok(CURRENT_VERSION.into());
    }
    let version = tag.trim_start_matches('v');
    say!("Updating {name} from v{CURRENT_VERSION} to v{version}...");

    let url = format!("https://raw.githubusercontent.com/{REPOSITORY}/v{version}/{INSTALLER}");
    let script = client
        .get(&url)
        .send()
        .await
        .with_context(|| {
            format!("Cannot download the installer from {url}. Check your connection and retry.")
        })?
        .error_for_status()
        .with_context(|| {
            format!("The installer is not available at {url}. Wait a few minutes and retry.")
        })?
        .bytes()
        .await
        .with_context(|| {
            format!("Cannot read the installer from {url}. Check your connection and retry.")
        })?;
    let staging = tempfile::tempdir().context(
        "Cannot create a temporary folder for the update. Check your disk space and retry.",
    )?;
    let installer = staging.path().join(INSTALLER);
    std::fs::write(&installer, script)
        .context("Cannot save the installer. Check your disk space and retry.")?;

    let binary = run_installer(&installer, version, staging.path()).await?;
    // Replace this command with its own new copy, then its sibling (discord
    // next to discord-purge, or the reverse) when both are installed here.
    let own_name = executable
        .file_name()
        .map(PathBuf::from)
        .unwrap_or_default();
    let own_copy = staging.path().join(&own_name);
    self_replace::self_replace(if own_copy.is_file() {
        &own_copy
    } else {
        &binary
    })
    .context(
        "Cannot replace this executable. Check that you can write to its folder, then retry.",
    )?;
    install_siblings(
        executable.parent().unwrap_or(Path::new(".")),
        &own_name,
        staging.path(),
    )?;
    say!("Updated {name} to v{version}.");
    Ok(version.into())
}

/// Install the other commands of the release (discord next to discord-purge,
/// or the reverse) beside this one. A missing one is added, so an update from
/// a release that had only discord-purge also brings discord.
fn install_siblings(folder: &Path, own_name: &Path, staging: &Path) -> anyhow::Result<()> {
    for name in ["discord-purge", "discord"] {
        let file = PathBuf::from(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let (installed, staged) = (folder.join(&file), staging.join(&file));
        if file == own_name || !staged.is_file() {
            continue;
        }
        let partial = folder.join(format!(".{}.update", file.display()));
        std::fs::copy(&staged, &partial)
            .and_then(|_| std::fs::rename(&partial, &installed))
            .with_context(|| {
                format!(
                    "Updated this command, but cannot write {}. Check that you can write to its folder, then run update again.",
                    installed.display()
                )
            })?;
    }
    Ok(())
}

/// Homebrew keeps a formula at `Cellar/<formula>/<version>/bin/<binary>`.
fn installed_by_homebrew(executable: &Path) -> bool {
    executable
        .ancestors()
        .nth(3)
        // The formula was named discord-purge up to 0.0.5.
        .is_some_and(|formula| {
            formula.ends_with("Cellar/discord-toolkit") || formula.ends_with("Cellar/discord-purge")
        })
}

/// The numeric parts of `1.2.3` or `v1.2.3`. Tuples compare 0.0.10 above 0.0.9.
fn version_parts(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let parsed = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(parsed)
}

fn installer_command(
    installer: &Path,
    version: &str,
    staging: &Path,
) -> anyhow::Result<tokio::process::Command> {
    let mut command = if cfg!(windows) {
        // A full path, so a program named powershell in the current folder or PATH cannot run.
        let system_root = std::env::var_os("SystemRoot").context(
            "SystemRoot is not set, so PowerShell cannot be found. Set it to your Windows folder and retry.",
        )?;
        let mut command = tokio::process::Command::new(
            PathBuf::from(system_root).join("System32/WindowsPowerShell/v1.0/powershell.exe"),
        );
        command.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]);
        command
    } else {
        tokio::process::Command::new("/bin/sh")
    };
    command
        .arg(installer)
        .current_dir(staging)
        .env("DISCORD_TOOLKIT_VERSION", version)
        .env("DISCORD_TOOLKIT_INSTALL_DIR", staging)
        .env("DISCORD_TOOLKIT_REPOSITORY", REPOSITORY)
        // A set URL also stops the installer from using the gh login of this account.
        .env(
            "DISCORD_TOOLKIT_RELEASES_URL",
            format!("https://github.com/{REPOSITORY}/releases"),
        )
        .env_remove("DISCORD_TOOLKIT_TARGET")
        .env_remove("DISCORD_PURGE_TARGET")
        // The installer needs no account access.
        .env_remove("DISCORD_TOKEN");
    Ok(command)
}

async fn run_installer(installer: &Path, version: &str, staging: &Path) -> anyhow::Result<PathBuf> {
    let output = installer_command(installer, version, staging)?
        .output()
        .await
        .context("Cannot start the installer. Install the release by hand with the command in the README.")?;
    if !output.status.success() {
        anyhow::bail!(
            "The installer failed ({}): {}\nRetry, or install the release by hand with the command in the README.",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let binary = staging.join(format!("discord-purge{}", std::env::consts::EXE_SUFFIX));
    anyhow::ensure!(
        binary.is_file(),
        "The installer did not create {}. Retry, or install the release by hand with the command in the README.",
        binary.display()
    );
    Ok(binary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers_and_reject_other_tags() {
        assert!(version_parts("v0.0.10") > version_parts("0.0.9"));
        assert!(version_parts("v1.0.0") > version_parts("0.9.9"));
        assert_eq!(version_parts("v0.0.1"), version_parts("0.0.1"));
        for invalid in ["release-1", "1.2", "1.2.3.4", "1.2.3-beta", ""] {
            assert_eq!(version_parts(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn only_a_homebrew_cellar_path_counts_as_homebrew() {
        for (path, expected) in [
            (
                "/opt/homebrew/Cellar/discord-purge/0.0.1/bin/discord-purge",
                true,
            ),
            (
                "/opt/homebrew/Cellar/discord-toolkit/0.0.6/bin/discord",
                true,
            ),
            ("/usr/local/bin/discord-purge", false),
            ("/opt/homebrew/Cellar/other/0.0.1/bin/discord-purge", false),
            ("discord-purge", false),
        ] {
            assert_eq!(installed_by_homebrew(Path::new(path)), expected, "{path}");
        }
    }

    #[test]
    fn an_update_replaces_and_adds_the_sibling_but_not_itself() {
        let folder = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir().unwrap();
        let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        for name in ["discord-purge", "discord"] {
            std::fs::write(staging.path().join(exe(name)), format!("new {name}")).unwrap();
        }
        std::fs::write(folder.path().join(exe("discord-purge")), "old").unwrap();
        // discord-purge runs, and discord is not installed yet.
        install_siblings(
            folder.path(),
            Path::new(&exe("discord-purge")),
            staging.path(),
        )
        .unwrap();
        let read = |name: &str| std::fs::read_to_string(folder.path().join(exe(name))).unwrap();
        assert_eq!(
            read("discord-purge"),
            "old",
            "self_replace replaces the running command"
        );
        assert_eq!(read("discord"), "new discord");

        std::fs::write(staging.path().join(exe("discord-purge")), "newer").unwrap();
        install_siblings(folder.path(), Path::new(&exe("discord")), staging.path()).unwrap();
        assert_eq!(read("discord-purge"), "newer");
        assert_eq!(
            std::fs::read_dir(folder.path()).unwrap().count(),
            2,
            "no partial file is left"
        );
    }

    #[test]
    fn the_installer_does_not_receive_the_account_token() {
        let staging = Path::new("staging");
        let command = installer_command(&staging.join(INSTALLER), "1.2.3", staging).unwrap();
        let removed = command
            .as_std()
            .get_envs()
            .any(|(name, value)| name == "DISCORD_TOKEN" && value.is_none());
        assert!(removed);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_installer_stages_the_requested_version_and_reports_failure() {
        let staging = tempfile::tempdir().unwrap();
        let installer = staging.path().join("install.sh");
        std::fs::write(
            &installer,
            "printf '%s' \"$DISCORD_TOOLKIT_VERSION\" > \"$DISCORD_TOOLKIT_INSTALL_DIR/discord-purge\"\n",
        )
        .unwrap();
        let binary = run_installer(&installer, "1.2.3", staging.path())
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(binary).unwrap(), "1.2.3");

        std::fs::write(&installer, "echo checksum mismatch >&2\nexit 1\n").unwrap();
        let error = run_installer(&installer, "1.2.3", staging.path())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("checksum mismatch"), "{error}");
    }
}
