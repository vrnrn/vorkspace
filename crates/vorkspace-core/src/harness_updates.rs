//! Check installed providers once at launch. The installer must own the selected
//! executable and report a newer version before the UI advertises success.
use crate::{cli, kind::Kind, model_cache};
use std::{
    cmp::Ordering,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering as AtomicOrdering},
    time::Duration,
};

static CLAIMED: AtomicBool = AtomicBool::new(false);
const OMP_BUN_ENTRY: &str = "dist/cli.js";
const OMP_NATIVES: &str = "@oh-my-pi/pi-natives";
pub fn claim_launch_check() -> bool {
    std::env::var_os("VORKSPACE_NO_INSTALL").is_none()
        && !CLAIMED.swap(true, AtomicOrdering::SeqCst)
}
#[derive(Clone, Debug)]
pub struct Update {
    pub harness: Kind,
    binary: PathBuf,
    identity: BinaryIdentity,
    installer: Installer,
    pub installed: String,
    pub latest: String,
}

#[derive(Default, Debug)]
pub struct Check {
    pub updates: Vec<Update>,
    pub unavailable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct BinaryIdentity {
    target: PathBuf,
    device: u64,
    inode: u64,
    modified: Option<std::time::SystemTime>,
    bytes: u64,
}

impl BinaryIdentity {
    fn read(binary: &Path) -> Result<Self, String> {
        let target = binary.canonicalize().map_err(|error| error.to_string())?;
        let metadata = target.metadata().map_err(|error| error.to_string())?;
        Ok(Self {
            target,
            device: metadata.dev(),
            inode: metadata.ino(),
            modified: metadata.modified().ok(),
            bytes: metadata.len(),
        })
    }
}
fn package(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Claude => Some("@anthropic-ai/claude-code"),
        Kind::Codex => Some("@openai/codex"),
        Kind::Omp => Some("@oh-my-pi/pi-coding-agent"),
        _ => None,
    }
}
pub(crate) fn parse_version(text: &str) -> Option<String> {
    regex::Regex::new(r"\d+\.\d+\.\d+")
        .ok()?
        .find(text)
        .map(|m| m.as_str().to_owned())
}
pub(crate) fn compare_versions(a: &str, b: &str) -> Ordering {
    let parts = |s: &str| {
        s.split('.')
            .map(|n| n.parse::<u64>().unwrap_or(0))
            .take(3)
            .collect::<Vec<_>>()
    };
    parts(a).cmp(&parts(b))
}
fn cwd() -> PathBuf {
    crate::shell_env::home().unwrap_or_else(|| PathBuf::from("/"))
}
fn installed(path: &Path, kind: Kind, installer: &Installer) -> Result<String, String> {
    let output = cli::output(path, &["--version".into()], &cwd(), Duration::from_secs(10))
        .map_err(|_| "Could not read the installed version.")?;
    let stable_only = matches!(installer, Installer::Npm(..) | Installer::Bun)
        || kind == Kind::Codex && *installer == Installer::Native;
    installed_version(&output, stable_only)
}

fn installed_version(text: &str, stable_only: bool) -> Result<String, String> {
    let version = parse_version(text).ok_or("CLI returned no version.")?;
    if stable_only
        && text
            .split_once(version.as_str())
            .is_some_and(|(_, suffix)| suffix.starts_with('-'))
    {
        return Err("Update this prerelease through its original channel.".into());
    }
    Ok(version)
}
fn feed(url: &str) -> Result<String, String> {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build()
        .get(url)
        .set("User-Agent", "vorkspace")
        .call()
        .map_err(|e| e.to_string())?
        .into_string()
        .map_err(|e| e.to_string())
}

fn stable_version(text: &str) -> Result<String, String> {
    let version = text.trim();
    parse_version(version)
        .filter(|parsed| {
            parsed == version
                && parsed
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.')
        })
        .ok_or("The update feed returned no stable version.".into())
}

fn latest_version(kind: Kind, installer: &Installer) -> Result<String, String> {
    let package = package(kind).ok_or("No update feed for harness")?;
    let text = feed(&format!("https://registry.npmjs.org/{package}/latest"))
        .map_err(|_| "Could not check the update feed.")?;
    let body: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| "Could not read the update feed.")?;
    let version = stable_version(body["version"].as_str().unwrap_or(""))?;
    if *installer == Installer::Bun
        && (body["bin"]["omp"] != OMP_BUN_ENTRY
            || body["dependencies"][OMP_NATIVES] != version.as_str()
            || body["omp"]["dist"]
                .as_str()
                .is_some_and(|dist| dist != "npm"))
    {
        return Err("The published omp release cannot update this Bun installation.".into());
    }
    Ok(version)
}

