use crate::{credentials, settings, soloist};
use std::{
    env, fs,
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

const EXE: &str = if cfg!(windows) {
    "soloist.exe"
} else {
    "soloist"
};

pub const DEVICE_NAME: &str = "SpotifyRS local";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

pub struct LocalSoloist(Child);

impl Drop for LocalSoloist {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn path_file() -> Option<PathBuf> {
    Some(settings::config_dir()?.join("soloist-path.txt"))
}

/// Soloist's own output, kept so a failed start or a device that never shows
/// up in Spotify can be diagnosed. Replaced on every start.
pub fn log_file() -> Option<PathBuf> {
    Some(settings::config_dir()?.join("soloist.log"))
}

fn open_log() -> Option<(PathBuf, fs::File, fs::File)> {
    let path = log_file()?;
    fs::create_dir_all(path.parent()?).ok()?;
    let out = fs::File::create(&path).ok()?;
    let err = out.try_clone().ok()?;
    Some((path, out, err))
}

/// The last meaningful line Soloist printed, so the user sees why it stopped.
fn last_log_line(path: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let line = text.lines().rev().map(str::trim).find(|line| !line.is_empty())?;
    let line = if key.is_empty() {
        line.to_owned()
    } else {
        line.replace(key, "***")
    };
    Some(line.chars().take(200).collect())
}

fn with_details(message: String, log: Option<&Path>, key: &str) -> String {
    let Some(path) = log else { return message };
    let file = path.to_string_lossy();
    match last_log_line(path, key) {
        Some(line) => format!("{message} Detalhes: {line} ({file})"),
        None => format!("{message} Detalhes: {file}"),
    }
}

pub const REUSED: &str =
    "A usar um Soloist que já estava a correr neste endereço. No Spotify, aparece com o nome com que foi iniciado.";

fn is_soloist(path: &Path) -> bool {
    let named_soloist = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            if cfg!(windows) {
                name.eq_ignore_ascii_case(EXE)
            } else {
                name == EXE
            }
        });
    if !named_soloist {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(target_os = "linux"))]
    path.is_file()
}

pub fn find_executable() -> Option<PathBuf> {
    let stored = path_file()
        .and_then(|file| fs::read_to_string(file).ok())
        .map(PathBuf::from);
    let beside_app = env::current_exe()
        .ok()
        .and_then(|file| Some(file.parent()?.join(EXE)));
    stored
        .into_iter()
        .chain(beside_app)
        .chain(platform_paths())
        .find(|path| path.is_absolute() && is_soloist(path))
}

#[cfg(windows)]
fn platform_paths() -> impl Iterator<Item = PathBuf> {
    let profile = env::var_os("USERPROFILE").map(PathBuf::from);
    [
        "Documents/spotifyrs/soloist_release_windows_x86_64",
        "Downloads/soloist_release_windows_x86_64",
        "Documents/spotifyrs",
    ]
    .into_iter()
    .filter_map(move |folder| Some(profile.as_ref()?.join(folder).join(EXE)))
}

#[cfg(target_os = "linux")]
fn platform_paths() -> impl Iterator<Item = PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    let home_release = env::var_os("HOME")
        .map(|home| PathBuf::from(home).join("soloist_release_x86_64").join(EXE));
    env::split_paths(&path)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(EXE))
        .chain(home_release)
        .collect::<Vec<_>>()
        .into_iter()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn platform_paths() -> impl Iterator<Item = PathBuf> {
    std::iter::empty()
}

