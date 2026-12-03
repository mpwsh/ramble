//! Updates from GitHub Releases, checked once when Ramble opens.
//!
//! The check asks GitHub for the latest release, and when it is newer
//! than this build and has an archive for this platform, the window
//! offers it. Nothing is downloaded until the user says so. Then the
//! archive is downloaded beside the app, checked against the release's
//! `SHA256SUMS`, unpacked, put in place of the running app, and the
//! new one is started with [`instance::RELAUNCH_ENV`] set, so it waits
//! for this one to exit (see `instance`).
//!
//! The checksum proves the download is the file the release lists, not
//! that the release is ours. Builds made with `RAMBLE_UPDATE_PUBLIC_KEY`
//! set also require `SHA256SUMS.minisig`, a minisign signature of the
//! sums by that key, so a hijacked release or account can't ship an
//! update (see [`UPDATE_KEY`]).
//!
//! Per platform, from what the release workflow ships:
//! - Windows: a zip with `ramble.exe` and `DirectML.dll` at its root.
//!   The running exe is replaced with `self_replace`. The DLL is loaded,
//!   so it can only be renamed aside; it is swapped only when it changed.
//! - Linux: a tar.gz with `ramble` in a folder. The binary is replaced
//!   with `self_replace`.
//! - macOS: `Ramble.app`, zipped. The whole bundle is swapped (it is
//!   signed as one piece), by two renames beside it.
//!
//! Ported from baucord's `updater.rs`.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};

use crate::instance;

/// The GitHub repository releases come from.
pub const REPO: &str = "mpwsh/ramble";

/// This build's version.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The releases page, for when Ramble can't update itself.
pub const RELEASES_PAGE: &str = "https://github.com/mpwsh/ramble/releases/latest";

/// The minisign public key releases are signed with, compiled in from
/// `RAMBLE_UPDATE_PUBLIC_KEY` (the key line of minisign's `.pub` file,
/// or the whole file). The release workflow sets it when the repository
/// has the key; local builds go without, and check the checksum alone.
const UPDATE_KEY: Option<&str> = option_env!("RAMBLE_UPDATE_PUBLIC_KEY");

/// The signature asset beside `SHA256SUMS`.
const SIGNATURE_ASSET: &str = "SHA256SUMS.minisig";

fn update_key() -> Option<&'static str> {
    UPDATE_KEY.filter(|k| !k.trim().is_empty())
}

/// A release newer than this build, with this platform's archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    /// The archive's download address.
    url: String,
    /// The archive's file name, as `SHA256SUMS` lists it.
    name: String,
    /// `SHA256SUMS`'s download address.
    sums_url: String,
    /// `SHA256SUMS.minisig`'s, when the release has one.
    sig_url: Option<String>,
}

/// The archive this platform updates from, for `version`. `None` where
/// releases have none (Intel Macs, among others): no update is offered.
fn asset_name(version: &str) -> Option<String> {
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-amd64.zip",
        ("windows", "aarch64") => "windows-arm64.zip",
        ("macos", "aarch64") => "macos.zip",
        ("linux", "x86_64") => "linux-amd64.tar.gz",
        ("linux", "aarch64") => "linux-arm64.tar.gz",
        _ => return None,
    };
    Some(format!("ramble-v{version}-{platform}"))
}

/// Is `remote` newer than `local`? Dotted numbers, a leading `v`
/// ignored, missing parts read as 0. Anything else is never newer.
pub fn is_newer(remote: &str, local: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> {
        v.trim()
            .trim_start_matches('v')
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    };
    match (parse(remote), parse(local)) {
        (Some(r), Some(l)) => {
            for i in 0..r.len().max(l.len()) {
                let (a, b) = (
                    r.get(i).copied().unwrap_or(0),
                    l.get(i).copied().unwrap_or(0),
                );
                if a != b {
                    return a > b;
                }
            }
            false
        }
        _ => false,
    }
}

