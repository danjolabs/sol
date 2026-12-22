use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    // Windows gives the main thread 1 MB, which GPUI's recursive layout and
    // paint overflow in a debug build.
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");

        // gpui-kit builds GPUI with `windows-manifest-provided-by-host`, so the
        // exe embeds its own manifest (Common Controls v6, per-monitor DPI);
        // without it the process doesn't start.
        let manifest = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("packaging/windows/sol.manifest.xml");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }

    let package = env::var("CARGO_PKG_VERSION").unwrap();
    let version = version(&package).unwrap_or_else(|| format!("{package}+unknown"));
    println!("cargo:rustc-env=SOL_VERSION={version}");
    watch_git();
    // The dirty mark goes stale unless editing a tracked file reruns this.
    for path in ["src", "crates", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={path}");
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set("FileVersion", &format!("{package}.0"))
            .set("ProductVersion", &version)
            .set("ProductName", sol_identity::NAME)
            .set("FileDescription", sol_identity::NAME)
            .compile()
            .expect("compiling the Windows version resource");
    }
}

/// The semver of this build from the latest `v*` tag: `0.0.1+<hash>` on the
/// tag itself, `0.0.2-dev.<commits since>+<hash>` after it, with `-dirty`
/// while tracked files have uncommitted changes.
///
/// Builds after a release take the next patch because the next bump isn't
/// known yet; it still sorts between the release and any real next version.
fn version(package: &str) -> Option<String> {
    let described = git(&[
        "describe",
        "--tags",
        "--long",
        "--match",
        "v*",
        "--abbrev=7",
        "--dirty",
    ])?;
    let (described, dirty) = match described.strip_suffix("-dirty") {
        Some(rest) => (rest, "-dirty"),
        None => (described.as_str(), ""),
    };
    let mut parts = described.rsplitn(3, '-');
    let hash = parts.next()?.strip_prefix('g')?;
    let since: u32 = parts.next()?.parse().ok()?;
    let tag = parts.next()?.strip_prefix('v')?;

    if tag != package {
        println!(
            "cargo:warning=The latest tag is v{tag} but Cargo.toml says {package}; the version files and the tags have drifted apart."
        );
    }

    if since == 0 {
        return Some(format!("{tag}+{hash}{dirty}"));
    }
    let mut numbers = tag.splitn(3, '.');
    let major: u64 = numbers.next()?.parse().ok()?;
    let minor: u64 = numbers.next()?.parse().ok()?;
    let patch: u64 = numbers.next()?.parse().ok()?;
    Some(format!(
        "{major}.{minor}.{}-dev.{since}+{hash}{dirty}",
        patch + 1
    ))
}

/// Reruns this script when `HEAD` moves (a checkout, or a commit on the
/// current branch) or a tag is added, moved or packed away.
fn watch_git() {
    let mut files = vec![
        "HEAD".to_string(),
        "index".into(),
        "packed-refs".into(),
        "refs/tags".into(),
    ];
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        files.push(branch);
    }
    for file in files {
        // `--git-path` resolves a linked worktree's own files and the shared
        // refs alike.
        let Some(path) = git(&["rev-parse", "--git-path", &file]) else {
            continue;
        };
        // Cargo reruns on every build for a path that doesn't exist, such as
        // a branch ref that only lives in packed-refs.
        if Path::new(&path).exists() {
            println!("cargo:rerun-if-changed={path}");
        }
    }
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}
