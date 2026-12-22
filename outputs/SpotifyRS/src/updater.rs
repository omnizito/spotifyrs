//! Finds, verifies and applies new releases published on GitHub.

use reqwest::blocking::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

pub const RELEASES_PAGE: &str = "https://github.com/omnizito/spotifyrs/releases/latest";
const LATEST: &str = "https://api.github.com/repos/omnizito/spotifyrs/releases/latest";
const DOWNLOADS: &str = "https://github.com/omnizito/spotifyrs/releases/download/";
const SETUP: &str = "SpotifyRS-Windows-x64-Setup.exe";
const APPIMAGE: &str = "SpotifyRS-Linux-x86_64.AppImage";
const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;

/// How this copy of SpotifyRS was installed, which decides how it can update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Install {
    /// Windows installer. The new installer runs silently after the app closes.
    Setup { downloads: PathBuf },
    /// AppImage. The file is replaced while the running copy keeps its contents.
    AppImage(PathBuf),
    /// Portable copy or system package. SpotifyRS only announces new versions.
    Manual,
}

impl Install {
    pub fn detect() -> Self {
        #[cfg(windows)]
        if let (Ok(executable), Some(config)) =
            (std::env::current_exe(), crate::settings::config_dir())
        {
            if executable.with_file_name("unins000.exe").is_file() {
                return Self::Setup {
                    downloads: config.join("updates"),
                };
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(path) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
            if path.is_absolute() && path.is_file() {
                return Self::AppImage(path);
            }
        }
        Self::Manual
    }

    /// Removes an installer left over from an earlier update.
    pub fn clean_up(&self) {
        if let Self::Setup { downloads } = self {
            let _ = fs::remove_file(downloads.join(SETUP));
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    UpToDate,
    /// Newer version that has to be downloaded by the user.
    Available(String),
    Ready(Update),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    file: PathBuf,
    setup: bool,
}

impl Update {
    /// Applies the update. Call it as the last step before the app exits.
    pub fn finish(&self, restart: bool) -> io::Result<()> {
        let mut command = Command::new(&self.file);
        if self.setup {
            command.args([
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/NOCLOSEAPPLICATIONS",
            ]);
            if restart {
                command.arg("/RELAUNCH=1");
            }
        } else if !restart {
            return Ok(());
        }
        command.spawn().map(|_| ())
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
    browser_download_url: String,
}

pub fn check(install: &Install) -> Result<Outcome, String> {
    let client = Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(900))
        .user_agent(concat!("SpotifyRS/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| error.to_string())?;
    check_from(
        &client,
        LATEST,
        DOWNLOADS,
        env!("CARGO_PKG_VERSION"),
        install,
    )
}

fn check_from(
    client: &Client,
    latest: &str,
    downloads: &str,
    current: &str,
    install: &Install,
) -> Result<Outcome, String> {
    let body = fetch(client, latest, 2 * 1024 * 1024)?;
    let release: Release = serde_json::from_slice(&body).map_err(|error| error.to_string())?;
    let version = release.tag_name.trim_start_matches('v').to_owned();
    let newest = parse(&version).ok_or("invalid release version")?;
    if parse(current).is_some_and(|current| newest <= current) {
        return Ok(Outcome::UpToDate);
    }
    let (name, file, setup) = match install {
        Install::Setup { downloads } => (SETUP, downloads.join(SETUP), true),
        Install::AppImage(path) => (APPIMAGE, path.clone(), false),
        Install::Manual => return Ok(Outcome::Available(version)),
    };
    let asset = release
        .assets
        .iter()
        .find(|asset| asset.name == name && asset.browser_download_url.starts_with(downloads))
        .ok_or("the release has no file for this system")?;
    let expected = asset
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or("the release has no checksum")?;
    let contents = fetch(client, &asset.browser_download_url, MAX_DOWNLOAD)?;
    let actual: String = Sha256::digest(&contents)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if !actual.eq_ignore_ascii_case(expected) {
        return Err("the download does not match its checksum".into());
    }
    store(&file, &contents).map_err(|error| error.to_string())?;
    Ok(Outcome::Ready(Update {
        version,
        file,
        setup,
    }))
}

fn fetch(client: &Client, url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let response = client
        .get(url)
        .send()
        .and_then(|response| response.error_for_status())
        .map_err(|error| error.to_string())?;
    let mut contents = Vec::new();
    response
        .take(limit + 1)
        .read_to_end(&mut contents)
        .map_err(|error| error.to_string())?;
    if contents.len() as u64 > limit {
        return Err("the download is too large".into());
    }
    Ok(contents)
}

/// Writes next to the destination first, so it is never left half-written.
fn store(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let pending = path.with_extension("download");
    let result = fs::write(&pending, contents)
        .and_then(|()| make_executable(&pending))
        .and_then(|()| fs::rename(&pending, path));
    if result.is_err() {
        let _ = fs::remove_file(&pending);
    }
    result
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> io::Result<()> {
    Ok(())
}

fn parse(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.trim_start_matches('v').split('.');
    let parsed = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    parts.next().is_none().then_some(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, net::TcpListener};

    fn check_release(
        tag: &str,
        digest: &str,
        install: &Install,
        requests: usize,
    ) -> Result<Outcome, String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let assets: Vec<_> = [SETUP, APPIMAGE]
            .iter()
            .map(|name| {
                serde_json::json!({"name": name, "digest": digest, "browser_download_url": format!("{base}{name}")})
            })
            .collect();
        let release = serde_json::json!({"tag_name": tag, "assets": assets}).to_string();
        let server = std::thread::spawn(move || {
            for body in [release.as_str(), "new version"].iter().take(requests) {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let result = check_from(&client, &format!("{base}latest"), &base, "0.1.9", install);
        server.join().unwrap();
        result
    }

    #[test]
    fn downloads_only_newer_releases_that_match_their_checksum() {
        let folder =
            std::env::temp_dir().join(format!("spotifyrs-update-{}", rand::random::<u64>()));
        let file = folder.join("SpotifyRS.AppImage");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&file, "old version").unwrap();
        let install = Install::AppImage(file.clone());
        let digest: String = Sha256::digest(b"new version")
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let digest = format!("sha256:{digest}");

        assert_eq!(
            check_release("v0.1.9", &digest, &install, 1),
            Ok(Outcome::UpToDate)
        );
        assert_eq!(
            check_release("v0.1.8", &digest, &install, 1),
            Ok(Outcome::UpToDate)
        );
        assert_eq!(
            check_release("v0.1.10", &digest, &Install::Manual, 1),
            Ok(Outcome::Available("0.1.10".into()))
        );
        assert!(check_release("v0.1.10", "sha256:00", &install, 2).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "old version");

        let Ok(Outcome::Ready(update)) = check_release("v0.1.10", &digest, &install, 2) else {
            panic!("the update was not downloaded");
        };
        assert_eq!(update.version, "0.1.10");
        assert_eq!(fs::read_to_string(&file).unwrap(), "new version");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);

        let install = Install::Setup {
            downloads: folder.join("updates"),
        };
        assert!(matches!(
            check_release("v1.0.0", &digest, &install, 2),
            Ok(Outcome::Ready(Update { setup: true, .. }))
        ));
        assert!(folder.join("updates").join(SETUP).is_file());
        install.clean_up();
        assert!(!folder.join("updates").join(SETUP).exists());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn rejects_unexpected_version_formats() {
        assert_eq!(parse("v1.20.3"), Some([1, 20, 3]));
        for version in ["", "1.2", "1.2.3.4", "1.2.3-beta", "latest"] {
            assert_eq!(parse(version), None);
        }
    }
}
