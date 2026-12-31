use crate::{
    library::{self, Library},
    model::{self, Item, Playback},
    settings,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const TRACK_LIMIT: usize = 100;
const PLAYLIST_LIMIT: usize = 25;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Entries {
    pub tracks: Vec<Item>,
    pub playlists: Vec<Playlist>,
    #[serde(skip)]
    pub save_failed: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Playlist {
    pub id: String,
    pub name: Option<String>,
}

pub fn path() -> Option<PathBuf> {
    Some(settings::config_dir()?.join("history.json"))
}

pub(crate) struct History {
    pub entries: Arc<Entries>,
    path: Option<PathBuf>,
    current_track: Option<String>,
    current_playlist: Option<String>,
}

impl History {
    pub fn load(path: Option<PathBuf>) -> Self {
        let mut entries: Entries = path
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        entries.tracks.truncate(TRACK_LIMIT);
        entries.playlists.truncate(PLAYLIST_LIMIT);
        Self {
            entries: Arc::new(entries),
            path,
            current_track: None,
            current_playlist: None,
        }
    }

    pub fn observe(&mut self, playback: &Playback, library: &Library) {
        if !playback.is_playing {
            return;
        }
        let Some(item) = &playback.item else { return };
        let Some(uri) = model::track_uri(&item.uri) else {
            return;
        };
        let playlist = playback.context.as_ref().and_then(|context| {
            let id = context.uri.as_deref()?.strip_prefix("spotify:playlist:")?;
            library::valid_id(id).then_some((id, context))
        });
        let playlist_id = playlist.map(|(id, _)| id);
        let track_changed = self.current_track.as_deref() != Some(&uri);
        let playlist_changed = self.current_playlist.as_deref() != playlist_id;
        if !track_changed && !playlist_changed {
            return;
        }
        self.current_track = Some(uri.clone());
        self.current_playlist = playlist_id.map(str::to_owned);

        let entries = Arc::make_mut(&mut self.entries);
        if track_changed {
            let track = Item {
                uri,
                name: item.name.clone(),
                artists: item.artists.clone(),
                duration_ms: item.duration_ms,
                album: item.album.clone(),
                ..Item::default()
            };
            entries.tracks.retain(|entry| entry.uri != track.uri);
            entries.tracks.insert(0, track);
            entries.tracks.truncate(TRACK_LIMIT);
        }
        if let Some((id, context)) = playlist.filter(|_| playlist_changed) {
            let name = context
                .name
                .as_ref()
                .filter(|name| !name.is_empty())
                .or_else(|| {
                    library
                        .playlists
                        .iter()
                        .find(|playlist| playlist.id == id)
                        .map(|p| &p.name)
                })
                .or_else(|| {
                    entries
                        .playlists
                        .iter()
                        .find(|playlist| playlist.id == id)?
                        .name
                        .as_ref()
                })
                .cloned();
            entries.playlists.retain(|entry| entry.id != id);
            entries.playlists.insert(
                0,
                Playlist {
                    id: id.into(),
                    name,
                },
            );
            entries.playlists.truncate(PLAYLIST_LIMIT);
        }
        if track_changed || (playlist_changed && playlist.is_some()) {
            entries.save_failed = save(self.path.as_deref(), entries).is_err();
        }
    }

    pub fn clear(&mut self) {
        let cleared = Entries::default();
        if save(self.path.as_deref(), &cleared).is_ok() {
            self.entries = Arc::new(cleared);
        } else {
            Arc::make_mut(&mut self.entries).save_failed = true;
        }
    }
}

fn save(path: Option<&Path>, entries: &Entries) -> io::Result<()> {
    let Some(path) = path else { return Ok(()) };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let pending = path.with_extension(format!("{}.tmp", rand::random::<u64>()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&pending)?;
    let result = serde_json::to_writer(&mut file, entries)
        .map_err(io::Error::from)
        .and_then(|()| file.flush());
    drop(file);
    let result = result.and_then(|()| fs::rename(&pending, path));
    if result.is_err() {
        let _ = fs::remove_file(pending);
    }
    result
}
