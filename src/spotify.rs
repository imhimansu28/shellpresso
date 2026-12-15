//! Zero-config local macOS `Spotify.app` controller.
//!
//! Uses local AppleEvents via `/usr/bin/osascript` on a single background worker
//! thread—no Spotify Web API, no Client ID, no OAuth tokens, no Keychain access,
//! and no network requests. Checks `/bin/ps` first so checking status never
//! launches `Spotify.app` behind the terminal when it is closed.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

const FIELD_SEP: char = '\x1f';
const OSASCRIPT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playback {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MusicCommand {
    Refresh,
    Toggle,
    Next,
    Previous,
    OpenApp,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MusicEvent {
    Status {
        running: bool,
        playback: Option<Playback>,
    },
    Error(String),
}

pub struct Spotify {
    tx: Sender<MusicCommand>,
    rx: Receiver<MusicEvent>,
}

impl Spotify {
    pub fn new(isolated: bool) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<MusicCommand>();
        let (evt_tx, evt_rx) = mpsc::channel::<MusicEvent>();
        thread::spawn(move || {
            if isolated {
                run_fixture_worker(cmd_rx, evt_tx);
            } else {
                run_macos_worker(cmd_rx, evt_tx);
            }
        });
        Self {
            tx: cmd_tx,
            rx: evt_rx,
        }
    }

    pub fn send(&self, command: MusicCommand) -> Result<(), String> {
        self.tx
            .send(command)
            .map_err(|_| "Spotify helper stopped; restart shellpresso.".to_owned())
    }

    pub fn drain(&self) -> Vec<MusicEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            events.push(event);
        }
        events
    }
}

fn run_fixture_worker(rx: Receiver<MusicCommand>, tx: Sender<MusicEvent>) {
    let tracks = [
        ("Fixture track (not live Spotify)", "shellpresso", "Focus"),
        ("Clean Compile", "Rustacean", "Zero Warnings"),
    ];
    let mut index = 0usize;
    let mut playing = false;

    while let Ok(command) = rx.recv() {
        match command {
            MusicCommand::Refresh | MusicCommand::OpenApp => {}
            MusicCommand::Toggle => playing = !playing,
            MusicCommand::Next => {
                index = (index + 1) % tracks.len();
                playing = true;
            }
            MusicCommand::Previous => {
                index = (index + tracks.len() - 1) % tracks.len();
                playing = true;
            }
        }
        let (title, artist, album) = tracks[index];
        let _ = tx.send(MusicEvent::Status {
            running: true,
            playback: Some(Playback {
                title: title.into(),
                artist: artist.into(),
                album: album.into(),
                playing,
            }),
        });
    }
}

fn run_macos_worker(rx: Receiver<MusicCommand>, tx: Sender<MusicEvent>) {
    while let Ok(command) = rx.recv() {
        let event = handle_macos_command(command);
        if tx.send(event).is_err() {
            break;
        }
    }
}

fn handle_macos_command(command: MusicCommand) -> MusicEvent {
    if command == MusicCommand::OpenApp {
        let opened = Command::new("/usr/bin/open")
            .args(["-a", "Spotify"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !opened {
            return MusicEvent::Error("Spotify.app was not found in Applications.".into());
        }
        // Give Spotify.app a brief moment to register with LaunchServices.
        thread::sleep(Duration::from_millis(300));
    }

    // Check running processes first so status checks never auto-launch Spotify.app.
    if !spotify_app_running() {
        return MusicEvent::Status {
            running: false,
            playback: None,
        };
    }

    let action = match command {
        MusicCommand::Refresh | MusicCommand::OpenApp => "",
        MusicCommand::Toggle => "playpause\n",
        MusicCommand::Next => "next track\ndelay 0.08\n",
        MusicCommand::Previous => "previous track\ndelay 0.08\n",
    };

    let script = format!(
        "tell application \"Spotify\"\n\
         {action}\
         set st to (player state as string)\n\
         if st is \"stopped\" then return \"stopped\"\n\
         set sep to character id 31\n\
         return st & sep & (name of current track) & sep & (artist of current track) & sep & (album of current track)\n\
         end tell"
    );

    match run_osascript(&script) {
        Ok(stdout) => MusicEvent::Status {
            running: true,
            playback: parse_osascript_output(&stdout),
        },
        Err(OsascriptFailure::NotRunning) => MusicEvent::Status {
            running: false,
            playback: None,
        },
        Err(OsascriptFailure::Message(msg)) => MusicEvent::Error(msg),
    }
}

fn spotify_app_running() -> bool {
    let Ok(output) = Command::new("/bin/ps")
        .args(["-axo", "comm="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    output.status.success()
        && String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(is_spotify_process_line)
}

fn is_spotify_process_line(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed == "Spotify" || trimmed.ends_with("/Spotify.app/Contents/MacOS/Spotify")
}

enum OsascriptFailure {
    NotRunning,
    Message(String),
}

fn run_osascript(script: &str) -> Result<String, OsascriptFailure> {
    let mut child = Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| OsascriptFailure::Message("Could not run macOS AppleScript helper.".into()))?;

    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= OSASCRIPT_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(OsascriptFailure::Message(
                        "Spotify.app did not respond in time.".into(),
                    ));
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(OsascriptFailure::Message(
                    "Could not read Spotify.app response.".into(),
                ));
            }
        }
    };

    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(out) = child.stdout.take() {
        let _ = out.take(16 * 1024).read_to_string(&mut stdout);
    }
    if let Some(err) = child.stderr.take() {
        let _ = err.take(8 * 1024).read_to_string(&mut stderr);
    }

    if status.success() {
        return Ok(stdout);
    }
    Err(classify_osascript_error(&stderr))
}