/// The release in GitHub's "latest release" answer, when it is newer
/// than `current` and carries this platform's archive and the sums, and
/// the signature when `signed` builds require one.
fn pick(latest: &serde_json::Value, current: &str, signed: bool) -> Option<Release> {
    let tag = latest["tag_name"].as_str()?;
    if !is_newer(tag, current) {
        return None;
    }
    let version = tag.trim_start_matches('v').to_owned();
    let name = asset_name(&version)?;
    let assets = latest["assets"].as_array()?;
    let url_of = |wanted: &str| {
        assets
            .iter()
            .find(|a| a["name"].as_str() == Some(wanted))
            .and_then(|a| a["browser_download_url"].as_str())
            .map(str::to_owned)
    };
    let sig_url = url_of(SIGNATURE_ASSET);
    if signed && sig_url.is_none() {
        log::warn!("release {tag} has no {SIGNATURE_ASSET}; not offering it");
        return None;
    }
    Some(Release {
        url: url_of(&name)?,
        sums_url: url_of("SHA256SUMS")?,
        sig_url,
        version,
        name,
    })
}

fn agent(timeout: Duration) -> ureq::Agent {
    ramble_core::net::config()
        .timeout_global(Some(timeout))
        .user_agent(format!("Ramble/{CURRENT}"))
        .build()
        .into()
}

/// How long the archive's download may go without a byte arriving.
const STALL: Duration = Duration::from_secs(30);

/// For the archive: no limit on the whole download, which takes as long
/// as the line makes it, but one on each read, so a stalled one fails
/// (as the speech model's does, in ramble-core's `models`).
fn download_agent() -> ureq::Agent {
    ramble_core::net::config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(STALL))
        .timeout_recv_body(None)
        .timeout_per_read(Some(STALL))
        .user_agent(format!("Ramble/{CURRENT}"))
        .build()
        .into()
}

/// Where the check asks. `RAMBLE_UPDATE_URL` points it elsewhere, for
/// testing the updater against a stand-in.
fn latest_url() -> String {
    std::env::var("RAMBLE_UPDATE_URL")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{REPO}/releases/latest"))
}

/// Asks GitHub for the latest release. `Ok(None)`: up to date, or
/// nothing for this platform.
pub fn check() -> Result<Option<Release>, String> {
    if asset_name(CURRENT).is_none() {
        return Ok(None);
    }
    let body = agent(Duration::from_secs(10))
        .get(&latest_url())
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())?;
    let latest: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(pick(&latest, CURRENT, update_key().is_some()))
}

// ── Where things go ────────────────────────────────────────────────────

/// The running executable, resolved once: on Linux `current_exe` turns
/// into `… (deleted)` once `self_replace` has moved a new file over it.
fn current_exe() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| format!("can't find Ramble's own file: {e}"))?;
    Ok(fs::canonicalize(&exe).unwrap_or(exe))
}

/// The `Ramble.app` an exe runs from, on macOS.
fn bundle_root(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let root = contents.parent()?;
    let is_bundle = macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && root.extension()? == "app";
    is_bundle.then(|| root.to_path_buf())
}

/// The folder the update is downloaded and unpacked in: beside the app,
/// on its volume, so putting it in place is a rename.
fn work_dir(exe: &Path) -> PathBuf {
    let beside = bundle_root(exe)
        .as_deref()
        .and_then(Path::parent)
        .or_else(|| exe.parent())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    beside.join(".ramble-update")
}

/// Removes what an earlier update left: the work folder, and on Windows
/// the DLL renamed aside while it was loaded. Run at startup.
pub fn clean_up() {
    let Ok(exe) = current_exe() else { return };
    let _ = fs::remove_dir_all(work_dir(&exe));
    if let Some(dir) = exe.parent() {
        let _ = fs::remove_file(dir.join("DirectML.dll.old"));
    }
}

// ── Download ───────────────────────────────────────────────────────────