fn claude_stable_version() -> Result<String, String> {
    let version = feed("https://downloads.claude.ai/claude-code-releases/stable")?;
    stable_version(&version)
}
/// Only installations we can safely update are compared against the feed.
pub fn find_updates(hidden: &[String]) -> Check {
    std::thread::scope(|scope| {
        let jobs = Kind::ALL
            .into_iter()
            .filter(|k| package(*k).is_some() && !hidden.iter().any(|id| id == k.id()))
            .map(|harness| {
                scope.spawn(move || {
                    let binary = cli::resolve(harness)?;
                    Some(check_installation(harness, binary))
                })
            })
            .collect::<Vec<_>>();
        let mut check = Check::default();
        for result in jobs.into_iter().filter_map(|job| job.join().ok().flatten()) {
            match result {
                Ok(Some(update)) => check.updates.push(update),
                Ok(None) => {}
                Err(reason) => check.unavailable.push(reason),
            }
        }
        check
    })
}

fn check_installation(harness: Kind, binary: PathBuf) -> Result<Option<Update>, String> {
    let check = || -> Result<_, String> {
        let identity = BinaryIdentity::read(&binary)?;
        let installer = installer(harness, &binary, &identity.target, &cwd())?;
        // Do not inspect a CLI while another app-owned installer can replace it.
        let use_lock = cli::in_use(harness)?;
        let installed = installed(&binary, harness, &installer)?;
        if BinaryIdentity::read(&binary)? != identity {
            return Err("The selected CLI changed. Check for updates again.".into());
        }
        drop(use_lock);
        // Claude's native updater follows the configured channel. Wait until
        // even the stable channel can advance the selected installation.
        let latest = if harness == Kind::Claude && installer == Installer::Native {
            claude_stable_version().map_err(|_| "Could not check the Claude stable release.".into())
        } else {
            latest_version(harness, &installer)
        }?;
        Ok(compare_versions(&latest, &installed)
            .is_gt()
            .then_some(Update {
                harness,
                binary,
                identity,
                installer,
                installed,
                latest,
            }))
    };
    check().map_err(|reason| format!("{} · {reason}", harness.label()))
}

fn claude_release(path: &Path, home: &Path) -> bool {
    let versions = home.join(".local/share/claude/versions");
    let stable = |name: &str| parse_version(name).as_deref() == Some(name);
    if path.parent() == Some(versions.as_path()) {
        return path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(stable);
    }
    let Ok(relative) = path.strip_prefix(versions.join("bundles")) else {
        return false;
    };
    let Some(release) = relative.components().next() else {
        return false;
    };
    relative == Path::new(release.as_os_str()).join("claude.app/Contents/MacOS/claude")
        && release
            .as_os_str()
            .to_str()
            .and_then(|name| name.split_once('@'))
            .is_some_and(|(version, stamp)| {
                stable(version)
                    && !stamp.is_empty()
                    && stamp
                        .bytes()
                        .all(|byte| byte.is_ascii_hexdigit() || byte == b'.')
            })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Installer {
    Brew(PathBuf, Vec<String>),
    Npm(PathBuf, PathBuf),
    Bun,
    Native,
}

fn codex_home(home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".codex"))
}

fn installer(kind: Kind, binary: &Path, real: &Path, home: &Path) -> Result<Installer, String> {
    let package = package(kind).ok_or("Unsupported CLI")?;
    if real.starts_with(home.join("Library/Application Support/Tern")) {
        return Err("This copy is managed by Tern. Update it there.".into());
    }
    for prefix in ["/opt/homebrew", "/usr/local"].map(Path::new) {
        for root in ["Caskroom", "Cellar"] {
            if let Ok(suffix) = real.strip_prefix(prefix.join(root)) {
                let name = suffix.iter().next().and_then(|s| s.to_str()).unwrap_or("");
                let supported = match kind {
                    Kind::Claude => matches!(name, "claude-code" | "claude-code@latest"),
                    _ => name == kind.id(),
                };
                if !supported {
                    return Err("Update this package with Homebrew.".into());
                }
                let mut args = vec!["upgrade".into()];
                if root == "Caskroom" {
                    args.extend(["--cask".into(), "--greedy".into()]);
                }
                args.push(name.into());
                return Ok(Installer::Brew(prefix.join("bin/brew"), args));
            }
        }
    }
    if let Some(prefix) = binary
        .parent()
        .filter(|dir| dir.ends_with("bin"))
        .and_then(Path::parent)
        .filter(|dir| real.starts_with(dir.join("lib/node_modules").join(package)))
    {
        let npm = crate::shell_env::resolve_gui_binary("npm").ok_or("Cannot find npm")?;
        return Ok(Installer::Npm(npm, prefix.to_owned()));
    }
    if kind == Kind::Omp
        && binary == home.join(".bun/bin/omp")
        && real
            == home
                .join(".bun/install/global/node_modules")
                .join(package)
                .join(OMP_BUN_ENTRY)
    {
        return Ok(Installer::Bun);
    }
    let named = real.file_name().is_some_and(|name| name == kind.id());
    let native = match kind {
        Kind::Claude => claude_release(real, home),
        Kind::Codex => {
            named && real.starts_with(codex_home(home).join("packages/standalone/releases"))
        }
        Kind::Omp => {
            real == home.join(".local/bin/omp").as_path()
                || real == home.join(".bun/bin/omp").as_path()
        }
        Kind::Unsupported => false,
    };
    if !native {
        return Err("Update this installation with its own package manager.".into());
    }
    Ok(Installer::Native)
}

