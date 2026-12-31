<img src="outputs/SpotifyRS/ui/assets/spotifyrs.svg" alt="SpotifyRS app icon" width="96" height="96">

# SpotifyRS

Browse your Spotify library, choose what plays next, and control playback from a native desktop app for Windows and Linux. SpotifyRS is an independent, experimental project built with Rust and Slint. Its interface defaults to English and also supports European Portuguese.

[Download the Windows installer](https://github.com/omnizito/spotifyrs/releases/latest/download/SpotifyRS-Windows-x64-Setup.exe) · [Windows portable ZIP](https://github.com/omnizito/spotifyrs/releases/latest/download/SpotifyRS-Windows-x64.zip) · [Download the Linux AppImage](https://github.com/omnizito/spotifyrs/releases/latest/download/SpotifyRS-Linux-x86_64.AppImage) · [Build from source](#build-from-source) · [Set up playback](#set-up-playback)

![SpotifyRS in demo mode, showing the library, a featured playlist, sample tracks, the queue and playback controls.](outputs/SpotifyRS/screenshots/home-demo-en.jpg)

## Try it in a minute

**Windows x64.** Run the installer and open SpotifyRS from the Start menu. It doesn't need administrator rights. The installer isn't code-signed, so SmartScreen may ask you to confirm. To skip installing, extract the portable ZIP and open `spotifyrs.exe`.

**Linux x86_64.** Download the AppImage, then run these commands in your download directory:

```sh
chmod +x SpotifyRS-Linux-x86_64.AppImage
./SpotifyRS-Linux-x86_64.AppImage --demo
```

If FUSE is unavailable, use `./SpotifyRS-Linux-x86_64.AppImage --appimage-extract-and-run --demo`.

Choose **Try the demo** on **Home**. Pick a playlist in **Your Library**, browse the featured playlists with the arrows, or search for *Linha Clara* at the top. Use the queue button in the player to show or hide **Up next**. The panel shows the current track and the upcoming songs while you browse. Click or drag the progress bar to jump within a track. With the bar focused, the arrow keys move five seconds at a time.

When Shuffle is on, the arrows turn green and a green dot appears below them.

With catalogue access, click Shuffle once for regular shuffle, twice for **Smart Shuffle** (a star), and a third time to turn it off. This local SpotifyRS mode searches the catalogue for another track by the current artist and adds it to the device queue. After a successful addition it waits for three track changes before suggesting another, skipping recent tracks and those visible in the queue. Turning it off leaves already queued songs in place. The demo spaces out tracks by the same artist using its six sample songs.

Use **Repeat** to the right of **Next** to cycle through repeat all, repeat one and off. A green dot means repeat is on. The **1** inside the arrows means the current track will repeat. The queue button sits next to the volume slider.

When you play a single song from search or a link, Spotify's players ignore repeat. SpotifyRS then restarts the song itself, so **Repeat** switches between repeat one and off, and the app must stay open.

To change the language, open **Settings → App language**. SpotifyRS remembers your choice and shows the installed version under **Settings → About SpotifyRS**.

The demo is silent and works without a Spotify account. To hear music, choose where you want it to play.

## Updates

Copies installed with the Windows installer and the Linux AppImage look for new releases when they open and every six hours. SpotifyRS downloads the update in the background, verifies its checksum, and installs it when you choose **Restart to update** or close the app. The portable ZIP and system packages show a link to the new version instead. Turn this off or check manually in **Settings → Updates**.

To publish an update, bump the app version in `outputs/SpotifyRS/Cargo.toml` and `Cargo.lock`, add matching release notes in `CHANGELOG.md`, and push to `main`. GitHub Actions publishes the release after the Windows and Linux builds and tests pass.

## Set up playback

| Where you want to listen | What you need | What to do |
| --- | --- | --- |
| On this computer | The official Soloist executable and a Soloist key | Open **Connections → Soloist**, enter the executable path and key, then select **Start and connect Soloist**. For the first pairing, select **SpotifyRS local** in Spotify’s device picker on the same network. |
| On a phone, speaker, or another computer | Spotify Premium, a Spotify developer app, and a Spotify Connect device | Start a track on the device. In SpotifyRS, enter your Client ID under **Connections → Library & Spotify Connect**, choose **Connect via Web API**, then select the device and **Use device**. |

With Soloist connected, paste a Spotify track link into **Home** and choose **Play link**, or open **Up next** to pick an upcoming track. If you want the app to activate this computer whenever it opens, enable **Start and activate Soloist on launch**. [Soloist setup guide (Portuguese)](outputs/SpotifyRS/SOLOIST.md)

### If SpotifyRS local doesn't appear in Spotify

- **Same network.** Open Spotify on a phone or computer on the same Wi-Fi or LAN as this PC. Guest networks and mobile data don't work, and some routers isolate devices from one another.
- **Firewall.** The first time Soloist starts, Windows may ask whether to allow it. Allow it on private networks and set the Wi-Fi to **Private** in Windows settings. On Linux, allow mDNS (UDP 5353) and Soloist in your firewall.
- **Another Soloist already running.** If something else already uses the Soloist address, SpotifyRS connects to it and says so. That instance keeps the name it was started with. Close it, or change the address in **Connections**.
- **Soloist's log.** SpotifyRS saves Soloist's output to `soloist.log` in `%LOCALAPPDATA%\SpotifyRS` on Windows or `~/.config/spotifyrs` on Linux. If Soloist fails to start, the status line shows its last message.

### Bring in your library

In your Spotify developer app, register `http://127.0.0.1:8888/callback` as the redirect URI. Copy the **Client ID** to **Connections → Library & Spotify Connect → Authorise library** and complete the sign-in in your browser. You can then browse saved tracks, search by title or artist, and explore playlists with their artwork. Spotify allows track listings for playlists you own or collaborate on. For other playlists, choose **Open in Spotify**. [Spotify Developer Dashboard](https://developer.spotify.com/dashboard)

SpotifyRS uses OAuth with PKCE. It stores refresh tokens in Windows Credential Manager or an unlocked Secret Service keyring on Linux. **Forget authorisation** removes the locally saved authorisation.

## Local listening history

Open **History** in the sidebar to replay recent tracks or open recent playlists in Spotify. SpotifyRS keeps up to 100 distinct tracks and 25 playlists on this computer, most recent first. Playlists appear when the player reports the playlist during playback. Demo tracks are excluded. Use **Clear history** to delete the saved entries.

When you open **History**, SpotifyRS can retrieve missing cover art from Spotify using the saved track IDs.

## Build from source

From the repository root, use a recent stable Rust toolchain. For Windows with MSVC, install Visual Studio Build Tools with the C++ tools and Windows SDK. On Linux, the build needs a C/C++ toolchain, pkg-config, and the OpenSSL and Fontconfig development packages. Run the app in an X11 or Wayland session.

```sh
cd outputs/SpotifyRS
cargo test --locked
cargo run --locked -- --demo
```

For an optimised binary, run `cargo build --release --locked` in the same directory.

**Arch Linux x86_64.** With `base-devel` installed, run the following from the repository root as a regular user. The package installs the `spotifyrs` command and a desktop menu entry.

```sh
cd outputs/SpotifyRS/packaging/arch
makepkg --syncdeps --install
spotifyrs --demo
```

## Project notes

- [Changelog](CHANGELOG.md)
- [Architecture (Portuguese)](outputs/SpotifyRS/ARCHITECTURE.md) covers the native interface, playback worker, and Spotify integrations.
- [Validation and measurements (Portuguese)](outputs/SpotifyRS/VALIDACAO.md) records which builds and scenarios were tested.
- The project code uses the [MIT license](LICENSE). Bundled dependencies have their own [third-party notices](outputs/SpotifyRS/THIRD_PARTY_NOTICES.md).