/// Downloads the release's archive into the work folder and checks it
/// against `SHA256SUMS`. `progress` gets the fraction done, as `f32`
/// bits.
pub fn download(release: &Release, progress: &AtomicU32) -> Result<PathBuf, String> {
    let exe = current_exe()?;
    let work = work_dir(&exe);
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work).map_err(|e| {
        format!(
            "Ramble can't write to {}, so it can't update itself there ({e})",
            work.parent().unwrap_or(&work).display()
        )
    })?;

    // The sums and the signature are a few hundred bytes.
    let agent = agent(Duration::from_secs(60));
    let sums = agent
        .get(&release.sums_url)
        .call()
        .map_err(|e| format!("the checksums would not download: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("the checksums would not download: {e}"))?;
    if let Some(key) = update_key() {
        let sig_url = release
            .sig_url
            .as_deref()
            .ok_or("the release is not signed")?;
        let sig = agent
            .get(sig_url)
            .call()
            .map_err(|e| format!("the signature would not download: {e}"))?
            .body_mut()
            .read_to_string()
            .map_err(|e| format!("the signature would not download: {e}"))?;
        verify_sums(key, &sums, &sig)?;
    }
    let expected = sum_for(&sums, &release.name)
        .ok_or_else(|| format!("the release lists no checksum for {}", release.name))?;

    let mut resp = download_agent()
        .get(&release.url)
        .call()
        .map_err(|e| format!("the download failed: {e}"))?;
    let total: Option<u64> = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    let dest = work.join(&release.name);
    let mut file = fs::File::create(&dest).map_err(|e| format!("can't save the download: {e}"))?;
    let mut reader = resp.body_mut().as_reader();
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done: u64 = 0;
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("the download failed: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("can't save the download: {e}"))?;
        hasher.update(&buf[..n]);
        done += n as u64;
        if let Some(total) = total.filter(|t| *t > 0) {
            let frac = (done as f64 / total as f64).clamp(0.0, 1.0) as f32;
            progress.store(frac.to_bits(), Ordering::Relaxed);
        }
    }
    drop(file);
    let got = format!("{:x}", hasher.finalize());
    if got != expected {
        let _ = fs::remove_dir_all(&work);
        return Err("the download is damaged (its checksum doesn't match)".into());
    }
    Ok(dest)
}

/// Checks that `sig` is `key`'s minisign signature of `sums`. Only
/// prehashed signatures (minisign's default since 0.8) are accepted.
fn verify_sums(key: &str, sums: &str, sig: &str) -> Result<(), String> {
    // The key alone, or the whole `.pub` file with its comment line.
    let key_line = key
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty() && !l.starts_with("untrusted comment:"))
        .unwrap_or_default();
    let key = PublicKey::from_base64(key_line)
        .map_err(|e| format!("this build's update key is unreadable: {e}"))?;
    let sig = Signature::decode(sig)
        .map_err(|e| format!("the release's signature is unreadable: {e}"))?;
    key.verify(sums.as_bytes(), &sig, false)
        .map_err(|e| format!("the release's signature doesn't match Ramble's key: {e}"))
}

/// The SHA-256 `SHA256SUMS` gives for `name` (`sha256sum`'s format:
/// the hash, a space, a space or `*`, the name).
fn sum_for(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, file) = line.split_once(char::is_whitespace)?;
        (file.trim_start_matches([' ', '*']) == name).then(|| hash.to_ascii_lowercase())
    })
}

// ── Install ────────────────────────────────────────────────────────────

/// Puts the downloaded archive in place of the running app, and returns
/// the executable to start. On failure the installed app is left as it
/// was (the bundle and the DLL are put back; `self_replace` changes
/// nothing when it fails).
pub fn install(archive: &Path) -> Result<PathBuf, String> {
    let exe = current_exe()?;
    let work = work_dir(&exe);
    let unpacked = work.join("new");
    let result = if let Some(app) = bundle_root(&exe) {
        install_bundle(archive, &app, &unpacked, &work.join("old.app"))
    } else {
        install_binary(archive, &exe, &unpacked)
    };
    let _ = fs::remove_dir_all(&work);
    result
}

