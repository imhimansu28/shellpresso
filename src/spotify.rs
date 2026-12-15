//! Spotify Web API controller. No Spotify application, WebView or client secret is used.
//!
//! Register REDIRECT_URI in the Spotify developer dashboard. Only explicit commands
//! start work; the UI owns polling and must opt in before sending Restore.
//! Protocol references: developer.spotify.com/documentation/web-api/tutorials/code-pkce-flow
//! and developer.spotify.com/documentation/web-api/reference/get-information-about-the-users-current-playback.
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use reqwest::{
    Method,
    blocking::{Client, Request, Response},
    header::{CONTENT_LENGTH, RETRY_AFTER},
};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    process::{Command as ProcessCommand, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
use url::Url;

pub const REDIRECT_URI: &str = "http://127.0.0.1:43821/callback";
const SERVICE: &str = "dev.shellpresso.spotify";
/// Credentials saved before the app was renamed from shellwithcoffee. Read once
/// on restore, re-saved under SERVICE, then removed.
const LEGACY_SERVICE: &str = "dev.shellwithcoffee.spotify";
const SCOPES: &str = "user-read-playback-state user-modify-playback-state";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const API_URL: &str = "https://api.spotify.com/v1/me/player";
const ITEM_NOT_FOUND: i32 = -25300; // Apple's errSecItemNotFound.
const MAX_BODY: u64 = 2 * 1024 * 1024;

type Result<T> = std::result::Result<T, String>;
type Events = Arc<Mutex<VecDeque<Event>>>;

#[derive(Debug, Clone)]
pub enum Command {
    Connect {
        client_id: String,
    },
    Restore {
        client_id: String,
    },
    /// `client_id` is the UI's saved account, so a credential left behind by a
    /// failed deletion can still be removed after the app restarts.
    Disconnect {
        client_id: String,
    },
    Refresh,
    /// `playing` is the current state: true pauses, false resumes.
    Toggle {
        playing: bool,
    },
    Next,
    Previous,
    Volume(u8),
    Seek(u64),
    Search {
        query: String,
    },
    PlayTrack {
        uri: String,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    /// `browser` is true for an interactive login, false for a silent restore.
    Connecting {
        browser: bool,
    },
    Connected,
    Playback(Option<Playback>),
    SearchResults {
        query: String,
        tracks: Vec<Track>,
    },
    /// In-memory authority is cleared; credential deletion is still pending.
    /// The UI must remain opted out and allow Disconnect to retry after an error.
    Stopped,
    /// No saved credential remains for the account. `removed` is false when a
    /// restore simply found no saved login.
    Disconnected {
        removed: bool,
    },
    Error {
        message: String,
        retry_after: Option<Duration>,
    },
}

#[derive(Debug, Clone)]
pub struct Playback {
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub progress_ms: u64,
    pub duration_ms: u64,
    pub volume: Option<u8>,
    pub device: String,
    pub can_control: bool,
    pub track_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
    pub playable: bool,
}

pub struct Spotify {
    isolated: bool,
    sender: Mutex<Option<SyncSender<Command>>>,
    events: Events,
    shutdown: Arc<AtomicBool>,
}

impl Spotify {
    pub fn new(isolated: bool) -> Self {
        Self {
            isolated,
            sender: Mutex::new(None),
            events: Arc::new(Mutex::new(VecDeque::new())),
            shutdown: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Enqueue without waiting for I/O. A full queue is reported rather than blocking GPUI.
    pub fn send(&self, command: Command) -> Result<()> {
        if self.isolated {
            return Err("Spotify is disabled in isolated/smoke-test mode.".into());
        }
        let mut sender = self
            .sender
            .lock()
            .map_err(|_| "Spotify worker is unavailable.")?;
        if sender.is_none() {
            let (tx, rx) = mpsc::sync_channel(16);
            let events = self.events.clone();
            let shutdown = self.shutdown.clone();
            thread::Builder::new()
                .name("spotify-controller".into())
                .spawn(move || {
                    Worker::new(events, shutdown).run(rx);
                })
                .map_err(|_| "Could not start Spotify worker.")?;
            *sender = Some(tx);
        }
        sender
            .as_ref()
            .unwrap()
            .try_send(command)
            .map_err(|error| match error {
                mpsc::TrySendError::Full(_) => "Spotify is busy; try again shortly.".into(),
                mpsc::TrySendError::Disconnected(_) => {
                    "Spotify worker stopped; restart the app.".into()
                }
            })
    }

    pub fn drain(&self) -> Vec<Event> {
        self.events
            .lock()
            .map(|mut events| events.drain(..).collect())
            .unwrap_or_default()
    }
}

impl Drop for Spotify {
    fn drop(&mut self) {
        // Never join a networking/Keychain thread on the UI thread. HTTP operations
        // have a 10s timeout; the callback loop checks this flag at least every 1s.
        self.shutdown.store(true, Ordering::Release);
    }
}

pub fn valid_client_id(client_id: &str) -> bool {
    client_id.len() == 32 && client_id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

struct RetryDelay {
    started: Instant,
    delay: Duration,
    message: String,
}

impl RetryDelay {
    fn remaining(&self) -> Option<Duration> {
        self.delay
            .checked_sub(self.started.elapsed())
            .filter(|d| !d.is_zero())
    }
}

struct Worker {
    events: Events,
    shutdown: Arc<AtomicBool>,
    client: Option<Client>,
    account: Option<String>,
    access: Option<String>,
    refresh: Option<String>,
    expires: Instant,
    backoff: Option<RetryDelay>,
    reconnect_required: bool,
}

fn delete_credential(service: &str, account: &str) -> Result<()> {
    match delete_generic_password(service, account) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == ITEM_NOT_FOUND => Ok(()),
        Err(_) => Err("Spotify is stopped, but Keychain credentials could not be removed. Unlock Keychain and Disconnect again.".into()),
    }
}

impl Worker {
    fn new(events: Events, shutdown: Arc<AtomicBool>) -> Self {
        Self {
            events,
            shutdown,
            client: None,
            account: None,
            access: None,
            refresh: None,
            expires: Instant::now(),
            backoff: None,
            reconnect_required: false,
        }
    }

    fn stopped(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }

    fn emit(&self, event: Event) {
        if !self.stopped()
            && let Ok(mut events) = self.events.lock()
        {
            // Also bound output if the UI stops draining. Prefer the latest state.
            if events.len() == 64 {
                events.pop_front();
            }
            events.push_back(event);
        }
    }

    fn run(mut self, commands: Receiver<Command>) {
        while !self.stopped() {
            match commands.recv_timeout(Duration::from_millis(100)) {
                Ok(command) => {
                    if self.stopped() {
                        break;
                    }
                    if let Err(error) = self.handle(command, &commands) {
                        // A rejected authorization needs the user to reconnect;
                        // waiting out a delay would only repeat the same failure.
                        let retry_after = if self.reconnect_required {
                            None
                        } else {
                            self.backoff.as_ref().and_then(RetryDelay::remaining)
                        };
                        self.emit(Event::Error {
                            message: error,
                            retry_after,
                        });
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn http(&mut self) -> Result<&Client> {
        if self.stopped() {
            return Err("Spotify operation cancelled.".into());
        }
        if self.client.is_none() {
            self.client = Some(
                Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
                    .timeout(Duration::from_secs(10))
                    .connect_timeout(Duration::from_secs(5))
                    .build()
                    .map_err(|_| "Could not initialize Spotify HTTPS client.")?,
            );
        }
        Ok(self.client.as_ref().unwrap())
    }

    fn handle(&mut self, command: Command, commands: &Receiver<Command>) -> Result<()> {
        match command {
            Command::Disconnect { client_id } => {
                if self.account.is_none() && valid_client_id(&client_id) {
                    self.account = Some(client_id);
                }
                self.disconnect()
            }
            Command::Connect { client_id } => self.connect(client_id, commands),
            Command::Restore { client_id } => self.restore(client_id),
            command => {
                if self.account.is_none() || self.refresh.is_none() {
                    return Err("Connect Spotify before using playback controls.".into());
                }
                if self.reconnect_required {
                    return Err(
                        "Spotify authorization needs attention. Disconnect and reconnect.".into(),
                    );
                }
                if let Some(backoff) = &self.backoff
                    && backoff.remaining().is_some()
                {
                    // Complete the command without losing the original failure or
                    // issuing another HTTP request during Retry-After.
                    return Err(backoff.message.clone());
                }
                self.ensure_access()?;
                if self.stopped() {
                    return Ok(());
                }
                if matches!(command, Command::Refresh) {
                    return self.playback();
                }
                if let Command::Search { query } = command {
                    return self.search(&query);
                }
                if let Command::PlayTrack { uri } = command {
                    if !valid_track_uri(&uri) {
                        return Err("Choose a valid Spotify track from search results.".into());
                    }
                    let response = self.player_request(
                        Method::PUT,
                        "/play",
                        Some(serde_json::json!({"uris": [uri]})),
                    )?;
                    self.check_status(response.status().as_u16(), response.headers(), false)?;
                    return self.playback();
                }
                let (method, endpoint) = match command {
                    Command::Toggle { playing } => {
                        (Method::PUT, if playing { "/pause" } else { "/play" }.into())
                    }
                    Command::Next => (Method::POST, "/next".into()),
                    Command::Previous => (Method::POST, "/previous".into()),
                    Command::Volume(volume) => (
                        Method::PUT,
                        format!("/volume?volume_percent={}", volume.min(100)),
                    ),
                    Command::Seek(position) => {
                        (Method::PUT, format!("/seek?position_ms={position}"))
                    }
                    _ => unreachable!(),
                };
                // Never replay a mutation after 401, 429 or a network failure. In
                // particular, replaying next/previous could skip multiple tracks.
                let response = self.player_request(method, &endpoint, None)?;
                self.check_status(response.status().as_u16(), response.headers(), false)?;
                self.playback()
            }
        }
    }

    fn prepare_account(&mut self, client_id: String, browser: bool) -> Result<()> {
        if !valid_client_id(&client_id) {
            return Err(
                "Enter the 32-character Spotify developer Client ID (not a client secret).".into(),
            );
        }
        if self.account.as_ref().is_some_and(|old| old != &client_id) {
            self.disconnect()?;
        }
        self.account = Some(client_id);
        self.access = None;
        self.refresh = None;
        self.reconnect_required = false;
        // Do not clear Retry-After by reconnecting/restoring the same controller.
        self.emit(Event::Connecting { browser });
        Ok(())
    }

    fn restore(&mut self, client_id: String) -> Result<()> {
        self.prepare_account(client_id, false)?;
        let account = self.account.as_deref().unwrap();
        let mut legacy = false;
        let bytes = match get_generic_password(SERVICE, account) {
            Err(error) if error.code() == ITEM_NOT_FOUND => {
                legacy = true;
                get_generic_password(LEGACY_SERVICE, account)
            }
            result => result,
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) if error.code() == ITEM_NOT_FOUND => {
                self.emit(Event::Disconnected { removed: false });
                return Ok(());
            }
            Err(_) => return Err(
                "Could not read Spotify credentials from Keychain. Unlock Keychain and try again."
                    .into(),
            ),
        };
        let token = String::from_utf8(bytes)
            .map_err(|_| "Stored Spotify credentials are invalid; disconnect and reconnect.")?;
        if token.is_empty() {
            return Err("Stored Spotify credentials are empty; reconnect.".into());
        }
        self.refresh = Some(token);
        // A successful refresh re-saves the token under SERVICE; only then drop
        // the pre-rename copy, so an offline launch never loses the login.
        self.ensure_access()?;
        // accept_token skips saving once shutdown starts; keep the old copy then.
        if legacy
            && !self.stopped()
            && let Some(account) = &self.account
        {
            let _ = delete_credential(LEGACY_SERVICE, account);
        }
        if self.stopped() {
            return Ok(());
        }
        self.emit(Event::Connected);
        self.playback()
    }

    fn connect(&mut self, client_id: String, commands: &Receiver<Command>) -> Result<()> {
        // A pending Retry-After would reject the code exchange only after the
        // user approved in the browser, wasting the single-use code.
        if let Some(backoff) = &self.backoff
            && backoff.remaining().is_some()
        {
            return Err(backoff.message.clone());
        }
        self.prepare_account(client_id, true)?;
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 43821))
            .map_err(|_| "Spotify login needs loopback port 43821; it is unavailable. Close the conflicting login and retry.")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "Could not initialize Spotify callback listener.")?;
        let verifier = random_secret()?;
        let state = random_secret()?;
        let mut url = Url::parse("https://accounts.spotify.com/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", self.account.as_deref().unwrap()),
            ("response_type", "code"),
            ("redirect_uri", REDIRECT_URI),
            ("scope", SCOPES),
            ("state", &state),
            ("code_challenge_method", "S256"),
            ("code_challenge", &pkce_challenge(&verifier)),
        ]);
        open_browser(url.as_str(), &self.shutdown)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline && !self.stopped() {
            // Cancellation is processed during login instead of waiting 120s for
            // an authorization callback. Other commands are not queued for playback.
            while let Ok(command) = commands.try_recv() {
                match command {
                    Command::Disconnect { .. } => {
                        drop(listener);
                        self.disconnect()?;
                        return Ok(());
                    }
                    Command::Refresh => {}
                    _ => self.emit(Event::Error {
                        message: "Finish or disconnect the pending Spotify login first.".into(),
                        retry_after: None,
                    }),
                }
            }
            match listener.accept() {
                Ok((mut stream, _)) => {
                    // macOS sockets inherit the listener's non-blocking mode, which
                    // would make read_callback's timeouts spin instead of wait.
                    if stream.set_nonblocking(false).is_err() {
                        continue;
                    }
                    let callback = read_callback(&mut stream, &state, &self.shutdown);
                    let (status, message) = match &callback {
                        Ok(Callback::Code(_)) => (
                            "200 OK",
                            "Spotify authorization received. You can return to shellpresso.",
                        ),
                        Ok(Callback::Denied) => (
                            "200 OK",
                            "Spotify authorization was declined. You can close this window.",
                        ),
                        Err(_) => (
                            "400 Bad Request",
                            "Invalid Spotify callback. Return to the original login window.",
                        ),
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{message}",
                        message.len()
                    );
                    match callback {
                        Ok(Callback::Denied) => {
                            return Err(
                                "Spotify authorization was declined. Connect again when ready."
                                    .into(),
                            );
                        }
                        Ok(Callback::Code(code)) => {
                            if self.stopped() {
                                return Ok(());
                            }
                            // Cancellation wins both before and after the blocking exchange.
                            if self.cancel_pending_login(commands)? {
                                return Ok(());
                            }
                            let account = self.account.clone().unwrap();
                            let token = self.token_request(&[
                                ("grant_type", "authorization_code"),
                                ("code", &code),
                                ("redirect_uri", REDIRECT_URI),
                                ("client_id", &account),
                                ("code_verifier", &verifier),
                            ]);
                            return self.finish_authorization(token, commands);
                        }
                        Err(_) => {} // Wrong state/path never consumes the valid login attempt.
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(50))
                }
                Err(_) => return Err("Spotify callback listener failed; reconnect.".into()),
            }
        }
        if self.stopped() {
            Ok(())
        } else {
            Err("Spotify login timed out after 120 seconds. Connect again.".into())
        }
    }

    fn cancel_pending_login(&mut self, commands: &Receiver<Command>) -> Result<bool> {
        if self.stopped() {
            return Ok(true);
        }
        while let Ok(command) = commands.try_recv() {
            if matches!(command, Command::Disconnect { .. }) {
                self.disconnect()?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn finish_authorization(
        &mut self,
        token: Result<TokenResponse>,
        commands: &Receiver<Command>,
    ) -> Result<()> {
        // Check even a failed exchange: an explicit opt-out must still clear
        // authority/delete the old credential, rather than disappear in an error.
        if self.cancel_pending_login(commands)? {
            return Ok(());
        }
        self.accept_token(token?)?;
        if self.stopped() {
            return Ok(());
        }
        self.emit(Event::Connected);
        self.playback()
    }

    fn disconnect(&mut self) -> Result<()> {
        self.disconnect_with(|account| {
            delete_credential(SERVICE, account)?;
            delete_credential(LEGACY_SERVICE, account)
        })
    }

    fn disconnect_with(&mut self, delete: impl FnOnce(&str) -> Result<()>) -> Result<()> {
        // Clear in-memory authority even if Keychain deletion fails, but retain
        // the account so a second Disconnect can retry deleting the credential.
        self.access = None;
        self.refresh = None;
        self.reconnect_required = true;
        self.emit(Event::Stopped);
        if let Some(account) = &self.account {
            delete(account)?;
        }
        self.account = None;
        self.emit(Event::Disconnected { removed: true });
        Ok(())
    }

    fn ensure_access(&mut self) -> Result<()> {
        if self.access.is_some() && Instant::now() < self.expires {
            return Ok(());
        }
        let account = self.account.clone().ok_or("Connect Spotify first.")?;
        let refresh = self.refresh.clone().ok_or("Connect Spotify first.")?;
        let token = self.token_request(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &refresh),
            ("client_id", &account),
        ])?;
        self.accept_token(token)
    }

    fn token_request(&mut self, form: &[(&str, &str)]) -> Result<TokenResponse> {
        if let Some(backoff) = &self.backoff
            && backoff.remaining().is_some()
        {
            return Err(backoff.message.clone());
        }
        let response = self.http()?.post(TOKEN_URL).form(form).send();
        let response = self.network_result(response)?;
        self.check_status(response.status().as_u16(), response.headers(), true)?;
        serde_json::from_slice(&self.response_bytes(response)?)
            .map_err(|_| "Spotify returned an invalid authorization response.".into())
    }

    fn accept_token(&mut self, token: TokenResponse) -> Result<()> {
        if self.stopped() {
            return Ok(());
        }
        if token.access_token.is_empty()
            || !token.token_type.eq_ignore_ascii_case("Bearer")
            || token.expires_in == 0
        {
            return Err("Spotify returned incomplete authorization credentials.".into());
        }
        if let Some(scope) = &token.scope
            && !SCOPES
                .split_whitespace()
                .all(|required| scope.split_whitespace().any(|actual| actual == required))
        {
            self.reconnect_required = true;
            return Err(
                "Spotify playback permissions were not granted. Disconnect and reconnect.".into(),
            );
        }
        if let Some(refresh) = token.refresh_token.filter(|value| !value.is_empty()) {
            // Preserve a rotated refresh token in memory even if persistence fails.
            self.refresh = Some(refresh);
        }
        let refresh = self
            .refresh
            .as_deref()
            .ok_or("Spotify did not return a refresh token. Reconnect.")?;
        set_generic_password(
            SERVICE,
            self.account.as_deref().unwrap(),
            refresh.as_bytes(),
        )
        .map_err(
            |_| "Could not save Spotify credentials in Keychain. Unlock Keychain and retry.",
        )?;
        if self.stopped() {
            return Ok(());
        }
        self.access = Some(token.access_token);
        let lifetime = token.expires_in.min(86400);
        self.expires = Instant::now() + Duration::from_secs(lifetime.saturating_sub(30).max(1));
        Ok(())
    }

    fn defer_retry(&mut self, message: String, delay: Duration) -> String {
        self.backoff = Some(RetryDelay {
            started: Instant::now(),
            delay,
            message: message.clone(),
        });
        message
    }

    fn network_result(&mut self, response: reqwest::Result<Response>) -> Result<Response> {
        response.map_err(|error| {
            // Never expose raw reqwest errors, URLs, response bodies or credentials.
            let message = if error.is_timeout() {
                "Spotify network request timed out. Check your connection."
            } else if error.is_connect() {
                "Could not connect to Spotify (network, DNS or TLS). Check your connection."
            } else {
                "Spotify network request failed. Check your connection."
            };
            self.defer_retry(message.into(), Duration::from_secs(5))
        })
    }

    fn check_status(
        &mut self,
        status: u16,
        headers: &reqwest::header::HeaderMap,
        authorization: bool,
    ) -> Result<()> {
        if (200..300).contains(&status) {
            self.backoff = None;
            return Ok(());
        }
        let mut delay = Duration::from_secs(30);
        let message = match status {
            429 => {
                let seconds = headers
                    .get(RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(60)
                    .max(1);
                delay = Duration::from_secs(seconds);
                "Request limit reached. Waiting for Spotify's Retry-After before trying again."
            }
            400 | 401 if authorization => {
                self.reconnect_required = true;
                self.access = None;
                "Authorization expired or was rejected. Verify the Client ID and redirect URI, then reconnect."
            }
            401 => {
                self.access = None;
                delay = Duration::from_secs(5);
                "Access expired. The next refresh will renew authorization; reconnect if this persists."
            }
            403 => {
                "Access denied. Check that the Spotify account you connected is in this developer app's Users and Access allowlist, and that Premium and playback permissions are valid. A playback device may also restrict controls."
            }
            404 => {
                "No active Spotify device or playback resource. Start a track in Spotify on a device, then refresh."
            }
            411 => {
                "Length Required: the playback request needs a Content-Length header. This is a request-format problem, not an account permission issue."
            }
            500..=599 => "Spotify's server is temporarily unavailable.",
            _ => "Spotify rejected this request. Check the app's account and permissions.",
        };
        let operation = if authorization {
            "authorization"
        } else {
            "API"
        };
        let message = format!("Spotify {operation} request failed (HTTP {status}). {message}");
        if authorization && matches!(status, 400 | 401) {
            // Terminal authorization failures require a new login, not a timer.
            // Do not leave a hidden delay blocking its authorization-code exchange.
            self.backoff = None;
            return Err(message);
        }
        Err(self.defer_retry(message, delay))
    }

    fn build_player_request(
        &mut self,
        method: Method,
        endpoint: &str,
        body: Option<Value>,
    ) -> Result<Request> {
        let access = self.access.clone().ok_or("Connect Spotify first.")?;
        let empty_control = method == Method::PUT || method == Method::POST;
        let mut request = self
            .http()?
            .request(method, format!("{API_URL}{endpoint}"))
            .bearer_auth(access);
        if let Some(body) = body {
            request = request.json(&body);
        } else if empty_control {
            // Controls without a JSON payload use query parameters or no payload.
            // Explicitly frame the empty body: Spotify can reject an absent
            // Content-Length with HTTP 411 even though the payload is empty.
            request = request.header(CONTENT_LENGTH, "0").body("");
        }
        request
            .build()
            .map_err(|_| "Could not build Spotify playback request.".into())
    }

    fn player_request(
        &mut self,
        method: Method,
        endpoint: &str,
        body: Option<Value>,
    ) -> Result<Response> {
        let request = self.build_player_request(method, endpoint, body)?;
        let response = self.http()?.execute(request);
        self.network_result(response)
    }

    fn build_search_request(&mut self, query: &str) -> Result<Request> {
        let query = query.trim();
        if query.is_empty() || query.len() > 1024 || query.chars().any(char::is_control) {
            return Err("Enter a song or artist name (up to 1024 bytes).".into());
        }
        let access = self.access.clone().ok_or("Connect Spotify first.")?;
        self.http()?
            .get("https://api.spotify.com/v1/search")
            .bearer_auth(access)
            .query(&[("q", query), ("type", "track"), ("limit", "10")])
            .build()
            .map_err(|_| "Could not build Spotify search request.".into())
    }

    fn search(&mut self, query: &str) -> Result<()> {
        let request = self.build_search_request(query)?;
        let response = self.http()?.execute(request);
        let response = self.network_result(response)?;
        self.check_status(response.status().as_u16(), response.headers(), false)?;
        let tracks = parse_tracks(&self.response_bytes(response)?)?;
        self.emit(Event::SearchResults {
            query: query.trim().into(),
            tracks,
        });
        Ok(())
    }

    fn response_bytes(&mut self, response: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        response
            .take(MAX_BODY + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| {
                // Receiving headers does not mean the network operation finished.
                // Body I/O failures need the same bounded retry as send failures.
                self.defer_retry(
                    "Could not read Spotify response. Check your connection.".into(),
                    Duration::from_secs(5),
                )
            })?;
        if bytes.len() as u64 > MAX_BODY {
            return Err("Spotify response exceeded the size limit.".into());
        }
        Ok(bytes)
    }

    fn playback(&mut self) -> Result<()> {
        if self.stopped() {
            return Ok(());
        }
        // Without additional_types, Spotify reports podcast episodes as item: null.
        let response = self.player_request(Method::GET, "?additional_types=track,episode", None)?;
        let status = response.status().as_u16();
        self.check_status(status, response.headers(), false)?;
        let body = if status == 204 {
            Vec::new()
        } else {
            self.response_bytes(response)?
        };
        self.emit(Event::Playback(parse_playback(status, &body)?));
        Ok(())
    }
}

// Deliberately not Debug/Clone: credentials must never enter UI events or logs.
#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    token_type: String,
    expires_in: u64,
    refresh_token: Option<String>,
    scope: Option<String>,
}

fn valid_track_uri(uri: &str) -> bool {
    uri.strip_prefix("spotify:track:")
        .is_some_and(|id| id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

fn parse_tracks(body: &[u8]) -> Result<Vec<Track>> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| "Spotify returned invalid search data.")?;
    let items = value["tracks"]["items"]
        .as_array()
        .ok_or("Spotify returned invalid search data.")?;
    Ok(items
        .iter()
        .take(10)
        .filter_map(|item| {
            let uri = item["uri"].as_str().filter(|uri| valid_track_uri(uri))?;
            let title = item["name"]
                .as_str()
                .filter(|title| !title.trim().is_empty())?;
            Some(Track {
                uri: uri.into(),
                title: title.into(),
                artist: item["artists"]
                    .as_array()
                    .map(|artists| {
                        artists
                            .iter()
                            .filter_map(|artist| artist["name"].as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default(),
                duration_ms: item["duration_ms"].as_u64().unwrap_or(0),
                playable: item["is_playable"].as_bool() != Some(false)
                    && item["is_local"].as_bool() != Some(true)
                    && item["restrictions"]["reason"].is_null(),
            })
        })
        .collect())
}

fn parse_playback(status: u16, body: &[u8]) -> Result<Option<Playback>> {
    if status == 204 {
        return Ok(None);
    }
    if status != 200 {
        return Err("Unexpected Spotify playback response.".into());
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|_| "Spotify returned invalid playback data.")?;
    if !value.is_object() {
        return Err("Spotify returned invalid playback data.".into());
    }
    let item = &value["item"];
    if item.is_null() {
        return Ok(None);
    }
    if !item.is_object() {
        return Err("Spotify returned invalid track data.".into());
    }
    let device = &value["device"];
    let artist = item["artists"]
        .as_array()
        .map(|artists| {
            artists
                .iter()
                .filter_map(|artist| artist["name"].as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|artist| !artist.is_empty())
        .unwrap_or_else(|| item["show"]["name"].as_str().unwrap_or("").to_owned());
    let track_url = item["external_urls"]["spotify"].as_str().and_then(|raw| {
        let url = Url::parse(raw).ok()?;
        (url.scheme() == "https"
            && url.host_str() == Some("open.spotify.com")
            && url.username().is_empty()
            && url.password().is_none())
        .then(|| url.to_string())
    });
    let duration_ms = item["duration_ms"].as_u64().unwrap_or(0);
    Ok(Some(Playback {
        title: item["name"].as_str().unwrap_or("Unknown track").to_owned(),
        artist,
        playing: value["is_playing"].as_bool().unwrap_or(false),
        progress_ms: value["progress_ms"].as_u64().unwrap_or(0).min(duration_ms),
        duration_ms,
        volume: if device["supports_volume"].as_bool() == Some(false) {
            None
        } else {
            device["volume_percent"]
                .as_u64()
                .filter(|v| *v <= 100)
                .map(|v| v as u8)
        },
        device: device["name"]
            .as_str()
            .unwrap_or("Unknown device")
            .to_owned(),
        can_control: device.is_object() && device["is_restricted"].as_bool() == Some(false),
        track_url,
    }))
}

fn random_secret() -> Result<String> {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut bytes)
        .map_err(|_| "Could not generate secure Spotify login credentials.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

fn open_browser(url: &str, shutdown: &AtomicBool) -> Result<()> {
    let mut child = ProcessCommand::new("/usr/bin/open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not open Spotify login in the default browser.")?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(_)) | Err(_) => {
                return Err("Could not open Spotify login in the default browser.".into());
            }
            Ok(None) => {}
        }
        if shutdown.load(Ordering::Acquire) || start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Opening the Spotify login was cancelled or timed out.".into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

#[derive(Debug, PartialEq)]
enum Callback {
    Code(String),
    Denied,
}

fn validate_callback(headers: &str, expected_state: &str) -> Result<Callback> {
    let line = headers.lines().next().ok_or("Invalid callback.")?;
    let parts: Vec<_> = line.split_whitespace().collect();
    if parts.len() != 3 || parts[0] != "GET" || !matches!(parts[2], "HTTP/1.1" | "HTTP/1.0") {
        return Err("Invalid callback method.".into());
    }
    // Accept origin-form requests only, with the exact unnormalized path.
    let (path, query) = parts[1].split_once('?').ok_or("Invalid callback path.")?;
    if path != "/callback" || query.contains('#') {
        return Err("Invalid callback path.".into());
    }
    let params: Vec<_> = url::form_urlencoded::parse(query.as_bytes()).collect();
    let single = |name: &str| -> Option<&str> {
        let mut matches = params.iter().filter(|(key, _)| key == name);
        let value = matches.next()?.1.as_ref();
        if matches.next().is_some() {
            None
        } else {
            Some(value)
        }
    };
    if single("state") != Some(expected_state) {
        return Err("Invalid callback state.".into());
    }
    let code = single("code");
    let error = single("error");
    match (code, error) {
        (None, Some(_)) if !params.iter().any(|(key, _)| key == "code") => Ok(Callback::Denied),
        (Some(code), None) if !code.is_empty() && !params.iter().any(|(key, _)| key == "error") => {
            Ok(Callback::Code(code.to_owned()))
        }
        _ => Err("Invalid callback parameters.".into()),
    }
}

fn read_callback(stream: &mut TcpStream, state: &str, shutdown: &AtomicBool) -> Result<Callback> {
    stream
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(|_| "Callback unavailable.")?;
    stream
        .set_write_timeout(Some(Duration::from_millis(100)))
        .map_err(|_| "Callback unavailable.")?;
    let deadline = Instant::now() + Duration::from_secs(1);
    let mut headers = Vec::new();
    let mut chunk = [0u8; 512];
    while Instant::now() < deadline && !shutdown.load(Ordering::Acquire) {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(size) => {
                headers.extend_from_slice(&chunk[..size]);
                if headers.len() > 8192 {
                    return Err("Callback headers too large.".into());
                }
                if let Some(end) = headers.windows(4).position(|window| window == b"\r\n\r\n") {
                    let headers = std::str::from_utf8(&headers[..end])
                        .map_err(|_| "Invalid callback encoding.")?;
                    return validate_callback(headers, state);
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    Err("Callback incomplete or timed out.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_rfc7636_vector() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let secret = random_secret().unwrap();
        assert_eq!(secret.len(), 43);
        assert!(!secret.contains('='));
    }

    #[test]
    fn callback_validates_state_method_path_and_denial() {
        assert_eq!(
            validate_callback("GET /callback?state=s&code=abc%2Bdef HTTP/1.1", "s").unwrap(),
            Callback::Code("abc+def".into())
        );
        assert_eq!(
            validate_callback("GET /callback?error=access_denied&state=s HTTP/1.1", "s").unwrap(),
            Callback::Denied
        );
        for request in [
            "GET /callback?code=abc&state=wrong HTTP/1.1",
            "GET /callback?error=access_denied&state=wrong HTTP/1.1",
            "GET /other?code=abc&state=s HTTP/1.1",
            "POST /callback?code=abc&state=s HTTP/1.1",
            "GET /callback?code=abc&state=s&state=s HTTP/1.1",
            "GET /callback?code=abc&state=s&error=denied HTTP/1.1",
            "GET /callback?code=abc&code=def&state=s HTTP/1.1",
            "GET http://127.0.0.1:43821/callback?code=abc&state=s HTTP/1.1",
            "GET /x/../callback?code=abc&state=s HTTP/1.1",
        ] {
            assert!(validate_callback(request, "s").is_err(), "{request}");
        }
    }

    #[test]
    fn callback_loopback_fixture_and_header_limit() {
        for (request, valid) in [
            (
                "GET /callback?state=s&code=fixture HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_owned(),
                true,
            ),
            (
                format!(
                    "GET /callback?state=s&code=fixture HTTP/1.1\r\nX: {}\r\n\r\n",
                    "a".repeat(9000)
                ),
                false,
            ),
        ] {
            let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
            let addr = listener.local_addr().unwrap();
            let client = thread::spawn(move || {
                let mut stream = TcpStream::connect(addr).unwrap();
                let _ = stream.write_all(request.as_bytes());
            });
            let (mut stream, _) = listener.accept().unwrap();
            assert_eq!(
                read_callback(&mut stream, "s", &AtomicBool::new(false)).is_ok(),
                valid
            );
            client.join().unwrap();
        }
    }

    #[test]
    fn callback_read_is_cancellable_and_has_a_total_deadline() {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        // Keep the sender alive without finishing its headers (a slow local client).
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        client.write_all(b"GET /callback?").unwrap();
        let start = Instant::now();
        assert!(read_callback(&mut server, "s", &AtomicBool::new(false)).is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
        let start = Instant::now();
        assert!(read_callback(&mut server, "s", &AtomicBool::new(true)).is_err());
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn playback_empty_null_track_and_device() {
        assert!(parse_playback(204, b"").unwrap().is_none());
        assert!(
            parse_playback(200, br#"{"item":null,"is_playing":false}"#)
                .unwrap()
                .is_none()
        );
        assert!(parse_playback(200, b"not json").is_err());
        assert!(parse_playback(200, b"null").is_err());
        assert!(parse_playback(200, br#"{"item":"bad"}"#).is_err());
        let data = serde_json::json!({
            "item": {"name":"Track", "artists":[{"name":"A"},{"name":"B"}], "duration_ms":10000,
                "external_urls":{"spotify":"https://open.spotify.com/track/example"}},
            "is_playing":true, "progress_ms":3000,
            "device":{"name":"Web Player", "is_restricted":false, "volume_percent":55, "supports_volume":true}
        });
        let playback = parse_playback(200, &serde_json::to_vec(&data).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(playback.artist, "A, B");
        assert_eq!(playback.volume, Some(55));
        assert_eq!(playback.progress_ms, 3000);
        assert!(playback.can_control && playback.playing && playback.track_url.is_some());
        let mut restricted = data;
        restricted["device"]["is_restricted"] = Value::Bool(true);
        restricted["device"]["supports_volume"] = Value::Bool(false);
        restricted["item"]["external_urls"]["spotify"] = Value::String("file:///secret".into());
        restricted["progress_ms"] = Value::Null;
        let playback = parse_playback(200, &serde_json::to_vec(&restricted).unwrap())
            .unwrap()
            .unwrap();
        assert!(!playback.can_control);
        assert_eq!(playback.volume, None);
        assert_eq!(playback.track_url, None);
        assert_eq!(playback.progress_ms, 0);
    }

    #[test]
    fn isolated_commands_never_start_worker() {
        let spotify = Spotify::new(true);
        for command in [
            Command::Connect {
                client_id: "a".repeat(32),
            },
            Command::Restore {
                client_id: "a".repeat(32),
            },
            Command::Refresh,
            Command::Search {
                query: "fixture".into(),
            },
            Command::PlayTrack {
                uri: "spotify:track:4iV5W9uYEdYUVa79Axb7Rh".into(),
            },
            Command::Disconnect {
                client_id: "a".repeat(32),
            },
        ] {
            assert!(spotify.send(command).is_err());
        }
        assert!(spotify.sender.lock().unwrap().is_none());
        assert!(spotify.drain().is_empty());
        assert!(valid_client_id(&"a".repeat(32)));
        assert!(!valid_client_id("invalid"));
    }

    #[test]
    fn playback_controls_send_correct_body_length_on_the_wire() {
        let mut worker = Worker::new(
            Arc::new(Mutex::new(VecDeque::new())),
            Arc::new(AtomicBool::new(false)),
        );
        worker.access = Some("local-fixture-token".into());
        worker.client = Some(
            Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap(),
        );
        for (method, endpoint, body) in [
            (Method::PUT, "/pause", None),
            (Method::PUT, "/play", None),
            (
                Method::PUT,
                "/play",
                Some(serde_json::json!({"uris": ["spotify:track:4iV5W9uYEdYUVa79Axb7Rh"]})),
            ),
            (Method::POST, "/next", None),
            (Method::POST, "/previous", None),
            (Method::PUT, "/volume?volume_percent=50", None),
            (Method::PUT, "/seek?position_ms=15000", None),
            (Method::GET, "", None),
        ] {
            let expected_body = body
                .as_ref()
                .map(|value| serde_json::to_vec(value).unwrap())
                .unwrap_or_default();
            let mut request = worker
                .build_player_request(method.clone(), endpoint, body)
                .unwrap();
            let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
            listener.set_nonblocking(true).unwrap();
            // Build the actual production request; redirect only this test's URL
            // to loopback. Never use a Spotify token, Keychain or external service.
            *request.url_mut() = Url::parse(&format!(
                "http://{}{endpoint}",
                listener.local_addr().unwrap()
            ))
            .unwrap();
            let server = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "local HTTP fixture timed out");
                            thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("local fixture: {error}"),
                    }
                };
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    bytes.push(byte[0]);
                    assert!(bytes.len() < 8192);
                }
                let headers = String::from_utf8(bytes).unwrap().to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"));
                let framed = if headers.starts_with("get ") {
                    length.is_none()
                } else {
                    length.and_then(|v| v.trim().parse::<usize>().ok()) == Some(expected_body.len())
                };
                if framed {
                    let mut body = vec![0; expected_body.len()];
                    stream.read_exact(&mut body).unwrap();
                    assert_eq!(body, expected_body);
                }
                let status = if framed {
                    "204 No Content"
                } else {
                    "411 Length Required"
                };
                write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
            });
            let response = worker.http().unwrap().execute(request).unwrap();
            server.join().unwrap();
            assert_eq!(
                response.status().as_u16(),
                204,
                "{method} {endpoint} lacks correct body framing"
            );
        }
    }

    #[test]
    fn track_search_encodes_queries_and_filters_invalid_results() {
        let mut worker = offline_worker();
        worker.access = Some("local-fixture-token".into());
        let request = worker
            .build_search_request("  दिल & coffee / रात  ")
            .unwrap();
        assert_eq!(request.url().host_str(), Some("api.spotify.com"));
        assert_eq!(request.url().path(), "/v1/search");
        assert_eq!(request.method(), Method::GET);
        assert_eq!(
            request.url().query_pairs().collect::<Vec<_>>(),
            vec![
                ("q".into(), "दिल & coffee / रात".into()),
                ("type".into(), "track".into()),
                ("limit".into(), "10".into())
            ]
        );
        for query in [" ", "bad\0query", &"a".repeat(1025)] {
            assert!(worker.build_search_request(query).is_err());
        }
        let uri = "spotify:track:4iV5W9uYEdYUVa79Axb7Rh";
        assert!(valid_track_uri(uri));
        assert!(!valid_track_uri("spotify:album:4iV5W9uYEdYUVa79Axb7Rh"));
        let body = serde_json::json!({"tracks": {"items": [
            null, {"name": "Missing URI"}, {"uri": "spotify:track:invalid", "name": "Invalid"},
            {"uri": uri, "name": "Coffee fixture", "artists": [{"name": "Test artist"}], "duration_ms": 180000},
            {"uri": uri, "name": "Restricted", "restrictions": {"reason": "market"}}
        ]}});
        let tracks = parse_tracks(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].uri, uri);
        assert_eq!(tracks[0].title, "Coffee fixture");
        assert_eq!(tracks[0].artist, "Test artist");
        assert_eq!(tracks[0].duration_ms, 180000);
        assert!(tracks[0].playable);
        assert!(!tracks[1].playable);
        assert!(
            parse_tracks(br#"{"tracks":{"items":[]}}"#)
                .unwrap()
                .is_empty()
        );
        assert!(parse_tracks(br#"{"tracks":null}"#).is_err());
    }

    fn offline_worker() -> Worker {
        Worker::new(
            Arc::new(Mutex::new(VecDeque::new())),
            Arc::new(AtomicBool::new(false)),
        )
    }

    #[test]
    fn body_io_failures_retry_after_successful_token_and_playback_headers() {
        struct InterruptedBody {
            prefix_sent: bool,
            kind: std::io::ErrorKind,
        }
        impl Read for InterruptedBody {
            fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
                if bytes.is_empty() {
                    return Ok(0);
                }
                if !self.prefix_sent {
                    self.prefix_sent = true;
                    bytes[0] = b'{';
                    return Ok(1);
                }
                Err(std::io::Error::new(self.kind, "SECRET_BODY_ERROR"))
            }
        }
        for authorization in [true, false] {
            for kind in [
                std::io::ErrorKind::TimedOut,
                std::io::ErrorKind::UnexpectedEof,
            ] {
                let mut worker = offline_worker();
                worker
                    .check_status(200, &reqwest::header::HeaderMap::new(), authorization)
                    .unwrap();
                assert!(worker.backoff.is_none());
                let message = worker
                    .response_bytes(InterruptedBody {
                        prefix_sent: false,
                        kind,
                    })
                    .unwrap_err();
                assert!(!message.contains("SECRET"));
                let retry = worker.backoff.as_ref().unwrap();
                assert_eq!(retry.delay, Duration::from_secs(5));
                assert!(retry.remaining().is_some());
                assert_eq!(retry.message, message);
                assert!(!worker.reconnect_required);
                assert!(worker.client.is_none());
            }
        }
    }

    #[test]
    fn oversized_and_malformed_bodies_do_not_become_network_retries() {
        let mut worker = offline_worker();
        let oversized = std::io::repeat(b'x').take(MAX_BODY + 1);
        assert!(
            worker
                .response_bytes(oversized)
                .unwrap_err()
                .contains("size limit")
        );
        assert!(worker.backoff.is_none());
        let malformed = worker.response_bytes(&b"not json"[..]).unwrap();
        assert!(serde_json::from_slice::<TokenResponse>(&malformed).is_err());
        assert!(parse_playback(200, &malformed).is_err());
        assert!(worker.backoff.is_none());
        assert!(worker.client.is_none());
    }

    #[test]
    fn terminal_authorization_failure_does_not_delay_explicit_reauthorization() {
        for status in [400, 401] {
            let mut worker = offline_worker();
            worker.access = Some("fixture-access".into());
            worker.defer_retry("previous failure".into(), Duration::from_secs(30));
            let error = worker
                .check_status(status, &reqwest::header::HeaderMap::new(), true)
                .unwrap_err();
            assert!(error.contains(&format!("HTTP {status}")));
            assert!(worker.reconnect_required);
            assert!(worker.access.is_none());
            assert!(worker.backoff.is_none());
            // Account preparation is the no-I/O portion of explicit login. Its
            // subsequent token exchange must not hit the old backoff gate.
            worker.prepare_account("a".repeat(32), true).unwrap();
            assert!(!worker.reconnect_required);
            assert!(worker.backoff.is_none());
            assert!(worker.client.is_none());
        }
    }

    #[test]
    fn reauthorization_preserves_real_retry_delays() {
        for status in [429, 503] {
            let mut worker = offline_worker();
            let mut headers = reqwest::header::HeaderMap::new();
            headers.insert(RETRY_AFTER, "120".parse().unwrap());
            let original = worker.check_status(status, &headers, true).unwrap_err();
            worker.prepare_account("a".repeat(32), true).unwrap();
            assert!(!worker.reconnect_required);
            // This returns at the actual token-request gate, before HTTP setup.
            assert!(
                worker
                    .token_request(&[])
                    .is_err_and(|error| error == original)
            );
            assert!(worker.client.is_none());
        }
        let mut worker = offline_worker();
        worker.defer_retry("network fixture".into(), Duration::from_secs(5));
        worker.prepare_account("a".repeat(32), true).unwrap();
        assert!(
            worker
                .token_request(&[])
                .is_err_and(|error| error == "network fixture")
        );
        assert!(worker.client.is_none());
    }

    #[test]
    fn cancellation_during_token_exchange_prevents_acceptance_and_success_effects() {
        for exchange_succeeds in [true, false] {
            let controller = Spotify::new(false);
            let (tx, commands) = mpsc::sync_channel(16);
            // Preinstall a fixture queue: actual send cannot start an I/O worker.
            *controller.sender.lock().unwrap() = Some(tx);
            let mut worker = Worker::new(controller.events.clone(), controller.shutdown.clone());
            worker.access = Some("old-fixture-access".into());
            worker.refresh = Some("old-fixture-refresh".into());
            // Deliberately no account: cancellation cannot touch Keychain; if
            // acceptance regresses, its account unwrap fails before any Keychain
            // call. The retained-account deletion case is tested below separately.
            let (release, blocked) = mpsc::sync_channel(0);
            let response = thread::spawn(move || {
                blocked.recv_timeout(Duration::from_secs(3)).unwrap();
                if exchange_succeeds {
                    Ok(TokenResponse {
                        access_token: "new-fixture-access".into(),
                        token_type: "Bearer".into(),
                        expires_in: 3600,
                        refresh_token: Some("new-fixture-refresh".into()),
                        scope: None,
                    })
                } else {
                    Err("fixture exchange failed".into())
                }
            });
            controller
                .send(Command::Disconnect {
                    client_id: String::new(),
                })
                .unwrap();
            release.send(()).unwrap();
            worker
                .finish_authorization(response.join().unwrap(), &commands)
                .unwrap();
            assert!(worker.access.is_none());
            assert!(worker.refresh.is_none());
            assert!(worker.account.is_none());
            assert!(worker.client.is_none());
            assert!(matches!(
                controller.drain().as_slice(),
                [Event::Stopped, Event::Disconnected { removed: true }]
            ));
        }
    }

    #[test]
    fn shutdown_during_token_exchange_has_no_success_effects() {
        let mut worker = offline_worker();
        worker.account = Some("a".repeat(32));
        worker.shutdown.store(true, Ordering::Release);
        let (_tx, commands) = mpsc::sync_channel(1);
        worker
            .finish_authorization(
                Ok(TokenResponse {
                    access_token: "fixture-access".into(),
                    token_type: "Bearer".into(),
                    expires_in: 3600,
                    refresh_token: Some("fixture-refresh".into()),
                    scope: None,
                }),
                &commands,
            )
            .unwrap();
        assert!(worker.access.is_none());
        assert!(worker.refresh.is_none());
        assert!(worker.client.is_none());
        assert!(worker.events.lock().unwrap().is_empty());
    }

    #[test]
    fn failed_credential_deletion_stops_authority_and_remains_retryable() {
        let mut worker = offline_worker();
        let account = "a".repeat(32);
        worker.account = Some(account.clone());
        worker.access = Some("fixture-access".into());
        worker.refresh = Some("fixture-refresh".into());
        let events = worker.events.clone();
        let error = worker
            .disconnect_with(|requested| {
                assert_eq!(requested, account);
                assert!(matches!(
                    events.lock().unwrap().back(),
                    Some(Event::Stopped)
                ));
                Err("fixture deletion failure".into())
            })
            .unwrap_err();
        assert_eq!(error, "fixture deletion failure");
        assert!(worker.access.is_none());
        assert!(worker.refresh.is_none());
        assert!(worker.reconnect_required);
        assert_eq!(worker.account.as_deref(), Some(account.as_str()));
        assert!(matches!(
            events
                .lock()
                .unwrap()
                .drain(..)
                .collect::<Vec<_>>()
                .as_slice(),
            [Event::Stopped]
        ));
        let (_tx, commands) = mpsc::sync_channel(1);
        assert!(worker.handle(Command::Refresh, &commands).is_err());
        worker
            .disconnect_with(|requested| {
                assert_eq!(requested, account);
                Ok(())
            })
            .unwrap();
        assert!(worker.account.is_none());
        assert!(matches!(
            events
                .lock()
                .unwrap()
                .drain(..)
                .collect::<Vec<_>>()
                .as_slice(),
            [Event::Stopped, Event::Disconnected { removed: true }]
        ));
        assert!(worker.client.is_none());
    }

    #[test]
    fn rate_limit_defers_polls_and_errors_never_include_response_secrets() {
        let mut worker = Worker::new(
            Arc::new(Mutex::new(VecDeque::new())),
            Arc::new(AtomicBool::new(false)),
        );
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(RETRY_AFTER, "120".parse().unwrap());
        assert!(
            worker
                .check_status(429, &headers, false)
                .unwrap_err()
                .contains("HTTP 429")
        );
        assert_eq!(
            worker.backoff.as_ref().unwrap().delay,
            Duration::from_secs(120)
        );
        worker.account = Some("a".repeat(32));
        worker.refresh = Some("TEST_SECRET_MUST_NOT_LEAK".into());
        let (_, rx) = mpsc::sync_channel(1);
        assert!(
            worker
                .handle(Command::Refresh, &rx)
                .unwrap_err()
                .contains("HTTP 429")
        );
        assert!(worker.client.is_none());
        let error = worker.handle(Command::Next, &rx).unwrap_err();
        assert!(!error.contains("TEST_SECRET"));
        assert!(worker.client.is_none());
        // The five-second UI poll used to replace these actionable failures with
        // a generic rate-limit message. Repeated polls must preserve their cause.
        for status in [403, 404, 411, 503] {
            let original = worker.check_status(status, &headers, false).unwrap_err();
            assert!(original.contains(&format!("HTTP {status}")));
            assert!(!original.contains("Request limit"));
            if status == 411 {
                assert!(original.contains("Content-Length"));
                assert!(!original.contains("Check the app's account"));
            }
            assert_eq!(worker.handle(Command::Refresh, &rx).unwrap_err(), original);
            assert_eq!(worker.handle(Command::Next, &rx).unwrap_err(), original);
            assert!(worker.client.is_none());
        }
        worker.check_status(200, &headers, false).unwrap();
        assert!(worker.backoff.is_none());
        worker.reconnect_required = true;
        assert!(
            worker
                .handle(Command::Next, &rx)
                .unwrap_err()
                .contains("reconnect")
        );
        worker.refresh = None;
        assert!(
            worker
                .handle(Command::Refresh, &rx)
                .unwrap_err()
                .contains("Connect Spotify")
        );
    }
}
