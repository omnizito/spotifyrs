# Changelog

## v0.1.8

- The sidebar history saves recent tracks and playlists locally, with options to replay tracks, open playlists and clear the history.
- Track covers load from Soloist and Spotify in the history, queue and player, with higher-resolution artwork where available.
- Pushing a new app version to `main` publishes a GitHub release after the Windows and Linux builds pass.

## v0.1.7

- The volume now changes while you drag the slider, and the other controls stay available while it moves.
- **Repeat** now works when you play a single song from search or a link. Spotify's players ignore repeat in that case, so SpotifyRS starts the song again itself. Click once to repeat the song and again to turn it off. SpotifyRS must stay open.
- SpotifyRS has a Windows installer. It installs for your user without administrator rights and adds a Start menu entry.
- SpotifyRS updates itself. Copies from the installer and the AppImage download new versions in the background, check them against the checksum on GitHub, and install them when you choose **Restart to update** or close the app. The portable ZIP and system packages show a download link instead. You can turn this off in **Settings → Updates**.

Versions up to v0.1.6 cannot update themselves, so install this one manually once.

### Downloads

- **Windows x64.** Run `SpotifyRS-Windows-x64-Setup.exe`. It isn't code-signed, so Windows SmartScreen may ask you to confirm. For a portable copy, extract `SpotifyRS-Windows-x64.zip` instead.
- **Linux x86_64.** Make `SpotifyRS-Linux-x86_64.AppImage` executable and launch it.
- **Checksums.** Verify any download with `SHA256SUMS.txt`.

## v0.1.6

- Click **Repeat** to cycle through repeat all, repeat one and off. A green dot marks active repeat and a **1** marks repeat one. The queue button is now beside the volume control.
- With catalogue access, click **Shuffle** twice to enable **Smart Shuffle**. A star appears on the button. Click again to turn shuffle off.
- SpotifyRS uses its own suggestion logic. It searches for another song by the current artist and adds it to the device queue. After adding a song it waits three track changes before suggesting another. Turning it off leaves queued songs in place.

### Downloads

- **Windows x64.** Extract `SpotifyRS-Windows-x64.zip` and open `spotifyrs.exe`.
- **Linux x86_64.** Make `SpotifyRS-Linux-x86_64.AppImage` executable and launch it.
- **Checksums.** Verify either download with `SHA256SUMS.txt`.

## v0.1.5

- Browse playlists in the left sidebar, search from any page and see upcoming tracks alongside the current cover on wider screens.
- Explore featured playlists and track artwork on Home. Open a playlist to see its cover and start playback.
- When Shuffle is active, the arrows turn green and a green dot appears below them.
- Find Soloist and Spotify Connect in separate tabs under **Connections**.

### Downloads

- **Windows x64.** Extract `SpotifyRS-Windows-x64.zip` and open `spotifyrs.exe`.
- **Linux x86_64.** Make `SpotifyRS-Linux-x86_64.AppImage` executable and launch it.
- **Checksums.** Verify either download with `SHA256SUMS.txt`.

## v0.1.4

- Fix the Shuffle button in Soloist mode. The player now sends the shuffle command and shows the state reported by Soloist.

## v0.1.3

- When **SpotifyRS local** doesn't show up in Spotify, the pairing message now says what to check: the same network, firewall access, and device isolation. A troubleshooting section is in the README.
- Soloist's output is saved to `soloist.log`, and a failed start shows Soloist's last message. Soloist now has 30 seconds to start, so a slow first launch is no longer stopped.
- If a Soloist is already running at the address, SpotifyRS says it is reusing that instance.

### Downloads

- **Windows x64.** Extract `SpotifyRS-Windows-x64.zip` and open `spotifyrs.exe`.
- **Linux x86_64.** Make `SpotifyRS-Linux-x86_64.AppImage` executable and launch it.
- **Checksums.** Verify either download with `SHA256SUMS.txt`.

## v0.1.2

- Click or drag the progress bar to seek in the demo, Soloist, or Spotify Connect when the active device permits it. Hover to preview the time, or focus the bar and use the arrow keys to move five seconds.
- Open **Up next** from the player or sidebar to see the current track and upcoming songs while browsing. The panel follows track and shuffle changes and can be refreshed manually.
- The silent demo now advances to the next track when a song ends, including in shuffle mode.

### Downloads

- **Windows x64.** Extract `SpotifyRS-Windows-x64.zip` and open `spotifyrs.exe`.
- **Linux x86_64.** Make `SpotifyRS-Linux-x86_64.AppImage` executable and launch it.
- **Checksums.** Verify either download with `SHA256SUMS.txt`.

## v0.1.1

- English is the default when no language preference has been saved. Existing language choices are preserved, and European Portuguese is available in **Settings → App language**.
- The README now shows how to launch the demo in English and where to change the language or check the installed version.

### Downloads

- **Windows x64.** Extract `SpotifyRS-Windows-x64.zip` and open `spotifyrs.exe`.
- **Linux x86_64.** Run `chmod +x SpotifyRS-Linux-x86_64.AppImage`, then launch it. Add `--appimage-extract-and-run` if FUSE is unavailable.
- **Checksums.** Use `SHA256SUMS.txt` to verify the downloads.