/// macOS: swaps `Ramble.app` whole.
fn install_bundle(
    archive: &Path,
    app: &Path,
    unpacked: &Path,
    aside: &Path,
) -> Result<PathBuf, String> {
    unzip(archive, unpacked, |_| true)?;
    let fresh = unpacked.join("Ramble.app");
    let new_exe = fresh.join("Contents").join("MacOS").join("ramble");
    if !new_exe.is_file() {
        return Err("the update has no Ramble.app in it".into());
    }
    make_executable(&new_exe)?;
    let _ = fs::remove_dir_all(aside);
    fs::rename(app, aside)
        .map_err(|e| format!("can't move {} aside to replace it: {e}", app.display()))?;
    if let Err(e) = fs::rename(&fresh, app) {
        let _ = fs::rename(aside, app);
        return Err(format!("can't put the new Ramble.app in place: {e}"));
    }
    Ok(app.join("Contents").join("MacOS").join("ramble"))
}

/// Windows and Linux: replaces the running binary, and on Windows the
/// DLL beside it when it changed.
fn install_binary(archive: &Path, exe: &Path, unpacked: &Path) -> Result<PathBuf, String> {
    let exe_name = format!("ramble{}", std::env::consts::EXE_SUFFIX);
    let is_tar = archive.extension().is_some_and(|e| e == "gz");
    if is_tar {
        untar_named(archive, unpacked, &exe_name)?;
    } else {
        unzip(archive, unpacked, |p| p.components().count() == 1)?;
    }
    let new_exe = unpacked.join(&exe_name);
    if !new_exe.is_file() {
        return Err(format!("the update has no {exe_name} in it"));
    }
    make_executable(&new_exe)?;

    let dir = exe.parent().ok_or("Ramble's folder is unknown")?;
    let dll = unpacked.join("DirectML.dll");
    let installed_dll = dir.join("DirectML.dll");
    let dll_swapped = dll.is_file() && replace_dll(&dll, &installed_dll)?;
    if let Err(e) = self_replace::self_replace(&new_exe) {
        if dll_swapped {
            // The old exe stays, so the DLL it was built with goes back.
            let _ = fs::remove_file(&installed_dll);
            let _ = fs::rename(installed_dll.with_extension("dll.old"), &installed_dll);
        }
        return Err(format!("can't replace {exe_name}: {e}"));
    }
    Ok(exe.to_path_buf())
}

/// Puts `fresh` at `installed` when they differ, and says whether it
/// did. The installed one is loaded, so it is renamed aside (Windows
/// allows that) rather than overwritten, and removed at the next start
/// ([`clean_up`]).
fn replace_dll(fresh: &Path, installed: &Path) -> Result<bool, String> {
    if fs::read(fresh).ok() == fs::read(installed).ok() {
        return Ok(false);
    }
    let aside = installed.with_extension("dll.old");
    let _ = fs::remove_file(&aside);
    if installed.exists() {
        fs::rename(installed, &aside).map_err(|e| format!("can't replace DirectML.dll: {e}"))?;
    }
    if let Err(e) = fs::copy(fresh, installed) {
        let _ = fs::rename(&aside, installed);
        return Err(format!("can't replace DirectML.dll: {e}"));
    }
    Ok(true)
}

/// Unpacks the zip's entries that `keep` accepts into `dest`, keeping
/// Unix modes. Entries that would land outside `dest`, and links, refuse
/// the whole archive; macOS archive litter is skipped.
fn unzip(archive: &Path, dest: &Path, keep: impl Fn(&Path) -> bool) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| format!("can't open the update: {e}"))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| format!("can't read the update: {e}"))?;
    fs::create_dir_all(dest).map_err(|e| format!("can't unpack the update: {e}"))?;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| format!("can't read the update: {e}"))?;
        let relative = entry
            .enclosed_name()
            .ok_or_else(|| format!("the update has an unsafe path: {}", entry.name()))?;
        let litter = relative.components().any(|c| {
            let c = c.as_os_str().to_string_lossy();
            c == "__MACOSX" || c.starts_with("._")
        });
        if litter || !keep(&relative) {
            continue;
        }
        let out = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&out).map_err(|e| format!("can't unpack the update: {e}"))?;
            continue;
        }
        let mode = entry.unix_mode();
        if mode.is_some_and(|m| m & 0o170_000 == 0o120_000) {
            return Err(format!(
                "the update has a link in it: {}",
                relative.display()
            ));
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("can't unpack the update: {e}"))?;
        }
        let mut file =
            fs::File::create(&out).map_err(|e| format!("can't unpack the update: {e}"))?;
        io::copy(&mut entry, &mut file).map_err(|e| format!("can't unpack the update: {e}"))?;
        drop(file);
        set_mode(&out, mode)?;
    }
    Ok(())
}

