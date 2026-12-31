use crate::{
    api::{self, ApiError, SpotifyApi},
    auth,
    history::{Entries, History},
    library::{self, Library},
    model::{self, Device, Item, Playback, Repeat, DEMO_TRACKS},
};
use rand::seq::SliceRandom;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
        Arc,
    },
    time::{Duration, Instant},
};

pub enum Command {
    Login(String),
    Soloist {
        address: String,
        activate: bool,
    },
    StartSoloist {
        address: String,
        executable: String,
        key: String,
        remember: bool,
        activate: bool,
    },
    ForgetSoloistKey,
    ForgetAuthorization,
    RestoreAuthorization(String),
    Catalog(String),
    AuthorizeLibrary(String),
    LoadLibrary(usize),
    OpenCollection(String, usize),
    Search(String),
    LoadQueue,
    ClearHistory,
    PlayTrack(String),
    Demo,
    Logout,
    Refresh,
    Poll,
    Toggle,
    Next,
    Previous,
    CycleRepeat,
    SetShuffle(bool),
    SmartShuffle,
    SetVolume(u8),
    Seek {
        uri: String,
        device_id: String,
        position_ms: u64,
    },
    Transfer(usize),
    Stop,
}

/// Restart a repeated track this long before it ends, so the next one never starts.
const REPEAT_MARGIN: Duration = Duration::from_millis(900);

#[derive(Clone, Default)]
pub struct Snapshot {
    pub smart: Option<SmartShuffle>,
    /// Track that SpotifyRS repeats itself because the player cannot.
    pub repeat_one: Option<String>,
    pub soloist: bool,
    pub connected: bool,
    pub demo: bool,
    pub busy: bool,
    pub fresh: bool,
    pub authorizing: bool,
    pub catalog_ready: bool,
    pub library: Arc<Library>,
    pub history: Arc<Entries>,
    pub search_note: String,
    pub queue_note: String,
    pub results: Arc<[Item]>,
    pub queue: Arc<[Item]>,
    pub status: String,
    pub playback: Playback,
    pub playback_updated_at: Option<Instant>,
    pub devices: Vec<Device>,
}

#[derive(Clone, Default)]
pub struct SmartShuffle {
    device: String,
    last: String,
    skip: u8,
    recent: std::collections::VecDeque<String>,
}

impl SmartShuffle {
    fn remember(&mut self, uri: &str) {
        self.recent.push_back(uri.to_owned());
        if self.recent.len() > 40 {
            self.recent.pop_front();
        }
    }

    fn due(&mut self, uri: &str) -> bool {
        if self.last == uri {
            return false;
        }
        self.last = uri.to_owned();
        self.remember(uri);
        if self.skip > 0 {
            self.skip -= 1;
            return false;
        }
        true
    }

    fn choose(&self, item: &Item, queue: &[Item], mut tracks: Vec<Item>) -> Option<String> {
        tracks.retain(|t| {
            t.name != item.name
                && !self.recent.contains(&t.uri)
                && !queue.iter().any(|q| q.uri == t.uri)
        });
        tracks.shuffle(&mut rand::thread_rng());
        tracks.pop().map(|t| t.uri)
    }

    fn extend_queue(
        &mut self,
        item: &Item,
        queue: &[Item],
        catalog: Option<&mut SpotifyApi>,
        mut player: Option<&mut SpotifyApi>,
        soloist: Option<std::net::SocketAddr>,
        cancelled: &AtomicBool,
    ) -> Result<bool, String> {
        let Some(artist) = item.artists.first().filter(|a| !a.name.trim().is_empty()) else {
            return Ok(false);
        };
        if !self.due(&item.uri) {
            return Ok(false);
        }
        let search = catalog
            .or(player.as_deref_mut())
            .ok_or("Autoriza o catálogo em Ligações para pesquisar por nome.")?;
        let query = format!("artist:\"{}\"", artist.name.replace('"', ""));
        let tracks = search.search_tracks(&query).map_err(|e| e.to_string())?;
        let Some(uri) = self.choose(item, queue, tracks) else {
            return Ok(false);
        };
        if cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        if let Some(addr) = soloist {
            crate::soloist::enqueue(addr, &uri)?;
        } else {
            player
                .ok_or("Nenhum dispositivo ativo")?
                .enqueue(&self.device, &uri)
                .map_err(|e| e.to_string())?;
        }
        self.remember(&uri);
        self.skip = 2;
        Ok(true)
    }
}

fn read_queue(
    soloist: Option<std::net::SocketAddr>,
    api: Option<&mut SpotifyApi>,
) -> Result<Vec<Item>, String> {
    if let Some(address) = soloist {
        crate::soloist::queue(address)
    } else {
        api.ok_or("Liga um dispositivo para veres a fila.")?
            .queue()
            .map_err(|error| error.to_string())
    }
}

impl Snapshot {
    fn show_volume(&mut self, volume: Option<u8>) {
        if let Some(device) = self.playback.device.as_mut() {
            device.volume_percent = volume;
        }
    }

    /// Moment when the repeated track ends, estimated from the last update.
    fn repeated_track_end(&self) -> Option<Instant> {
        let uri = self.repeat_one.as_deref()?;
        let item = self.playback.item.as_ref().filter(|item| item.uri == uri)?;
        if !self.fresh || !self.playback.is_playing || !self.playback.can_seek() {
            return None;
        }
        let left = item.duration_ms.saturating_sub(self.playback.progress_ms?);
        Some(self.playback_updated_at? + Duration::from_millis(left))
    }

    fn repeat_wakeup(&self) -> Option<Instant> {
        let restart = self.repeated_track_end()?.checked_sub(REPEAT_MARGIN)?;
        // Confirm the position shortly before restarting, in case it was
        // changed from another device since the last update.
        let check = restart.checked_sub(Duration::from_secs(5))?;
        Some(
            if self.playback_updated_at? + Duration::from_secs(1) < check {
                check
            } else {
                restart
            },
        )
    }

    fn restart_repeated_track(&mut self) -> Option<Command> {
        let restart = self.repeated_track_end()?.checked_sub(REPEAT_MARGIN)?;
        if Instant::now() < restart {
            return None;
        }
        let command = Command::Seek {
            uri: self.repeat_one.clone()?,
            device_id: self.playback.device.as_ref()?.id.clone()?,
            position_ms: 0,
        };
        self.playback.progress_ms = Some(0);
        self.playback_updated_at = Some(Instant::now());
        Some(command)
    }

    /// Stores confirmed playback. If the repeated track ended before it could
    /// be restarted, returns the command that plays it again.
    fn update_playback(&mut self, playback: Playback) -> Option<Command> {
        let ended = self
            .repeated_track_end()
            .is_some_and(|end| Instant::now() >= end);
        self.playback = playback;
        self.playback_updated_at = Some(Instant::now());
        let changed = match (&self.repeat_one, &self.playback.item) {
            (Some(uri), Some(item)) => *uri != item.uri,
            _ => false,
        };
        if !changed {
            return None;
        }
        if ended {
            self.repeat_one.clone().map(Command::PlayTrack)
        } else {
            self.repeat_one = None;
            None
        }
    }

    fn sync_smart(&mut self) {
        if self.playback.shuffle_state != Some(true)
            || !self.playback.can_shuffle()
            || self.smart.as_ref().is_some_and(|s| {
                self.playback.device.as_ref().and_then(|d| d.id.as_ref()) != Some(&s.device)
            })
        {
            self.smart = None;
        }
    }
}