fn classify_osascript_error(stderr: &str) -> OsascriptFailure {
    if stderr.contains("-600") {
        // AppleEvent error -600: Application isn't running.
        return OsascriptFailure::NotRunning;
    }
    if stderr.contains("-1743") || stderr.contains("Not authorized") {
        return OsascriptFailure::Message(
            "Allow shellpresso in System Settings → Privacy & Security → Automation → Spotify."
                .into(),
        );
    }
    OsascriptFailure::Message("Could not read local Spotify.app playback.".into())
}

fn clean_inline(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .trim()
        .to_owned()
}

fn parse_osascript_output(raw: &str) -> Option<Playback> {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() || trimmed == "stopped" {
        return None;
    }
    let mut parts = trimmed.splitn(4, FIELD_SEP);
    let state = parts.next()?.trim();
    let title = clean_inline(parts.next()?);
    if title.is_empty() {
        return None;
    }
    let artist = clean_inline(parts.next().unwrap_or_default());
    let album = clean_inline(parts.next().unwrap_or_default());
    Some(Playback {
        title,
        artist,
        album,
        playing: state == "playing",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_playing_paused_and_stopped_applescript_output() {
        assert_eq!(parse_osascript_output("stopped\n"), None);
        assert_eq!(parse_osascript_output(""), None);

        let raw =
            format!("playing{FIELD_SEP}Espresso{FIELD_SEP}Sabrina{FIELD_SEP}Short n' Sweet\n");
        assert_eq!(
            parse_osascript_output(&raw),
            Some(Playback {
                title: "Espresso".into(),
                artist: "Sabrina".into(),
                album: "Short n' Sweet".into(),
                playing: true,
            })
        );

        let paused = format!("paused{FIELD_SEP}Line1\nLine2{FIELD_SEP}Artist{FIELD_SEP}Album");
        let parsed = parse_osascript_output(&paused).unwrap();
        assert!(!parsed.playing);
        assert_eq!(parsed.title, "Line1 Line2");
    }

    #[test]
    fn matches_only_spotify_app_binary_in_ps_output() {
        assert!(is_spotify_process_line(
            "/Applications/Spotify.app/Contents/MacOS/Spotify"
        ));
        assert!(is_spotify_process_line(
            "/Users/dev/Applications/Spotify.app/Contents/MacOS/Spotify"
        ));
        assert!(!is_spotify_process_line(
            "/Applications/Spotify.app/Contents/Frameworks/Spotify Helper.app/Contents/MacOS/Spotify Helper"
        ));
        assert!(!is_spotify_process_line("/usr/local/bin/spotify-cli"));
    }

    #[test]
    fn classifies_automation_permission_and_closed_app_errors() {
        assert!(matches!(
            classify_osascript_error("execution error: Application isn’t running. (-600)"),
            OsascriptFailure::NotRunning
        ));
        match classify_osascript_error("Not authorized to send Apple events to Spotify. (-1743)") {
            OsascriptFailure::Message(msg) => assert!(msg.contains("Automation")),
            OsascriptFailure::NotRunning => panic!("expected permission hint"),
        }
    }
}