/// Unpacks the file named `name`, wherever it is in the tar.gz, into
/// `dest`.
fn untar_named(archive: &Path, dest: &Path, name: &str) -> Result<(), String> {
    let file = fs::File::open(archive).map_err(|e| format!("can't open the update: {e}"))?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    fs::create_dir_all(dest).map_err(|e| format!("can't unpack the update: {e}"))?;
    for entry in tar
        .entries()
        .map_err(|e| format!("can't read the update: {e}"))?
    {
        let mut entry = entry.map_err(|e| format!("can't read the update: {e}"))?;
        let is_it = entry.header().entry_type().is_file()
            && entry
                .path()
                .ok()
                .and_then(|p| p.file_name().map(|f| f == name))
                .unwrap_or(false);
        if is_it {
            let mut out = fs::File::create(dest.join(name))
                .map_err(|e| format!("can't unpack the update: {e}"))?;
            io::copy(&mut entry, &mut out).map_err(|e| format!("can't unpack the update: {e}"))?;
            return Ok(());
        }
    }
    Err(format!("the update has no {name} in it"))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: Option<u32>) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let Some(mode) = mode else { return Ok(()) };
    fs::set_permissions(path, fs::Permissions::from_mode(mode & 0o7777))
        .map_err(|e| format!("can't unpack the update: {e}"))
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the Unix version can fail; pedantic lint, not on by default"
)]
fn set_mode(_path: &Path, _mode: Option<u32>) -> Result<(), String> {
    Ok(())
}

#[cfg(unix)]
fn make_executable(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(path)
        .map_err(|e| format!("can't unpack the update: {e}"))?
        .permissions();
    perms.set_mode(perms.mode() | 0o755);
    fs::set_permissions(path, perms).map_err(|e| format!("can't unpack the update: {e}"))
}