pub fn start(
    address: SocketAddr,
    executable: &str,
    key: &str,
    remember: bool,
    cancelled: &AtomicBool,
) -> Result<(Option<LocalSoloist>, Option<String>), String> {
    let entered = key.trim();
    if TcpStream::connect_timeout(&address, Duration::from_millis(250)).is_ok() {
        soloist::request(address, "get_auth_state").map_err(|_| {
            "A porta está ocupada. Confirma o endereço do Soloist em Ligações.".to_string()
        })?;
        let note = if remember && !entered.is_empty() {
            match saved_key() {
                Some(saved) if saved == entered => None,
                Some(_) => Some("Para trocar a chave guardada, usa «Esquecer chave» primeiro."),
                None if store_key(entered).is_ok() => {
                    Some("Chave guardada. Será usada no próximo arranque do Soloist.")
                }
                None => Some("Não foi possível guardar a chave no cofre do sistema."),
            }
        } else {
            Some(REUSED)
        };
        return Ok((None, note.map(str::to_owned)));
    }
    let path = Path::new(executable.trim().trim_matches('"'));
    if !path.is_absolute() || !is_soloist(path) {
        return Err(format!(
            "Indica o caminho completo do executável oficial {EXE}."
        ));
    }
    let saved = if entered.is_empty() {
        saved_key()
    } else {
        None
    };
    let key = saved.as_deref().unwrap_or(entered);
    if key.is_empty() {
        return Err("Introduz a tua chave Soloist para iniciar a reprodução local.".into());
    }
    let mut command = Command::new(path);
    command
        .args(["--device-name", DEVICE_NAME, "--api-key", key, "--ws"])
        .arg(address.to_string())
        .args(["--cache-size", "100"])
        .stdin(Stdio::null());
    // Keep Soloist's output instead of discarding it: when the device does not
    // appear in Spotify, this log is the only place that says why.
    let log = match open_log() {
        Some((path, out, err)) => {
            command.stdout(out).stderr(err);
            Some(path)
        }
        None => {
            command.stdout(Stdio::null()).stderr(Stdio::null());
            None
        }
    };
    // Soloist runs from its own folder so it finds files shipped beside it.
    if let Some(folder) = path.parent() {
        command.current_dir(folder);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut process = LocalSoloist(
        command
            .spawn()
            .map_err(|error| format!("Não foi possível iniciar o Soloist: {error}"))?,
    );
    // The first start on a new machine can be slow (antivirus scans of a fresh
    // download, cache creation), so allow more than a few seconds.
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    while Instant::now() < deadline {
        if cancelled.load(Ordering::Relaxed) {
            return Err("Arranque do Soloist cancelado.".into());
        }
        if let Some(status) = process
            .0
            .try_wait()
            .map_err(|_| "Não foi possível verificar o processo Soloist.")?
        {
            return Err(if status.code() == Some(10) {
                "Esta versão do Soloist expirou. Descarrega a versão oficial mais recente.".into()
            } else {
                with_details(
                    format!("O Soloist terminou ao iniciar ({status}). Verifica a chave, a versão e se já existe outra instância."),
                    log.as_deref(),
                    key,
                )
            });
        }
        if TcpStream::connect_timeout(&address, Duration::from_millis(150)).is_ok() {
            soloist::request(address, "get_auth_state")?;
            if let Some(file) = path_file() {
                if let Some(parent) = file.parent() {
                    let _ = fs::create_dir_all(parent)
                        .and_then(|_| fs::write(&file, path.to_string_lossy().as_bytes()));
                }
            }
            let warning = (remember && !entered.is_empty() && store_key(key).is_err()).then(|| {
                "O Soloist arrancou, mas não foi possível guardar a chave no cofre do sistema."
                    .to_string()
            });
            return Ok((Some(process), warning));
        }
        thread::sleep(Duration::from_millis(100));
    }
    Err(with_details(
        "O Soloist não ficou disponível. Verifica a chave e se a porta está livre.".into(),
        log.as_deref(),
        key,
    ))
}

const KEY_TARGET: &str = "SpotifyRS/Soloist";

pub fn saved_key() -> Option<String> {
    credentials::read(KEY_TARGET)
}

fn store_key(key: &str) -> std::io::Result<()> {
    credentials::write(KEY_TARGET, key)
}

pub fn forget_key() -> std::io::Result<()> {
    credentials::delete(KEY_TARGET)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_details_show_the_last_log_line_without_the_key() {
        let dir = env::temp_dir().join(format!("spotifyrs-log-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let log = dir.join("soloist.log");
        fs::write(&log, "starting\nlogin failed for key SECRET123\n\n").unwrap();
        let message = with_details("Falhou.".into(), Some(&log), "SECRET123");
        assert!(message.starts_with("Falhou. Detalhes: login failed for key ***"));
        assert!(!message.contains("SECRET123"));
        assert_eq!(with_details("Falhou.".into(), None, "k"), "Falhou.");
        fs::remove_dir_all(dir).unwrap();
    }
}
