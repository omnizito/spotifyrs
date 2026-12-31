use crate::{AppWindow, TrackRow};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedPixelBuffer, SharedString};
use spotifyrs::{
    api::{http_client, SpotifyApi},
    model,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    io,
    sync::{
        mpsc::{channel, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const CACHE_SIZE: usize = 64;
const RETRY_DELAY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Artwork {
    sender: Option<Sender<String>>,
    pending: HashSet<String>,
    images: HashMap<String, Image>,
    failed: HashMap<String, Instant>,
    order: VecDeque<String>,
}

thread_local! {
    static ARTWORK: RefCell<Artwork> = RefCell::default();
}

pub fn image(url: &str) -> Image {
    if url.is_empty() {
        return Image::default();
    }
    ARTWORK.with_borrow_mut(|artwork| {
        if let Some(image) = artwork.images.get(url) {
            return image.clone();
        }
        if !artwork.pending.contains(url)
            && artwork
                .failed
                .get(url)
                .is_none_or(|at| at.elapsed() >= RETRY_DELAY)
            && artwork
                .sender
                .as_ref()
                .is_some_and(|sender| sender.send(url.to_owned()).is_ok())
        {
            artwork.pending.insert(url.to_owned());
            artwork.failed.remove(url);
        }
        Image::default()
    })
}

pub fn start(ui: &AppWindow) -> io::Result<()> {
    let (sender, requests) = channel::<String>();
    let requests = Arc::new(Mutex::new(requests));
    let client = http_client().map_err(io::Error::other)?;
    for index in 0..4 {
        let weak = ui.as_weak();
        let requests = requests.clone();
        let client = client.clone();
        std::thread::Builder::new()
            .name(format!("track-artwork-{index}"))
            .spawn(move || loop {
                let request = requests.lock().unwrap().recv();
                let Ok(url) = request else { break };
                let cover = if url.starts_with("spotify:track:") {
                    SpotifyApi::track_cover(&client, &url)
                } else {
                    SpotifyApi::cover(&client, &url)
                };
                if weak
                    .upgrade_in_event_loop(move |ui| {
                        let image = cover.map(|cover| {
                            Image::from_rgba8(SharedPixelBuffer::clone_from_slice(
                                &cover.pixels,
                                cover.width,
                                cover.height,
                            ))
                        });
                        ARTWORK.with_borrow_mut(|artwork| {
                            artwork.pending.remove(&url);
                            if let Some(image) = &image {
                                if artwork.order.len() == CACHE_SIZE {
                                    if let Some(oldest) = artwork.order.pop_front() {
                                        artwork.images.remove(&oldest);
                                    }
                                }
                                artwork.order.push_back(url.clone());
                                artwork.images.insert(url.clone(), image.clone());
                            } else {
                                artwork.failed.retain(|_, at| at.elapsed() < RETRY_DELAY);
                                artwork.failed.insert(url.clone(), Instant::now());
                            }
                        });
                        let Some(image) = image else { return };
                        if ui.get_track_art_url().as_str() == url {
                            ui.set_track_art(image.clone());
                        }
                        for model in track_models(&ui) {
                            for index in 0..model.row_count() {
                                if let Some(mut row) = model.row_data(index) {
                                    if row.art_url.as_str() == url {
                                        row.art = image.clone();
                                        model.set_row_data(index, row);
                                    }
                                }
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            })?;
    }
    ARTWORK.with_borrow_mut(|artwork| artwork.sender = Some(sender));
    Ok(())
}

fn track_models(ui: &AppWindow) -> [ModelRc<TrackRow>; 5] {
    [
        ui.get_tracks(),
        ui.get_queue(),
        ui.get_collection_tracks(),
        ui.get_saved_preview(),
        ui.get_history_tracks(),
    ]
}

pub fn known_url(ui: &AppWindow, uri: &str) -> SharedString {
    track_models(ui)
        .iter()
        .flat_map(|model| model.iter())
        .find(|row| row.uri.as_str() == uri && row.art_url.starts_with("https://"))
        .map_or_else(SharedString::default, |row| row.art_url)
}

pub fn key(uri: &str, artwork_url: &str) -> SharedString {
    if artwork_url.is_empty() {
        model::track_uri(uri).unwrap_or_default().into()
    } else {
        artwork_url.into()
    }
}

pub fn retry_missing(ui: &AppWindow) {
    if ui.get_track_art().size().width == 0 {
        ui.set_track_art(image(ui.get_track_art_url().as_str()));
    }
    for model in track_models(ui) {
        if ui.get_page() == 5 || model != ui.get_history_tracks() {
            retry_rows(&model);
        }
    }
}

pub fn retry_rows(model: &ModelRc<TrackRow>) {
    for index in 0..model.row_count() {
        if let Some(mut row) = model.row_data(index) {
            if row.art.size().width == 0 {
                let cover = image(row.art_url.as_str());
                if cover.size().width > 0 {
                    row.art = cover;
                    model.set_row_data(index, row);
                }
            }
        }
    }
}