#[cfg(not(unix))]
#[allow(
    clippy::unnecessary_wraps,
    reason = "the Unix version can fail; pedantic lint, not on by default"
)]
fn make_executable(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// Starts `exe`; the caller then quits its event loop, so this copy
/// shuts down the normal way (the engine stops, the mic closes, logs
/// flush). The new copy waits for this one to be gone before claiming
/// the instance (`instance::RELAUNCH_ENV`); without that, it would find
/// this one still answering and quit.
pub fn relaunch(exe: &Path) -> Result<(), String> {
    log::info!("updated; starting {}", exe.display());
    std::process::Command::new(exe)
        .args(std::env::args_os().skip(1))
        .env(instance::RELAUNCH_ENV, "1")
        .spawn()
        .map_err(|e| format!("the new version would not start: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_versions() {
        assert!(is_newer("v0.2.3", "0.2.2"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("v0.2.2", "0.2.2"));
        assert!(!is_newer("0.2.1", "0.2.2"));
        assert!(!is_newer("0.3", "0.3.0"));
        assert!(!is_newer("v0.3.0-rc1", "0.2.2"));
        assert!(!is_newer("latest", "0.2.2"));
    }

    #[test]
    fn picks_this_platforms_archive() {
        let Some(name) = asset_name("9.0.0") else {
            return; // no releases for this platform
        };
        let latest = serde_json::json!({
            "tag_name": "v9.0.0",
            "assets": [
                { "name": "ramble-v9.0.0-other.zip", "browser_download_url": "https://x/other" },
                { "name": name, "browser_download_url": "https://x/mine" },
                { "name": "SHA256SUMS", "browser_download_url": "https://x/sums" },
            ]
        });
        let r = pick(&latest, "0.2.2", false).unwrap();
        assert_eq!(
            (r.version.as_str(), r.url.as_str()),
            ("9.0.0", "https://x/mine")
        );
        assert_eq!(r.sums_url, "https://x/sums");
        // Not newer, or no sums: nothing.
        assert_eq!(pick(&latest, "9.0.0", false), None);
        let mut no_sums = latest.clone();
        no_sums["assets"].as_array_mut().unwrap().pop();
        assert_eq!(pick(&no_sums, "0.2.2", false), None);
    }

    #[test]
    fn a_signed_build_is_not_offered_an_unsigned_release() {
        let Some(name) = asset_name("9.0.0") else {
            return;
        };
        let mut latest = serde_json::json!({
            "tag_name": "v9.0.0",
            "assets": [
                { "name": name, "browser_download_url": "https://x/mine" },
                { "name": "SHA256SUMS", "browser_download_url": "https://x/sums" },
            ]
        });
        assert_eq!(pick(&latest, "0.2.2", true), None);
        latest["assets"].as_array_mut().unwrap().push(
            serde_json::json!({ "name": SIGNATURE_ASSET, "browser_download_url": "https://x/sig" }),
        );
        let r = pick(&latest, "0.2.2", true).expect("a signed release is offered");
        assert_eq!(r.sig_url.as_deref(), Some("https://x/sig"));
    }

    // minisign's own test vector (minisign-verify's docs): `key` signed
    // the four bytes "test", prehashed.
    const TEST_KEY: &str = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
    const TEST_SIG: &str = "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1633700835\tfile:test\tprehashed
wLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==";

    #[test]
    fn a_signature_by_the_key_passes() {
        assert_eq!(verify_sums(TEST_KEY, "test", TEST_SIG), Ok(()));
    }

    #[test]
    fn the_key_may_come_as_the_whole_pub_file() {
        let file = format!("untrusted comment: minisign public key E7620F1842B4E81F\n{TEST_KEY}\n");
        assert_eq!(verify_sums(&file, "test", TEST_SIG), Ok(()));
    }

    #[test]
    fn changed_sums_fail_the_signature() {
        assert!(verify_sums(TEST_KEY, "Test", TEST_SIG).is_err());
    }

    #[test]
    fn another_key_fails_the_signature() {
        // A valid key with another id.
        let other = "RWTAPRW2qy9FjsBiMFZmd3qYnHxs0emlyF2ROy3lmYNpH0K69YEYALLy";
        assert!(verify_sums(other, "test", TEST_SIG).is_err());
    }

    #[test]
    fn reads_sha256sums() {
        let sums = "abc123  ramble-v1.0.0-linux-amd64.tar.gz\nDEF456 *ramble-v1.0.0-macos.zip\n";
        assert_eq!(
            sum_for(sums, "ramble-v1.0.0-macos.zip").as_deref(),
            Some("def456")
        );
        assert_eq!(
            sum_for(sums, "ramble-v1.0.0-linux-amd64.tar.gz").as_deref(),
            Some("abc123")
        );
        assert_eq!(sum_for(sums, "ramble-v1.0.0-windows-amd64.zip"), None);
    }

    #[test]
    fn finds_the_app_bundle() {
        let exe = Path::new("/Applications/Ramble.app/Contents/MacOS/ramble");
        assert_eq!(
            bundle_root(exe),
            Some(PathBuf::from("/Applications/Ramble.app"))
        );
        assert_eq!(work_dir(exe), PathBuf::from("/Applications/.ramble-update"));
        let bare = Path::new("/home/me/ramble/ramble");
        assert_eq!(bundle_root(bare), None);
        assert_eq!(
            work_dir(bare),
            PathBuf::from("/home/me/ramble/.ramble-update")
        );
    }
}