pub fn run_update(update: &Update) -> Result<String, String> {
    let kind = update.harness;
    if kind == Kind::Claude && update.installer == Installer::Native {
        let stable =
            claude_stable_version().map_err(|_| "Could not recheck the Claude stable release.")?;
        if !compare_versions(&stable, &update.installed).is_gt() {
            return Err("Claude's stable channel is no longer ahead of this installation.".into());
        }
    }
    let exclusive = cli::install_lock(kind).map_err(|e| e.to_string())?;
    exclusive
        .try_lock()
        .map_err(|_| format!("{} is in use.", kind.label()))?;
    if cli::resolve(kind).as_ref() != Some(&update.binary)
        || BinaryIdentity::read(&update.binary)? != update.identity
        || installed(&update.binary, kind, &update.installer)? != update.installed
    {
        return Err("The selected CLI changed. Check for updates again.".into());
    }
    let home = cwd();
    if BinaryIdentity::read(&update.binary)? != update.identity
        || installer(kind, &update.binary, &update.identity.target, &home)? != update.installer
    {
        return Err("The selected CLI changed. Check for updates again.".into());
    }
    let native_args = ["update".into()];
    let npm_args;
    let bun_args;
    let (program, args): (&Path, &[String]) = match &update.installer {
        Installer::Brew(program, args) => (program, args),
        Installer::Npm(program, prefix) => {
            let package = package(kind).ok_or("Unsupported CLI")?;
            npm_args = [
                "install".into(),
                "--global".into(),
                "--prefix".into(),
                prefix.to_str().ok_or("Invalid npm path")?.into(),
                format!("{package}@{}", update.latest),
            ];
            (program, &npm_args)
        }
        Installer::Bun => {
            let bun = crate::shell_env::resolve_gui_binary("bun").ok_or("Cannot find Bun")?;
            let platform = cli::output(
                &bun,
                &[
                    "--print".into(),
                    "process.platform + '-' + process.arch".into(),
                ],
                &home,
                Duration::from_secs(5),
            )?;
            if !matches!(platform.as_str(), "darwin-arm64" | "darwin-x64") {
                return Err("Cannot identify Bun's macOS architecture.".into());
            }
            let home = home.to_str().ok_or("Invalid home directory")?;
            let package = package(kind).ok_or("Unsupported CLI")?;
            // Pin the selected Bun directories. omp's own updater can migrate
            // a Bun install to a standalone binary for some releases.
            bun_args = [
                format!("BUN_INSTALL_GLOBAL_DIR={home}/.bun/install/global"),
                format!("BUN_INSTALL_BIN={home}/.bun/bin"),
                bun.to_str().ok_or("Invalid Bun path")?.into(),
                "install".into(),
                "--global".into(),
                "--no-cache".into(),
                "--registry=https://registry.npmjs.org".into(),
                format!("{package}@{}", update.latest),
                // Bun can retain stale transitive native bindings after an update.
                format!("{OMP_NATIVES}@{}", update.latest),
                format!("{OMP_NATIVES}-{platform}@{}", update.latest),
            ];
            (Path::new("/usr/bin/env"), &bun_args)
        }
        Installer::Native => {
            if kind == Kind::Codex
                && codex_home(&home)
                    .join("app-server-control/app-server-control.sock")
                    .exists()
            {
                return Err("The Codex background server may be busy. Update it in Codex.".into());
            }
            (&update.binary, &native_args)
        }
    };
    cli::output(program, args, &home, Duration::from_secs(300)).map_err(|error| {
        error
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("Update failed")
            .chars()
            .take(240)
            .collect::<String>()
    })?;
    // Native Claude can be discovered directly in versions/ when its launcher
    // isn't on PATH. Verify the CLI the next turn will actually resolve.
    let selected = cli::resolve(kind).ok_or("Cannot find the updated CLI.")?;
    if selected != update.binary
        && !(kind == Kind::Claude
            && update.binary.parent() == Some(home.join(".local/share/claude/versions").as_path())
            && claude_release(&update.identity.target, &home))
    {
        return Err("The selected CLI changed during the update.".into());
    }
    let identity = BinaryIdentity::read(&selected)?;
    if installer(kind, &selected, &identity.target, &home)
        .ok()
        .as_ref()
        != Some(&update.installer)
    {
        return Err("The selected CLI changed installation channels during the update.".into());
    }
    let version = installed(&selected, kind, &update.installer)?;
    if !compare_versions(&version, &update.installed).is_gt() {
        return Err(format!("The selected installation is still on {version}."));
    }
    model_cache::invalidate(kind);
    Ok(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_release_pointer_must_name_a_stable_version() {
        assert_eq!(stable_version("2.1.352\n").unwrap(), "2.1.352");
        for invalid in ["2.1.357-beta.1", "{\"version\":\"2.1.352\"}", ""] {
            assert!(stable_version(invalid).is_err());
        }
    }

    #[test]
    fn a_stable_only_installer_leaves_prereleases_in_their_channel() {
        let alpha = "codex-cli 0.181.0-alpha.12\n";
        assert!(installed_version(alpha, true)
            .unwrap_err()
            .contains("prerelease"));
        assert_eq!(installed_version(alpha, false).unwrap(), "0.181.0");
        assert_eq!(
            installed_version("2.1.357 (Claude Code)", true).unwrap(),
            "2.1.357"
        );
        assert!(installed_version("version unavailable", true).is_err());
    }

    #[test]
    fn a_bun_omp_update_requires_the_default_launcher_and_published_entry_point() {
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().canonicalize().unwrap();
        let launcher = home.join(".bun/bin/omp");
        let target =
            home.join(".bun/install/global/node_modules/@oh-my-pi/pi-coding-agent/dist/cli.js");
        let other_target = home.join(".bun/install/global/node_modules/another-agent/dist/cli.js");
        for path in [&launcher, &target, &other_target] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        std::fs::write(&target, "").unwrap();
        std::fs::write(&other_target, "").unwrap();
        std::os::unix::fs::symlink(&target, &launcher).unwrap();
        let selected = BinaryIdentity::read(&launcher).unwrap();
        assert_eq!(
            installer(Kind::Omp, &launcher, &selected.target, &home).unwrap(),
            Installer::Bun
        );

        let outside = home.join("omp");
        std::os::unix::fs::symlink(&target, &outside).unwrap();
        let selected = BinaryIdentity::read(&outside).unwrap();
        assert!(installer(Kind::Omp, &outside, &selected.target, &home).is_err());

        std::fs::remove_file(&launcher).unwrap();
        std::os::unix::fs::symlink(&other_target, &launcher).unwrap();
        let selected = BinaryIdentity::read(&launcher).unwrap();
        assert!(installer(Kind::Omp, &launcher, &selected.target, &home).is_err());
    }

    #[test]
    fn update_follows_the_selected_launcher_and_excludes_managed_copies() {
        let directory = tempfile::tempdir().unwrap();
        // BinaryIdentity resolves symlinks, including the macOS /var prefix.
        let home = directory.path().canonicalize().unwrap();
        let link = home.join(".local/bin/codex");
        let actual = codex_home(&home).join("packages/standalone/releases/1.2.3/bin/codex");
        let claude = home.join(".local/share/claude/versions/2.1.11");
        let bundle = home.join(".local/share/claude/versions/bundles/2.1.357@72a7498e.644d5962/claude.app/Contents/MacOS/claude");
        let managed = home.join("Library/Application Support/Tern/omp/versions/1.2.3");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        for target in [&claude, &bundle, &managed] {
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, "").unwrap();
        }
        assert_eq!(
            installer(Kind::Codex, &link, &actual, &home).unwrap(),
            Installer::Native
        );
        assert!(installer(Kind::Omp, &managed, &managed, &home)
            .unwrap_err()
            .contains("Tern"));
        let launcher = home.join(".local/bin/claude");
        std::os::unix::fs::symlink(&claude, &launcher).unwrap();
        let first = BinaryIdentity::read(&launcher).unwrap();
        assert_eq!(
            installer(Kind::Claude, &launcher, &first.target, &home).unwrap(),
            Installer::Native
        );
        std::fs::remove_file(&launcher).unwrap();
        let version = home.join(".local/share/claude/versions/2.1.357");
        std::os::unix::fs::symlink(&bundle, &version).unwrap();
        std::os::unix::fs::symlink(&version, &launcher).unwrap();
        let second = BinaryIdentity::read(&launcher).unwrap();
        assert_ne!(first, second);
        assert_eq!(
            installer(Kind::Claude, &launcher, &second.target, &home).unwrap(),
            Installer::Native
        );
    }
}