struct DemoQueue {
    order: [usize; DEMO_TRACKS.len()],
    cursor: usize,
}

impl DemoQueue {
    fn new(current: usize, shuffled: bool) -> Self {
        let mut order = std::array::from_fn(|index| (current + index) % DEMO_TRACKS.len());
        if shuffled {
            order[1..].shuffle(&mut rand::thread_rng());
        }
        Self { order, cursor: 0 }
    }

    fn smart(current: usize) -> Self {
        let mut queue = Self::new(current, true);
        // Keep a second song by the same artist, with other artists in between.
        for i in 1..queue.order.len() {
            if let Some(j) = (i..queue.order.len()).find(|&j| {
                !queue.order[i.saturating_sub(2)..i]
                    .iter()
                    .any(|&k| DEMO_TRACKS[k].1 == DEMO_TRACKS[queue.order[j]].1)
            }) {
                queue.order.swap(i, j);
            }
        }
        queue
    }

    fn current(&self) -> usize {
        self.order[self.cursor]
    }

    fn step(&mut self, next: bool) {
        let len = self.order.len();
        self.cursor = (self.cursor + if next { 1 } else { len - 1 }) % len;
    }

    fn select(&mut self, index: usize) {
        if let Some(cursor) = self.order.iter().position(|track| *track == index) {
            self.cursor = cursor;
        }
    }

    fn upcoming(&self) -> impl Iterator<Item = Item> + '_ {
        (1..self.order.len())
            .map(|offset| model::demo_track(self.order[(self.cursor + offset) % self.order.len()]))
    }
}

fn load_library(
    api: &mut SpotifyApi,
    client: &reqwest::blocking::Client,
    library: &mut Library,
    offset: usize,
) {
    let (mut playlists, more) = match api.playlists(offset) {
        Ok(page) => page,
        Err(error) => {
            library.note = error.to_string();
            return;
        }
    };
    for playlist in playlists.iter_mut().take(4) {
        let image = playlist
            .images
            .iter()
            .flatten()
            .min_by_key(|image| image.width.unwrap_or(300).abs_diff(200));
        playlist.cover = image
            .and_then(|image| SpotifyApi::cover(client, &image.url))
            .map(Arc::new);
    }
    library.note = if playlists.is_empty() {
        "Sem playlists nesta página.".into()
    } else {
        String::new()
    };
    library.playlists = playlists.into();
    library.playlist_offset = offset;
    library.more_playlists = more;
    if offset == 0 {
        if let Ok((tracks, _)) = api.library_tracks(library::SAVED, 0) {
            library.saved_preview = tracks.into_iter().take(5).collect();
        }
    }
}

