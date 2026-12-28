//! Updates from the repository's GitHub releases, through the GitHub CLI: the
//! repository is private, and a logged-in `gh` already holds a token for it.
//!
//! A release carries `sol-<version>-setup.exe` and `SHA256SUMS`. The installer
//! runs silently; it asks this Sol to quit, replaces it and starts the new one.

use std::{
    path::Path,
    process::{Command, Output},
};

use semver::Version;
use sha2::{Digest, Sha256};

/// This build's version label (see `build.rs`).
pub const CURRENT: &str = env!("SOL_VERSION");

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    #[default]
    Unchecked,
    Checking,
    UpToDate,
    Available(Release),
    /// Downloading and starting the installer for this version.
    Installing(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: String,
}

/// `github.com/<owner>/<repo>`, the form `gh --repo` takes.
fn repo() -> &'static str {
    env!("CARGO_PKG_REPOSITORY").trim_start_matches("https://")
}

/// Runs `gh` without a console window; `Err` holds what to show.
fn gh(args: &[&str]) -> Result<Output, String> {
    let mut command = Command::new("gh");
    command.args(args).args(["--repo", repo()]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => {
            "GitHub CLI (gh) not found. Install it and run `gh auth login`.".to_string()
        }
        _ => format!("gh didn't run: {error}"),
    })?;
    if output.status.success() {
        Ok(output)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("gh failed")
            .trim()
            .to_string())
    }
}

/// The latest published release, if it is newer than this build. Blocks.
pub fn check() -> Result<Option<Release>, String> {
    let output = match gh(&["release", "view", "--json", "tagName"]) {
        Ok(output) => output,
        Err(error) if error.contains("release not found") => return Ok(None),
        Err(error) => return Err(error),
    };
    let reply: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| format!("gh's reply: {e}"))?;
    let tag = reply["tagName"]
        .as_str()
        .ok_or("gh's reply has no tagName")?
        .to_string();
    let latest = parse(tag.trim_start_matches('v'))?;
    Ok((latest > parse(CURRENT)?).then(|| Release {
        tag,
        version: latest.to_string(),
    }))
}

/// A version without its build metadata (the commit), which semver leaves out
/// of ordering but `Version`'s `Ord` doesn't.
fn parse(version: &str) -> Result<Version, String> {
    let mut parsed = Version::parse(version).map_err(|e| format!("version {version}: {e}"))?;
    parsed.build = semver::BuildMetadata::EMPTY;
    Ok(parsed)
}

/// Downloads the release's installer, checks it against `SHA256SUMS` and
/// starts it silently. Blocks.
pub fn install(release: &Release) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("releases carry a Windows installer only; build this one from source".into());
    }
    let dir = std::env::temp_dir()
        .join("sol-update")
        .join(&release.version);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let setup_name = format!("sol-{}-setup.exe", release.version);
    let dir_arg = dir.to_string_lossy();
    gh(&[
        "release",
        "download",
        &release.tag,
        "--dir",
        &dir_arg,
        "--pattern",
        &setup_name,
        "--pattern",
        "SHA256SUMS",
    ])?;
    let setup = dir.join(&setup_name);
    verify(&setup, &setup_name, &dir.join("SHA256SUMS"))?;

    // Sol has quit by the time a silent install can fail, so only this log says why.
    let log = format!("/LOG={}", dir.join("setup.log").display());
    Command::new(&setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", &log])
        .spawn()
        .map_err(|e| format!("installer didn't start: {e}"))?;
    Ok(())
}

fn verify(file: &Path, name: &str, sums: &Path) -> Result<(), String> {
    let sums = std::fs::read_to_string(sums).map_err(|e| format!("SHA256SUMS: {e}"))?;
    let expected = sums
        .lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim_start().trim_start_matches('*') == name)
        .map(|(hash, _)| hash.to_ascii_lowercase())
        .ok_or_else(|| format!("SHA256SUMS doesn't list {name}"))?;
    let bytes = std::fs::read(file).map_err(|e| format!("{name}: {e}"))?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual == expected {
        Ok(())
    } else {
        Err(format!("{name} doesn't match SHA256SUMS"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn newer(latest: &str, current: &str) -> bool {
        parse(latest).unwrap() > parse(current).unwrap()
    }

    #[test]
    fn orders_releases_against_build_labels() {
        assert!(newer("0.0.2", "0.0.1+b3d3e06"));
        assert!(newer("0.0.2", "0.0.2-dev.42+b3d3e06-dirty"));
        assert!(!newer("0.0.2", "0.0.2+b3d3e06"));
        assert!(!newer("0.0.2", "0.0.3-dev.1+b3d3e06"));
        assert!(newer("0.0.2", "0.0.1+unknown"));
    }

    #[test]
    fn verifies_against_sums() {
        let dir = std::env::temp_dir().join("sol-update-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.exe");
        std::fs::write(&file, b"abc").unwrap();
        let sums = dir.join("SHA256SUMS");
        std::fs::write(
            &sums,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a.exe\n",
        )
        .unwrap();
        assert!(verify(&file, "a.exe", &sums).is_ok());
        std::fs::write(&file, b"abd").unwrap();
        assert!(verify(&file, "a.exe", &sums).is_err());
        assert!(verify(&file, "b.exe", &sums).is_err());
    }
}