pub fn run(
    receiver: Receiver<Command>,
    cancelled: Arc<AtomicBool>,
    history_path: Option<PathBuf>,
    mut emit: impl FnMut(Snapshot),
) {
    let mut history = History::load(history_path);
    let mut state = Snapshot {
        history: history.entries.clone(),
        ..Default::default()
    };
    let client = match api::http_client() {
        Ok(client) => client,
        Err(_) => {
            state.status = "Não foi possível iniciar a ligação segura ao Spotify.".into();
            emit(state);
            return;
        }
    };
    let mut soloist = None;
    let mut activate_when_paired = false;
    let mut managed_soloist = None;
    let mut api: Option<SpotifyApi> = None;
    let mut catalog: Option<SpotifyApi> = None;
    let mut library_api = None;
    if !state.history.tracks.is_empty() || !state.history.playlists.is_empty() {
        emit(state.clone());
    }
    let mut demo_queue = DemoQueue::new(0, false);
    let mut next_poll = Instant::now() + Duration::from_secs(60);
    let mut suspended = false;
    let mut failures = 0u32;
    let mut demo_updated_at = Instant::now();
    let mut deferred = None;
    loop {
        let polling = (soloist.is_some() || (api.is_some() && !state.soloist)) && !suspended;
        let demo_remaining = state
            .playback
            .item
            .as_ref()
            .filter(|_| state.demo && state.playback.is_playing)
            .map(|item| {
                Duration::from_millis(
                    item.duration_ms
                        .saturating_sub(state.playback.progress_ms.unwrap_or(0)),
                )
                .saturating_sub(demo_updated_at.elapsed())
            });
        let wait = if let Some(remaining) = demo_remaining {
            remaining
        } else if polling {
            state
                .repeat_wakeup()
                .map_or(next_poll, |at| at.min(next_poll))
                .saturating_duration_since(Instant::now())
        } else {
            Duration::from_secs(3600)
        };
        let received = deferred
            .take()
            .map_or_else(|| receiver.recv_timeout(wait), Ok);
        let mut command = match received {
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(command) => command,
            Err(RecvTimeoutError::Timeout) if polling || demo_remaining.is_some() => Command::Poll,
            Err(RecvTimeoutError::Timeout) => continue,
        };
        // While the slider moves, only its latest position matters.
        while deferred.is_none() && matches!(command, Command::SetVolume(_)) {
            match receiver.try_recv() {
                Ok(next @ Command::SetVolume(_)) => command = next,
                Ok(next) => deferred = Some(next),
                Err(_) => break,
            }
        }
        if matches!(command, Command::ClearHistory) {
            history.clear();
            state.history = history.entries.clone();
            emit(state.clone());
            continue;
        }
        if polling && matches!(command, Command::Poll) {
            if let Some(restart) = state.restart_repeated_track() {
                command = restart;
            }
        }
        let mut launch_note = None;
        if let Command::StartSoloist {
            address,
            executable,
            key,
            remember,
            activate,
        } = command
        {
            state.busy = true;
            state.status = "A iniciar o Soloist…".into();
            emit(state.clone());
            let result = crate::soloist::endpoint(&address).and_then(|address| {
                crate::soloist_launcher::start(address, &executable, &key, remember, &cancelled)
            });
            match result {
                Ok((child, warning)) => {
                    if let Some(child) = child {
                        managed_soloist = Some(child);
                    }
                    launch_note = warning;
                    command = Command::Soloist { address, activate };
                }
                Err(error) => {
                    state.busy = false;
                    state.status = error;
                    emit(state.clone());
                    continue;
                }
            }
        }
        if matches!(command, Command::ForgetSoloistKey) {
            state.busy = false;
            state.status = match crate::soloist_launcher::forget_key() {
                Ok(()) => "A chave guardada do Soloist foi removida.".into(),
                Err(_) => "Não foi possível remover a chave guardada.".into(),
            };
            emit(state.clone());
            continue;
        }
        if matches!(command, Command::ForgetAuthorization) {
            let catalog_deleted = auth::forget_session("").is_ok();
            let web_deleted = auth::forget_session(auth::SCOPES).is_ok();
            let library_deleted = auth::forget_session(auth::LIBRARY_SCOPES).is_ok();
            library_api = None;
            catalog = None;
            if api.take().is_some() && !state.soloist {
                state.connected = false;
                state.fresh = false;
                state.playback = Playback::default();
                state.queue = Arc::default();
                state.queue_note.clear();
                state.devices.clear();
            }
            if !state.demo {
                state.library = Arc::default();
                state.results = Arc::default();
                state.search_note.clear();
            }
            if !state.demo {
                state.smart = None;
            }
            state.catalog_ready = false;
            state.busy = false;
            state.status = if catalog_deleted && web_deleted && library_deleted {
                "A autorização guardada foi removida deste PC."
            } else {
                "Não foi possível remover toda a autorização do cofre do sistema."
            }
            .into();
            emit(state.clone());
            continue;
        }
        if state.demo {
            if state.playback.is_playing {
                let duration = state
                    .playback
                    .item
                    .as_ref()
                    .map(|item| item.duration_ms)
                    .unwrap_or(0);
                state.playback.progress_ms = Some(
                    state
                        .playback
                        .progress_ms
                        .unwrap_or(0)
                        .saturating_add(demo_updated_at.elapsed().as_millis() as u64)
                        .min(duration),
                );
            }
            demo_updated_at = Instant::now();
            state.playback_updated_at = Some(demo_updated_at);
            if state.playback.is_playing
                && state
                    .playback
                    .item
                    .as_ref()
                    .is_some_and(|item| state.playback.progress_ms == Some(item.duration_ms))
            {
                match state.playback.repeat_state {
                    Repeat::Track => {}
                    Repeat::Off if demo_queue.cursor + 1 == demo_queue.order.len() => {
                        state.playback.is_playing = false;
                    }
                    _ => demo_queue.step(true),
                }
                state.playback.item = Some(model::demo_track(demo_queue.current()));
                state.playback.progress_ms = Some(0);
                state.queue = demo_queue.upcoming().collect();
            }
        }
        match &command {
            Command::RestoreAuthorization(id) => {
                library_api = SpotifyApi::restore(client.clone(), id, auth::LIBRARY_SCOPES);
                Arc::make_mut(&mut state.library).ready = library_api.is_some();
                catalog = SpotifyApi::restore(client.clone(), id, "")
                    .or_else(|| SpotifyApi::restore(client.clone(), id, auth::SCOPES));
                state.catalog_ready = catalog.is_some() || library_api.is_some();
                if state.catalog_ready {
                    state.status = "Autorização da pesquisa recuperada.".into();
                    emit(state.clone());
                }
                continue;
            }
            Command::AuthorizeLibrary(id) => {
                state.busy = true;
                state.authorizing = true;
                state.status = "Autoriza a biblioteca no navegador.".into();
                emit(state.clone());
                match auth::login(&client, id.trim(), &cancelled, auth::LIBRARY_SCOPES) {
                    Ok(session) if !cancelled.load(Ordering::Relaxed) => {
                        let mut library =
                            SpotifyApi::new(client.clone(), id.trim().into(), session);
                        let remembered = library.remember().is_ok();
                        state.authorizing = false;
                        state.status = "A carregar a biblioteca…".into();
                        emit(state.clone());
                        state.status = if remembered {
                            "Biblioteca autorizada."
                        } else {
                            "Biblioteca autorizada. Não foi possível guardá-la no cofre do sistema."
                        }
                        .into();
                        let mut data = Library {
                            ready: true,
                            ..Library::default()
                        };
                        load_library(&mut library, &client, &mut data, 0);
                        library_api = Some(library);
                        state.library = Arc::new(data);
                        if state.demo {
                            state.demo = false;
                            state.fresh = false;
                            state.playback = Playback::default();
                            state.devices.clear();
                            state.results = Arc::default();
                            state.queue = Arc::default();
                            state.search_note.clear();
                            state.queue_note.clear();
                        }
                    }
                    Ok(_) => state.status = "Autorização cancelada.".into(),
                    Err(error) => state.status = error.to_string(),
                }
                state.catalog_ready = catalog.is_some() || api.is_some() || library_api.is_some();
                state.authorizing = false;
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::LoadLibrary(offset) => {
                if let Some(library_api) = library_api.as_mut().filter(|_| !state.demo) {
                    state.busy = true;
                    emit(state.clone());
                    load_library(
                        library_api,
                        &client,
                        Arc::make_mut(&mut state.library),
                        *offset,
                    );
                }
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::OpenCollection(id, offset) => {
                let result = if state.demo {
                    Ok((library::demo_tracks(id), false))
                } else if let Some(api) = library_api.as_mut() {
                    api.library_tracks(id, *offset).map_err(|error| {
                        if matches!(error, ApiError::Forbidden) && id != library::SAVED {
                            "O Spotify não dá acesso às faixas desta playlist. Podes abri-la no Spotify.".into()
                        } else { error.to_string() }
                    })
                } else {
                    Err("Autoriza a biblioteca em Ligações.".into())
                };
                let library = Arc::make_mut(&mut state.library);
                match result {
                    Ok((tracks, more)) => {
                        library.selection.clone_from(id);
                        library.track_offset = *offset;
                        library.track_note = if tracks.is_empty() {
                            "Sem faixas disponíveis nesta página.".into()
                        } else {
                            String::new()
                        };
                        library.tracks = tracks.into();
                        library.more_tracks = more;
                    }
                    Err(error) => {
                        if library.selection != *id {
                            library.selection.clone_from(id);
                            library.tracks = Arc::default();
                            library.track_offset = 0;
                            library.more_tracks = false;
                        }
                        library.track_note = error;
                    }
                }
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::Catalog(id) => {
                state.busy = true;
                state.authorizing = true;
                state.status = "Autoriza o catálogo no navegador.".into();
                emit(state.clone());
                match auth::login(&client, id.trim(), &cancelled, "") {
                    Ok(session) if !cancelled.load(Ordering::Relaxed) => {
                        let mut search = SpotifyApi::new(client.clone(), id.trim().into(), session);
                        state.status = if search.remember().is_ok() {
                            "Catálogo autorizado. Já podes pesquisar faixas."
                        } else {
                            "Catálogo autorizado. Não foi possível guardá-lo no cofre do sistema."
                        }
                        .into();
                        catalog = Some(search);
                        state.search_note.clear();
                    }
                    Ok(_) => state.status = "Autorização cancelada.".into(),
                    Err(error) => state.status = error.to_string(),
                }
                state.catalog_ready = catalog.is_some() || api.is_some() || library_api.is_some();
                state.authorizing = false;
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::Search(query) => {
                let query = query.trim();
                let result = if query.is_empty() || query.chars().count() > 160 {
                    Err("Escreve um nome ou artista com até 160 caracteres.".into())
                } else if state.demo {
                    let query = query.to_lowercase();
                    Ok((0..DEMO_TRACKS.len())
                        .map(model::demo_track)
                        .filter(|item| {
                            item.name.to_lowercase().contains(&query)
                                || item.artist_line().to_lowercase().contains(&query)
                        })
                        .collect::<Vec<_>>())
                } else if let Some(search_api) =
                    catalog.as_mut().or(api.as_mut()).or(library_api.as_mut())
                {
                    match search_api.search_tracks(query) {
                        Ok(items) => Ok(items),
                        Err(error) => {
                            if matches!(
                                error,
                                ApiError::Unauthorized | ApiError::Auth(auth::AuthError::Expired)
                            ) && catalog.is_some()
                            {
                                catalog = None;
                                state.catalog_ready = api.is_some() || library_api.is_some();
                            }
                            Err(error.to_string())
                        }
                    }
                } else {
                    Err("Autoriza o catálogo em Ligações para pesquisar por nome.".into())
                };
                state.results = Arc::default();
                state.search_note = match result {
                    Ok(items) => {
                        let count = items.len();
                        state.results = items.into();
                        match count {
                            0 => "Não foram encontradas faixas.".into(),
                            1 => "1 faixa encontrada".into(),
                            _ => format!("{count} faixas encontradas"),
                        }
                    }
                    Err(error) => error,
                };
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::Next | Command::Previous => state.repeat_one = None,
            Command::PlayTrack(input) if model::track_uri(input) != state.repeat_one => {
                state.repeat_one = None;
            }
            Command::CycleRepeat
                if state.repeat_one.is_some()
                    || (state.fresh && !state.demo && state.playback.needs_local_repeat()) =>
            {
                state.repeat_one = if state.repeat_one.is_some() {
                    None
                } else {
                    state.playback.item.as_ref().map(|item| item.uri.clone())
                };
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::SmartShuffle => {
                if state.fresh
                    && state.playback.shuffle_state == Some(true)
                    && state.playback.can_shuffle()
                    && (state.demo || state.catalog_ready)
                {
                    if let Some(device) = state.playback.device.as_ref().and_then(|d| d.id.clone())
                    {
                        state.smart = Some(SmartShuffle {
                            device,
                            ..Default::default()
                        });
                        if state.demo {
                            demo_queue = DemoQueue::smart(demo_queue.current());
                            state.queue = demo_queue.upcoming().collect();
                        }
                    }
                }
                state.busy = false;
                emit(state.clone());
                continue;
            }
            Command::LoadQueue => {
                let mut result = if state.demo {
                    Ok(demo_queue.upcoming().collect())
                } else {
                    read_queue(
                        soloist,
                        api.as_mut().filter(|_| state.connected && !state.soloist),
                    )
                };
                if let (Ok(items), Some(smart), Some(item)) = (
                    &result,
                    state.smart.as_mut().filter(|_| !state.demo && state.fresh),
                    state.playback.item.as_ref(),
                ) {
                    match smart.extend_queue(
                        item,
                        items,
                        catalog.as_mut().or(library_api.as_mut()),
                        api.as_mut(),
                        soloist,
                        &cancelled,
                    ) {
                        Ok(true) => result = read_queue(soloist, api.as_mut()),
                        Ok(false) => {}
                        Err(error) => {
                            state.status = error;
                            state.smart = None;
                        }
                    }
                }
                state.queue = Arc::default();
                state.queue_note = match result {
                    Ok(items) if items.is_empty() => "A fila está vazia.".into(),
                    Ok(items) => {
                        state.queue = items.into();
                        String::new()
                    }
                    Err(error) => error,
                };
                state.busy = false;
                emit(state.clone());
                continue;
            }
            _ => {}
        }
        let selected = if let Command::PlayTrack(ref input) = command {
            if state.demo {
                input
                    .strip_prefix("demo:")
                    .and_then(|i| i.parse::<usize>().ok())
                    .filter(|i| *i < DEMO_TRACKS.len())
                    .map(|i| model::demo_track(i).uri)
            } else {
                model::track_uri(input)
            }
        } else {
            None
        };
        if matches!(command, Command::PlayTrack(_)) && selected.is_none() {
            state.status = if state.demo {
                "Escolhe uma das faixas de exemplo.".into()
            } else {
                "Cola um link de faixa do Spotify ou um URI spotify:track:…".into()
            };
            state.busy = false;
            emit(state.clone());
            continue;
        }
        if let Command::Soloist {
            ref address,
            activate,
        } = command
        {
            soloist = None;
            activate_when_paired = activate;
            state = Snapshot {
                soloist: true,
                history: history.entries.clone(),
                catalog_ready: catalog.is_some() || api.is_some() || library_api.is_some(),
                library: if state.demo {
                    Arc::new(Library {
                        ready: library_api.is_some(),
                        ..Library::default()
                    })
                } else {
                    state.library.clone()
                },
                results: if state.demo {
                    Arc::default()
                } else {
                    state.results.clone()
                },
                search_note: if state.demo {
                    String::new()
                } else {
                    state.search_note.clone()
                },
                ..Default::default()
            };
            match crate::soloist::endpoint(address) {
                Ok(addr) => soloist = Some(addr),
                Err(error) => {
                    state.status = error;
                    emit(state.clone());
                    continue;
                }
            }
        }
        let seek = match &command {
            Command::Seek {
                uri,
                device_id,
                position_ms,
            } if state.fresh && state.playback.can_seek() => state
                .playback
                .item
                .as_ref()
                .filter(|item| {
                    &item.uri == uri
                        && state.playback.device.as_ref().and_then(|d| d.id.as_ref())
                            == Some(device_id)
                })
                .map(|item| {
                    (
                        device_id.as_str(),
                        (*position_ms).min(item.duration_ms.saturating_sub(1)),
                    )
                }),
            _ => None,
        };
        let volume_change = match command {
            Command::SetVolume(volume) => Some(volume.min(100)),
            _ => None,
        };
        if let Some(addr) = soloist {
            if matches!(command, Command::Logout | Command::Demo | Command::Login(_)) {
                soloist = None;
                activate_when_paired = false;
            } else {
                let action = match command {
                    Command::Toggle if state.fresh => Some(if state.playback.is_playing {
                        "pause"
                    } else {
                        "play"
                    }),
                    Command::Next if state.fresh => Some("skip_next"),
                    Command::Previous if state.fresh => Some("skip_prev"),
                    Command::Transfer(_) => Some("activate"),
                    _ => None,
                };
                let sent = selected
                    .as_deref()
                    .map(|uri| crate::soloist::play_track(addr, uri))
                    .or_else(|| seek.map(|(_, ms)| crate::soloist::seek(addr, ms)))
                    .or_else(|| action.map(|name| crate::soloist::request(addr, name)))
                    .or_else(|| match command {
                        Command::CycleRepeat if state.fresh => {
                            state.playback.next_repeat().map(|next| {
                                crate::soloist::set_repeat(addr, state.playback.repeat_state, next)
                            })
                        }
                        Command::SetShuffle(enabled)
                            if state.fresh && state.playback.can_shuffle() =>
                        {
                            Some(crate::soloist::set_shuffle(addr, enabled))
                        }
                        Command::SetVolume(volume)
                            if state.fresh
                                && state
                                    .playback
                                    .device
                                    .as_ref()
                                    .and_then(Device::adjustable_volume)
                                    .is_some() =>
                        {
                            Some(crate::soloist::set_volume(addr, volume))
                        }
                        _ => None,
                    });
                if let Some(result) = sent {
                    match result {
                        Ok(_) if volume_change.is_some() => {
                            state.show_volume(volume_change);
                            if !state.busy {
                                next_poll = Instant::now() + Duration::from_millis(650);
                            }
                        }
                        Ok(_) => {
                            state.status =
                                "Pedido enviado ao Soloist. A atualizar a reprodução…".into();
                            state.busy = true;
                            next_poll = Instant::now() + Duration::from_millis(650);
                        }
                        Err(error) => {
                            state.status = error;
                            state.busy = false;
                        }
                    }
                    suspended = false;
                    emit(state.clone());
                    continue;
                }
                state.busy = false;
                let mut poll_delay = Duration::from_secs(3);
                match crate::soloist::request(addr, "get_state") {
                    Ok(value) => {
                        state.connected = true;
                        state.fresh = true;
                        deferred =
                            deferred.or(state.update_playback(crate::soloist::playback(&value)));
                        if state
                            .playback
                            .device
                            .as_ref()
                            .is_some_and(|device| device.is_active)
                        {
                            history.observe(&state.playback, &state.library);
                            state.history = history.entries.clone();
                        }
                        state.devices = state.playback.device.clone().into_iter().collect();
                        state.status = "Soloist ligado · reprodução local neste computador".into();
                        if std::mem::take(&mut activate_when_paired)
                            && value["is_active"] == false
                            && !cancelled.load(Ordering::Relaxed)
                        {
                            match crate::soloist::request(addr, "activate") {
                                Ok(_) => {
                                    state.status =
                                        "Pedido enviado ao Soloist. A atualizar a reprodução…"
                                            .into();
                                    state.busy = true;
                                    poll_delay = Duration::from_millis(650);
                                }
                                Err(error) => state.status = error,
                            }
                        }
                    }
                    Err(error) => {
                        let waiting_for_pairing = error == crate::soloist::PAIR_REQUIRED;
                        state.status = error;
                        state.fresh = false;
                        state.connected = false;
                        state.playback = Playback::default();
                        state.devices.clear();
                        state.queue = Arc::default();
                        if !waiting_for_pairing {
                            soloist = None;
                            activate_when_paired = false;
                        }
                    }
                }
                state.sync_smart();
                if let Some(note) = launch_note {
                    state.status.push(' ');
                    state.status.push_str(&note);
                }
                next_poll = Instant::now() + poll_delay;
                suspended = false;
                emit(state.clone());
                continue;
            }
        }
        let mut result: Result<(), ApiError> = Ok(());
        let mut refresh_devices = false;
        let mut fetch_playback = false;
        let mut confirm_change = false;
        let mut save_failed = false;
        let update_demo_queue = state.demo
            && !state.queue.is_empty()
            && matches!(
                command,
                Command::Next | Command::Previous | Command::PlayTrack(_) | Command::SetShuffle(_)
            );
        match command {
            Command::Login(id) => {
                let id = id.trim();
                api = SpotifyApi::restore(client.clone(), id, auth::SCOPES);
                state = Snapshot {
                    busy: true,
                    history: history.entries.clone(),
                    authorizing: api.is_none(),
                    catalog_ready: catalog.is_some() || library_api.is_some(),
                    library: if state.demo {
                        Arc::new(Library {
                            ready: library_api.is_some(),
                            ..Library::default()
                        })
                    } else {
                        state.library.clone()
                    },
                    status: if api.is_some() {
                        "A recuperar a autorização guardada."
                    } else {
                        "Autoriza a ligação no navegador. Podes cancelar aqui."
                    }
                    .into(),
                    ..Default::default()
                };
                emit(state.clone());
                if api.is_none() {
                    match auth::login(&client, id, &cancelled, auth::SCOPES) {
                        Ok(session) if !cancelled.load(Ordering::Relaxed) => {
                            let mut playback = SpotifyApi::new(client.clone(), id.into(), session);
                            save_failed = playback.remember().is_err();
                            api = Some(playback);
                        }
                        Ok(_) => state.status = "Início de sessão cancelado.".into(),
                        Err(e) => state.status = e.to_string(),
                    }
                }
                if api.is_some() {
                    state.connected = true;
                    suspended = false;
                    refresh_devices = true;
                    fetch_playback = true;
                }
            }
            Command::Logout => {
                drop(managed_soloist.take());
                let playback = api.take();
                catalog = catalog.or(playback);
                state = Snapshot {
                    status: "Reprodução desligada.".into(),
                    history: history.entries.clone(),
                    library: if state.demo {
                        Arc::new(Library {
                            ready: library_api.is_some(),
                            ..Library::default()
                        })
                    } else {
                        state.library.clone()
                    },
                    ..Default::default()
                };
            }
            Command::Demo => {
                api = None;
                demo_queue = DemoQueue::new(0, false);
                state = Snapshot {
                    demo: true,
                    history: history.entries.clone(),
                    library: Arc::new(library::demo()),
                    fresh: true,
                    catalog_ready: catalog.is_some(),
                    results: (0..DEMO_TRACKS.len())
                        .map(model::demo_track)
                        .collect::<Vec<_>>()
                        .into(),
                    playback: model::demo_playback(0, false),
                    queue: demo_queue.upcoming().collect(),
                    status: "Demonstração · dados fictícios · sem áudio ou pedidos à API".into(),
                    ..Default::default()
                };
                state.devices = vec![state.playback.device.clone().unwrap()];
                demo_updated_at = Instant::now();
            }
            _ if state.demo => match command {
                Command::Seek { .. } => {
                    if let Some((_, ms)) = seek {
                        state.playback.progress_ms = Some(ms);
                    }
                }
                Command::Toggle => state.playback.is_playing = !state.playback.is_playing,
                Command::Next | Command::Previous => {
                    demo_queue.step(matches!(command, Command::Next));
                    state.playback.item = Some(model::demo_track(demo_queue.current()));
                    state.playback.progress_ms = Some(0);
                }
                Command::PlayTrack(_) => {
                    if let Some(index) = selected
                        .as_deref()
                        .and_then(|uri| uri.strip_prefix("demo:"))
                        .and_then(|index| index.parse::<usize>().ok())
                    {
                        demo_queue.select(index);
                        state.playback.item = Some(model::demo_track(index));
                        state.playback.is_playing = true;
                        state.playback.progress_ms = Some(0);
                    }
                }
                Command::CycleRepeat => {
                    if let Some(next) = state.playback.next_repeat() {
                        state.playback.repeat_state = next;
                    }
                }
                Command::SetShuffle(enabled) => {
                    if state.playback.shuffle_state != Some(enabled) {
                        demo_queue = DemoQueue::new(demo_queue.current(), enabled);
                        state.playback.shuffle_state = Some(enabled);
                    }
                }
                _ => {}
            },
            Command::Refresh | Command::Poll if api.is_some() => {
                fetch_playback = true;
                refresh_devices = matches!(command, Command::Refresh);
                suspended = false;
            }
            Command::PlayTrack(_) if api.is_some() && state.connected => {
                if let Some(uri) = selected.as_deref() {
                    result = api.as_mut().unwrap().play_track(uri);
                    confirm_change = true;
                }
            }
            Command::PlayTrack(_) => {
                state.status =
                    "Liga o Soloist ou um dispositivo Spotify para ouvir a faixa.".into();
            }
            Command::Toggle if state.fresh && api.is_some() => {
                let action = if state.playback.is_playing {
                    "pausing"
                } else {
                    "resuming"
                };
                if state.playback.permits(action) {
                    result = api.as_mut().unwrap().play_pause(state.playback.is_playing);
                    confirm_change = true;
                }
            }
            Command::Next | Command::Previous if state.fresh && api.is_some() => {
                let next = matches!(command, Command::Next);
                if state.playback.permits(if next {
                    "skipping_next"
                } else {
                    "skipping_prev"
                }) {
                    result = api.as_mut().unwrap().skip(next);
                    confirm_change = true;
                }
            }
            Command::Seek { .. } => {
                if let (Some(api), Some((device_id, ms))) = (api.as_mut(), seek) {
                    result = api.seek(device_id, ms);
                    confirm_change = true;
                }
            }
            Command::CycleRepeat if state.fresh => {
                if let (Some(api), Some(id), Some(next)) = (
                    api.as_mut(),
                    state.playback.device.as_ref().and_then(|d| d.id.as_deref()),
                    state.playback.next_repeat(),
                ) {
                    result = api.set_repeat(id, next);
                    confirm_change = true;
                }
            }
            Command::SetShuffle(enabled) if state.fresh && state.playback.can_shuffle() => {
                if let (Some(api), Some(device_id)) = (
                    api.as_mut(),
                    state
                        .playback
                        .device
                        .as_ref()
                        .and_then(|device| device.id.as_deref()),
                ) {
                    result = api.set_shuffle(device_id, enabled);
                    confirm_change = true;
                }
            }
            Command::SetVolume(volume) if state.fresh => {
                if let (Some(api), Some(device)) = (api.as_mut(), state.playback.device.as_ref()) {
                    if let Some(id) = device
                        .id
                        .as_deref()
                        .filter(|_| device.adjustable_volume().is_some())
                    {
                        result = api.set_volume(id, volume);
                    }
                }
            }
            Command::Transfer(index) if api.is_some() => {
                if let Some(device) = state.devices.get(index).filter(|d| !d.is_restricted) {
                    if let Some(ref id) = device.id {
                        result = api.as_mut().unwrap().transfer(id);
                        confirm_change = true;
                    }
                }
            }
            _ => {}
        }
        if update_demo_queue {
            state.queue = demo_queue.upcoming().collect();
        }
        if result.is_ok() && fetch_playback {
            if let Some(ref mut api) = api {
                result = api.playback().map(|playback| {
                    deferred = deferred.take().or(state.update_playback(playback));
                    history.observe(&state.playback, &state.library);
                    state.history = history.entries.clone();
                    state.fresh = true;
                    state.status = if state.playback.device.is_some() {
                        "Ligado ao Spotify · áudio no dispositivo selecionado"
                    } else {
                        "Abre o Spotify num dispositivo e inicia uma faixa. Depois, atualiza."
                    }
                    .into();
                });
                if result.is_ok() && refresh_devices {
                    result = api.devices().map(|devices| state.devices = devices);
                }
            }
        }
        let succeeded = result.is_ok();
        if succeeded && volume_change.is_some() {
            state.show_volume(volume_change);
            if !state.busy {
                next_poll = next_poll.min(Instant::now() + Duration::from_secs(2));
            }
            emit(state.clone());
            continue;
        }
        if let Err(error) = result {
            state.status = error.to_string();
            state.fresh = false;
            failures = failures.saturating_add(1);
            match error {
                ApiError::Unauthorized | ApiError::Auth(auth::AuthError::Expired) => {
                    api = None;
                    state.connected = false;
                    state.playback = Playback::default();
                    state.devices.clear();
                }
                ApiError::Forbidden | ApiError::QuotaExceeded => suspended = true,
                _ => {}
            }
        } else {
            failures = 0;
        }
        state.sync_smart();
        if save_failed {
            state
                .status
                .push_str(" Não foi possível guardar a autorização no cofre do sistema.");
        }
        state.busy = succeeded && confirm_change;
        state.authorizing = false;
        state.catalog_ready = catalog.is_some() || api.is_some() || library_api.is_some();
        if state.busy {
            state.status = "Pedido enviado. A confirmar o estado no Spotify…".into();
        }
        let interval = if failures > 0 {
            (60u64.saturating_mul(1 << failures.min(3))).min(300)
        } else if state.playback.is_playing {
            20
        } else {
            60
        };
        let delay = Duration::from_secs(if state.busy { 1 } else { interval })
            .max(api.as_ref().map(SpotifyApi::cooldown).unwrap_or_default());
        next_poll = Instant::now() + delay;
        emit(state.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use tungstenite::Message;

    fn run(receiver: Receiver<Command>, cancelled: Arc<AtomicBool>, emit: impl FnMut(Snapshot)) {
        super::run(receiver, cancelled, None, emit);
    }

    #[test]
    fn persists_confirmed_listening_history_and_clears_it_without_readding_current_track() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let first = "spotify:track:aaaaaaaaaaaaaaaaaaaaaa";
        let second = "spotify:track:bbbbbbbbbbbbbbbbbbbbbb";
        let playlist = "cccccccccccccccccccccc";
        let server = std::thread::spawn(move || {
            for (status, uri) in [
                ("paused", second),
                ("playing", first),
                ("playing", second),
                ("playing", first),
                ("playing", first),
            ] {
                let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
                let request = socket.read().unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(request.to_text().unwrap()).unwrap()["command"],
                    "get_state",
                );
                let reply = json!({
                    "type": "playback_state",
                    "is_active": true,
                    "status": status,
                    "item": { "uri": uri, "decorations": { "visual_identity": { "cover": [
                        { "size": "large", "url": "https://i.scdn.co/image/large" }
                    ] } } },
                    "context": { "uri": format!("spotify:playlist:{playlist}"), "name": "Viagem" }
                });
                socket
                    .send(Message::Text(reply.to_string().into()))
                    .unwrap();
            }
        });
        let path =
            std::env::temp_dir().join(format!("spotifyrs-history-{}.json", rand::random::<u64>()));
        let worker_path = path.clone();
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            super::run(
                rx,
                Arc::new(AtomicBool::new(false)),
                Some(worker_path),
                |state| {
                    events.send(state).unwrap();
                },
            );
        });
        let snapshot = || updates.recv_timeout(Duration::from_secs(5)).unwrap();
        tx.send(Command::Soloist {
            address,
            activate: false,
        })
        .unwrap();
        assert!(snapshot().history.tracks.is_empty());
        for uri in [first, second, first] {
            tx.send(Command::Refresh).unwrap();
            assert_eq!(snapshot().history.tracks[0].uri, uri);
        }
        let persisted = History::load(Some(path.clone())).entries;
        assert_eq!(
            persisted
                .tracks
                .iter()
                .map(|track| track.uri.as_str())
                .collect::<Vec<_>>(),
            [first, second]
        );
        assert_eq!(persisted.playlists.len(), 1);
        assert_eq!(
            persisted.tracks[0].artwork_url(),
            "https://i.scdn.co/image/large"
        );
        assert_eq!(persisted.playlists[0].id, playlist);
        assert_eq!(persisted.playlists[0].name.as_deref(), Some("Viagem"));

        tx.send(Command::ClearHistory).unwrap();
        assert!(snapshot().history.tracks.is_empty());
        tx.send(Command::Refresh).unwrap();
        assert!(snapshot().history.playlists.is_empty());
        tx.send(Command::Demo).unwrap();
        assert!(snapshot().demo);
        tx.send(Command::Toggle).unwrap();
        assert!(snapshot().history.tracks.is_empty());
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
        let persisted = History::load(Some(path.clone())).entries;
        assert!(persisted.tracks.is_empty() && persisted.playlists.is_empty());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn soloist_shuffle_and_repeat_follow_confirmed_playback_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            let exchange = |expected: Value, reply: Value| {
                let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
                let request = socket.read().unwrap();
                assert_eq!(
                    serde_json::from_str::<Value>(request.to_text().unwrap()).unwrap(),
                    expected
                );
                socket
                    .send(Message::Text(reply.to_string().into()))
                    .unwrap();
            };
            let report_state = |enabled: bool, repeat: &str| {
                exchange(
                    json!({"type":"command", "command":"get_state"}),
                    json!({"type":"playback_state", "is_active":true, "options":{"shuffle":enabled,"repeat":repeat}}),
                );
            };
            report_state(false, "off");
            for enabled in [true, false] {
                exchange(
                    json!({"type":"command", "command":"set_shuffle", "enabled":enabled}),
                    json!({"type":"command_result", "command":"set_shuffle"}),
                );
                report_state(enabled, "off");
            }
            for (name, enabled, mode) in [
                ("set_repeat_context", true, Some("context")),
                ("set_repeat_context", false, None),
                ("set_repeat_track", true, Some("track")),
                ("set_repeat_track", false, Some("off")),
            ] {
                exchange(
                    json!({"type":"command","command":name,"enabled":enabled}),
                    json!({"type":"command_result","command":name}),
                );
                if let Some(mode) = mode {
                    report_state(false, mode);
                }
            }
        });
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                events.send(state).unwrap();
            });
        });
        let snapshot = || updates.recv_timeout(Duration::from_secs(5)).unwrap();
        tx.send(Command::Soloist {
            address,
            activate: false,
        })
        .unwrap();
        let initial = snapshot();
        assert!(initial.fresh && initial.playback.can_shuffle());
        assert_eq!(initial.playback.shuffle_state, Some(false));
        for enabled in [true, false] {
            tx.send(Command::SetShuffle(enabled)).unwrap();
            assert!(snapshot().busy);
            let confirmed = snapshot();
            assert!(!confirmed.busy);
            assert_eq!(confirmed.playback.shuffle_state, Some(enabled));
        }
        for mode in [Repeat::Context, Repeat::Track, Repeat::Off] {
            tx.send(Command::CycleRepeat).unwrap();
            assert!(snapshot().busy);
            assert_eq!(snapshot().playback.repeat_state, mode);
        }
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn startup_activates_soloist_once_after_pairing() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = std::thread::spawn(move || {
            // The launcher first checks whether the WebSocket port is already open.
            drop(listener.accept().unwrap().0);
            let inactive = json!({"type": "playback_state", "is_active": false});
            let replies = [
                (
                    "get_auth_state",
                    json!({"type": "auth_state", "logged_in": false}),
                ),
                (
                    "get_state",
                    json!({"type": "auth_state", "logged_in": false}),
                ),
                ("get_state", inactive.clone()),
                (
                    "activate",
                    json!({"type": "command_result", "command": "activate"}),
                ),
                (
                    "get_state",
                    json!({"type": "playback_state", "is_active": true}),
                ),
                ("get_state", inactive),
            ];
            for (command, reply) in replies {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut socket = tungstenite::accept(stream).unwrap();
                let request = socket.read().unwrap();
                let request: Value = serde_json::from_str(request.to_text().unwrap()).unwrap();
                assert_eq!(request, json!({"type": "command", "command": command}));
                socket
                    .send(Message::Text(reply.to_string().into()))
                    .unwrap();
            }
        });
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                events.send(state).unwrap();
            });
        });
        let snapshot = || updates.recv_timeout(Duration::from_secs(5)).unwrap();

        tx.send(Command::StartSoloist {
            address,
            executable: String::new(),
            key: String::new(),
            remember: false,
            activate: true,
        })
        .unwrap();
        assert!(snapshot().busy);
        assert_eq!(
            snapshot().status,
            format!(
                "{} {}",
                crate::soloist::PAIR_REQUIRED,
                crate::soloist_launcher::REUSED
            )
        );
        tx.send(Command::Refresh).unwrap();
        assert!(snapshot().busy);
        assert!(snapshot().playback.device.unwrap().is_active);
        tx.send(Command::Refresh).unwrap();
        let inactive = snapshot();
        assert!(!inactive.busy);
        assert_eq!(
            inactive.status,
            "Soloist ligado · reprodução local neste computador"
        );
        assert!(!inactive.playback.device.unwrap().is_active);

        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn demo_seek_checks_the_target_and_advances_into_the_queue() {
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                events.send(state).unwrap()
            })
        });
        let snapshot = || updates.recv_timeout(Duration::from_secs(3)).unwrap();
        tx.send(Command::Demo).unwrap();
        let initial = snapshot();
        let current = initial.playback.item.unwrap();
        for (uri, device_id, expected) in [
            ("demo:1", "demo", 72000),
            ("demo:0", "other", 72000),
            ("demo:0", "demo", 40000),
        ] {
            tx.send(Command::Seek {
                uri: uri.into(),
                device_id: device_id.into(),
                position_ms: 40000,
            })
            .unwrap();
            assert_eq!(snapshot().playback.progress_ms, Some(expected));
        }
        tx.send(Command::Seek {
            uri: current.uri,
            device_id: "demo".into(),
            position_ms: u64::MAX,
        })
        .unwrap();
        assert_eq!(
            snapshot().playback.progress_ms,
            Some(current.duration_ms - 1)
        );
        tx.send(Command::Toggle).unwrap();
        assert!(snapshot().playback.is_playing);
        let next = snapshot();
        assert_eq!(next.playback.item.unwrap().uri, initial.queue[0].uri);
        assert_eq!(next.queue[0].uri, initial.queue[1].uri);
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn smart_shuffle_filters_duplicates_and_spaces_suggestions() {
        let mut smart = SmartShuffle::default();
        assert!(smart.due("demo:0"));
        assert!(!smart.due("demo:0"));
        smart.remember("demo:1");
        smart.skip = 2;
        assert!(!smart.due("demo:1"));
        assert!(!smart.due("demo:1"));
        assert!(!smart.due("demo:2"));
        assert!(smart.due("demo:3"));
        let tracks = (0..6).map(model::demo_track).collect();
        assert_eq!(
            smart
                .choose(&model::demo_track(3), &[model::demo_track(4)], tracks)
                .as_deref(),
            Some("demo:5")
        );
    }

    #[test]
    fn demo_repeat_at_end_of_queue() {
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                events.send(state).unwrap();
            });
        });
        let snapshot = || updates.recv_timeout(Duration::from_secs(3)).unwrap();
        tx.send(Command::Demo).unwrap();
        let last = snapshot().queue.last().unwrap().uri.clone();
        for mode in [Repeat::Context, Repeat::Track, Repeat::Off] {
            tx.send(Command::CycleRepeat).unwrap();
            assert_eq!(snapshot().playback.repeat_state, mode);
            tx.send(Command::PlayTrack(last.clone())).unwrap();
            assert!(snapshot().playback.is_playing);
            tx.send(Command::Seek {
                uri: last.clone(),
                device_id: "demo".into(),
                position_ms: u64::MAX,
            })
            .unwrap();
            snapshot();
            let after = snapshot().playback;
            let expected = if mode == Repeat::Context {
                "demo:0"
            } else {
                &last
            };
            assert_eq!(after.item.unwrap().uri, expected);
            assert_eq!(after.is_playing, mode != Repeat::Off);
        }
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn sliding_the_volume_sends_the_latest_value_and_keeps_controls_available() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (requests, received) = mpsc::channel();
        let server = std::thread::spawn(move || {
            while let Ok((stream, _)) = listener.accept() {
                let mut socket = tungstenite::accept(stream).unwrap();
                let request: Value =
                    serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
                let command = request["command"].clone();
                let reply = if command == "get_state" {
                    json!({"type":"playback_state", "is_active":true, "volume":20})
                } else {
                    // Slow enough for the next positions to queue up.
                    std::thread::sleep(Duration::from_millis(200));
                    json!({"type":"command_result", "command":command})
                };
                let last = request["volume"] == 60;
                requests.send(request).unwrap();
                socket
                    .send(Message::Text(reply.to_string().into()))
                    .unwrap();
                if last {
                    break;
                }
            }
        });
        let (tx, rx) = mpsc::sync_channel(8);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                let _ = events.send(state);
            })
        });
        tx.send(Command::Soloist {
            address,
            activate: false,
        })
        .unwrap();
        let connected = updates.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(connected.playback.device.unwrap().volume_percent, Some(20));
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        tx.send(Command::SetVolume(30)).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        for volume in [40, 50, 60] {
            tx.send(Command::SetVolume(volume)).unwrap();
        }
        for volume in [30, 60] {
            assert_eq!(
                received.recv_timeout(Duration::from_secs(5)).unwrap()["volume"],
                volume
            );
            let state = updates.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(!state.busy);
            assert_eq!(state.playback.device.unwrap().volume_percent, Some(volume));
        }
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn repeats_a_single_track_when_soloist_ignores_repeat() {
        const URI: &str = "spotify:track:0123456789abcdefghijkl";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let (requests, received) = mpsc::channel();
        let server = std::thread::spawn(move || {
            // The track is three seconds long and one second in.
            let mut started = Instant::now() - Duration::from_secs(1);
            loop {
                let mut socket = tungstenite::accept(listener.accept().unwrap().0).unwrap();
                let request: Value =
                    serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
                let command = request["command"].clone();
                let reply = if command == "get_state" {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as u64;
                    json!({
                        "type":"playback_state", "status":"playing", "is_active":true,
                        "options":{"shuffle":false,"repeat":"off"},
                        "item":{"uri":URI,"decorations":{"playback":{"duration_ms":3000}}},
                        "position":{"position_ms":started.elapsed().as_millis() as u64,"timestamp_ms":now,"speed":1},
                        "available_actions":{"pause":{},"seek":{},"skip_next":{},"skip_prev":{}}
                    })
                } else {
                    started = Instant::now();
                    json!({"type":"command_result", "command":command})
                };
                socket
                    .send(Message::Text(reply.to_string().into()))
                    .unwrap();
                if command != "get_state" {
                    let _ = requests.send(request);
                    return;
                }
            }
        });
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                let _ = events.send(state);
            })
        });
        let snapshot = || updates.recv_timeout(Duration::from_secs(5)).unwrap();
        tx.send(Command::Soloist {
            address,
            activate: false,
        })
        .unwrap();
        assert!(snapshot().playback.needs_local_repeat());
        for expected in [Some(URI), None, Some(URI)] {
            tx.send(Command::CycleRepeat).unwrap();
            assert_eq!(snapshot().repeat_one.as_deref(), expected);
        }
        let request = received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(
            request,
            json!({"type":"command","command":"seek","position_ms":0})
        );
        assert_eq!(snapshot().repeat_one.as_deref(), Some(URI));
        tx.send(Command::Stop).unwrap();
        worker.join().unwrap();
        server.join().unwrap();
    }

    #[test]
    fn a_repeated_track_plays_again_only_if_it_ended_by_itself() {
        let playback = |uri: &str, progress_ms: u64| {
            crate::soloist::playback(&json!({
                "status":"playing", "is_active":true,
                "item":{"uri":uri,"decorations":{"playback":{"duration_ms":60_000}}},
                "position":{"position_ms":progress_ms},
                "available_actions":{"seek":{}}
            }))
        };
        for (progress_ms, replayed) in [(60_000, true), (1_000, false)] {
            let mut state = Snapshot {
                fresh: true,
                repeat_one: Some("spotify:track:a".into()),
                ..Default::default()
            };
            state.playback = playback("spotify:track:a", progress_ms);
            state.playback_updated_at = Some(Instant::now());
            let command = state.update_playback(playback("spotify:track:b", 0));
            assert_eq!(matches!(command, Some(Command::PlayTrack(_))), replayed);
            assert_eq!(state.repeat_one.is_some(), replayed);
        }
    }

    #[test]
    fn demo_controls_and_logout_work_without_credentials() {
        let (tx, rx) = mpsc::sync_channel(4);
        let (events, updates) = mpsc::channel();
        let handle = std::thread::spawn(move || {
            run(rx, Arc::new(AtomicBool::new(false)), |state| {
                events.send(state).unwrap();
            })
        });
        tx.send(Command::Demo).unwrap();
        let first = updates.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(first.demo && !first.connected && !first.playback.is_playing);
        tx.send(Command::OpenCollection("demo-noite".into(), 0))
            .unwrap();
        let playlist = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(playlist.library.selection, "demo-noite");
        assert_eq!(playlist.library.tracks[0].name, "Luz de novembro");
        tx.send(Command::SetVolume(0)).unwrap();
        let quieter = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(
            quieter.playback.device.unwrap().adjustable_volume(),
            Some(0)
        );
        tx.send(Command::Toggle).unwrap();
        assert!(
            updates
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .playback
                .is_playing
        );
        tx.send(Command::Next).unwrap();
        assert_eq!(
            updates
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .playback
                .item
                .unwrap()
                .name,
            "Luz de novembro"
        );
        tx.send(Command::Search("Maré Baixa".into())).unwrap();
        let search = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(search.results.len(), 1);
        tx.send(Command::PlayTrack(search.results[0].uri.clone()))
            .unwrap();
        let chosen = updates
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .playback;
        assert!(chosen.is_playing);
        assert_eq!(chosen.item.unwrap().name, "Depois da chuva");
        assert_eq!(chosen.device.unwrap().adjustable_volume(), Some(0));
        tx.send(Command::LoadQueue).unwrap();
        let queued = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(queued.queue[0].name, "Rua sem pressa");
        tx.send(Command::SetShuffle(true)).unwrap();
        let shuffled = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(shuffled.playback.shuffle_state, Some(true));
        assert_eq!(shuffled.playback.item.unwrap().name, "Depois da chuva");
        let upcoming: std::collections::HashSet<_> = shuffled
            .queue
            .iter()
            .map(|track| track.uri.as_str())
            .collect();
        assert_eq!(upcoming.len(), DEMO_TRACKS.len() - 1);
        assert!(!upcoming.contains("demo:2"));
        tx.send(Command::Next).unwrap();
        let advanced = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(advanced.playback.item.unwrap().uri, shuffled.queue[0].uri);
        tx.send(Command::Previous).unwrap();
        let previous = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(previous.playback.item.unwrap().uri, "demo:2");
        tx.send(Command::SetShuffle(false)).unwrap();
        let sequential = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(sequential.playback.shuffle_state, Some(false));
        assert_eq!(sequential.queue[0].uri, "demo:3");
        tx.send(Command::Logout).unwrap();
        let state = updates.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            !state.demo
                && !state.connected
                && state.playback.item.is_none()
                && state.devices.is_empty()
        );
        tx.send(Command::Stop).unwrap();
        handle.join().unwrap();
    }
}
