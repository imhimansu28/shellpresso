//! Local TCP listener discovery. No shell commands, network probes or elevated privileges.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    io::{Read, Seek},
    net::IpAddr,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub pid: i32,
    started: (u64, u64),
}

#[derive(Clone, Debug)]
pub struct Root {
    pub identity: Identity,
    pub tab: String,
}

#[derive(Clone, Debug)]
pub struct Listener {
    pub identity: Identity,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub ipv6: bool,
    pub cwd: Option<String>,
    pub tab: Option<String>,
    pub stoppable: bool,
}

impl Listener {
    pub fn matches(&self, query: &str) -> bool {
        let text = format!(
            "{} {} {} {}",
            self.name,
            self.identity.pid,
            self.address,
            self.cwd.as_deref().unwrap_or_default()
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|word| text.contains(&word.to_lowercase()))
    }

    /// Only loopback and wildcard listeners have a safe localhost browser target.
    pub fn http_url(&self) -> Option<String> {
        let host = self.address.rsplit_once(':')?.0;
        let ip = if host == "*" {
            if self.ipv6 { "::1" } else { "127.0.0.1" }
                .parse::<IpAddr>()
                .ok()?
        } else {
            host.trim_matches(['[', ']']).parse::<IpAddr>().ok()?
        };
        if !ip.is_loopback() && !ip.is_unspecified() {
            return None;
        }
        let host = match ip {
            IpAddr::V4(ip) => {
                if ip.is_unspecified() {
                    "127.0.0.1".into()
                } else {
                    ip.to_string()
                }
            }
            IpAddr::V6(ip) => format!(
                "[{}]",
                if ip.is_unspecified() {
                    "::1".into()
                } else {
                    ip.to_string()
                }
            ),
        };
        Some(format!("http://{host}:{}/", self.port))
    }
}

struct Process {
    identity: Identity,
    parent: i32,
    uid: u32,
}

fn process(pid: i32) -> Option<Process> {
    if pid <= 0 {
        return None;
    }
    // libproc writes a fixed-size, plain C struct; reject partial results.
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    if info.pbi_pid != pid as u32 {
        return None;
    }
    Some(Process {
        identity: Identity {
            pid,
            started: (info.pbi_start_tvsec, info.pbi_start_tvusec),
        },
        parent: info.pbi_ppid as i32,
        uid: info.pbi_uid,
    })
}

pub fn identity(pid: i32) -> Option<Identity> {
    process(pid).map(|p| p.identity)
}

fn cwd(pid: i32) -> Option<String> {
    let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::uninit();
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let read = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    if read != size {
        return None;
    }
    let info = unsafe { info.assume_init() };
    let bytes: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .into_iter()
        .flatten()
        .take_while(|&c| c != 0)
        .map(|c| c as u8)
        .collect();
    let path = String::from_utf8_lossy(&bytes);
    (!path.is_empty()).then(|| display_text(&path))
}

fn display_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '�' } else { c })
        .take(1024)
        .collect()
}

fn ancestry(id: Identity) -> Vec<Identity> {
    let mut chain = Vec::new();
    let mut next = id.pid;
    for _ in 0..128 {
        let Some(p) = process(next) else {
            break;
        };
        if (chain.is_empty() && p.identity != id) || chain.contains(&p.identity) {
            break;
        }
        if chain
            .last()
            .is_some_and(|child: &Identity| p.identity.started > child.started)
        {
            break; // A parent PID was reused while the chain was being read.
        }
        chain.push(p.identity);
        if p.parent <= 1 {
            break;
        }
        next = p.parent;
    }
    chain
}

pub fn session_identity(pid: i32, published_micros: u64) -> Option<Identity> {
    if pid <= 1 {
        return None;
    }
    let p = process(pid)?;
    let app = identity(std::process::id() as i32)?;
    // login(1) can reparent a macOS terminal shell to launchd. Its private bridge,
    // not app ancestry, identifies the session root. Reject stale/reused PIDs.
    let started = p
        .identity
        .started
        .0
        .checked_mul(1_000_000)?
        .checked_add(p.identity.started.1)?;
    (p.uid == unsafe { libc::geteuid() }
        && started <= published_micros
        && !ancestry(app).contains(&p.identity))
    .then_some(p.identity)
}

fn owner(id: Identity, roots: &[Root]) -> Option<&Root> {
    let chain = ancestry(id);
    chain
        .iter()
        .find_map(|ancestor| roots.iter().find(|root| root.identity == *ancestor))
}

fn can_stop(id: Identity, roots: &[Root]) -> bool {
    if id.pid <= 1 || roots.iter().any(|root| root.identity == id) {
        return false;
    }
    let Some(app) = identity(std::process::id() as i32) else {
        return false;
    };
    if ancestry(app).contains(&id) {
        return false;
    }
    let Some(p) = process(id.pid) else {
        return false;
    };
    p.identity == id && p.uid == unsafe { libc::geteuid() } && owner(id, roots).is_some()
}

#[derive(Debug, PartialEq, Eq)]
struct Socket {
    pid: i32,
    name: String,
    address: String,
    port: u16,
    ipv6: bool,
}

fn parse(bytes: &[u8]) -> Vec<Socket> {
    let mut rows = Vec::new();
    let (mut pid, mut name, mut ipv6) = (0, String::new(), false);
    let mut seen = HashSet::new();
    for field in bytes.split(|&b| b == 0) {
        // lsof terminates process/file sets with newline even in NUL mode.
        let field = field.strip_prefix(b"\n").unwrap_or(field);
        let Some((&tag, value)) = field.split_first() else {
            continue;
        };
        let value = String::from_utf8_lossy(value);
        match tag {
            b'p' => {
                pid = value.parse::<i32>().unwrap_or(0);
                name.clear();
                ipv6 = false;
            }
            b'c' => name = display_text(&value),
            b'f' => ipv6 = false,
            b't' => ipv6 = value == "IPv6",
            b'n' if pid > 0 => {
                let Some((host, port)) = value.rsplit_once(':') else {
                    continue;
                };
                let Ok(port) = port.parse::<u16>() else {
                    continue;
                };
                let host = host.trim_matches(['[', ']']);
                let numeric_host = match host.split_once('%') {
                    Some((ip, scope))
                        if !scope.is_empty()
                            && scope
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b)) =>
                    {
                        ip
                    }
                    _ => host,
                };
                if port == 0 || (host != "*" && numeric_host.parse::<IpAddr>().is_err()) {
                    continue;
                }
                if seen.insert((pid, value.to_string(), ipv6)) {
                    rows.push(Socket {
                        pid,
                        name: name.clone(),
                        address: value.into_owned(),
                        port,
                        ipv6,
                    });
                }
            }
            _ => {}
        }
    }
    rows.sort_by(|a, b| {
        (a.port, a.pid, &a.address, a.ipv6).cmp(&(b.port, b.pid, &b.address, b.ipv6))
    });
    rows
}

fn listeners(only_pid: Option<i32>) -> Result<Vec<Socket>> {
    // Private files avoid pipe deadlocks; bound both runtime and output. We only
    // terminate our own lsof child on timeout, never a discovered process.
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut command = Command::new("/usr/sbin/lsof");
    command.args(["-nP", "-a", "-iTCP", "-sTCP:LISTEN", "-F0pcftn"]);
    command.args(["-u", &unsafe { libc::geteuid() }.to_string()]);
    if let Some(pid) = only_pid {
        command.args(["-p", &pid.to_string()]);
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()
        .context("Could not start macOS lsof")?;
    let started = Instant::now();
    let result = (|| -> Result<std::process::ExitStatus> {
        loop {
            ensure!(
                stdout.metadata()?.len() <= 2 * 1024 * 1024
                    && stderr.metadata()?.len() <= 64 * 1024,
                "Port scan output exceeded its safety limit"
            );
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            ensure!(
                started.elapsed() < Duration::from_secs(3),
                "Port scan timed out; try Refresh"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let status = result?;
    stdout.rewind()?;
    stderr.rewind()?;
    let mut bytes = Vec::new();
    stdout.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 2 * 1024 * 1024,
        "Port scan output exceeded its safety limit"
    );
    let mut errors = String::new();
    stderr.take(4096).read_to_string(&mut errors)?;
    ensure!(
        errors.trim().is_empty()
            && (status.success() || (status.code() == Some(1) && bytes.is_empty())),
        "macOS could not complete the port scan; access may be restricted"
    );
    Ok(parse(&bytes))
}

pub fn scan(roots: &[Root]) -> Result<Vec<Listener>> {
    let sockets = listeners(None)?;
    ensure!(
        sockets.len() <= 1024,
        "Too many listeners to display safely (limit 1024)"
    );
    let mut rows = Vec::new();
    for socket in sockets {
        let Some(id) = identity(socket.pid) else {
            continue;
        };
        let cwd = cwd(socket.pid);
        let tab = owner(id, roots).map(|r| r.tab.clone());
        if identity(socket.pid) != Some(id) {
            continue;
        }
        rows.push(Listener {
            identity: id,
            name: socket.name,
            address: socket.address,
            port: socket.port,
            ipv6: socket.ipv6,
            cwd,
            tab,
            stoppable: can_stop(id, roots),
        });
    }
    Ok(rows)
}

pub fn terminate(row: &Listener, roots: &[Root]) -> Result<()> {
    ensure!(
        can_stop(row.identity, roots),
        "Process changed or is not a child of an open terminal tab; refresh first"
    );
    let listening = listeners(Some(row.identity.pid))?
        .iter()
        .any(|s| s.port == row.port && s.address == row.address && s.ipv6 == row.ipv6);
    ensure!(
        listening,
        "This process no longer owns that listener; refresh first"
    );
    // Recheck after lsof and immediately before signalling. macOS has no pidfd:
    // this minimizes, but cannot eliminate, the PID-reuse race with kill(2).
    ensure!(
        can_stop(row.identity, roots),
        "Process identity changed; no signal sent"
    );
    if unsafe { libc::kill(row.identity.pid, libc::SIGTERM) } != 0 {
        bail!(
            "Could not send SIGTERM: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nul_fields_deduplicate_and_validate_addresses() {
        let rows = parse(b"p12\0cnode worker\0\nf4\0tIPv4\0n127.0.0.1:3000\0\nf5\0tIPv4\0n127.0.0.1:3000\0\nf6\0tIPv6\0n[::1]:8080\0\np13\0cpython\0\nf7\0tIPv6\0n*:3000\0\nf8\0tIPv4\0nexample.com:80\0\nf9\0n*:70000\0\npbad\0cbad\0\nf1\0n*:80\0\n");
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[0].pid, rows[0].port, rows[0].ipv6), (12, 3000, false));
        assert_eq!(rows[0].name, "node worker");
        assert!(rows[1].ipv6);
        assert_eq!(rows[2].address, "[::1]:8080");
        let scoped = parse(b"p12\0cserver\0\nf4\0tIPv6\0n[fe80::1%lo0]:8080\0\n");
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].address, "[fe80::1%lo0]:8080");
    }

    #[test]
    fn localhost_urls_and_filter_never_invent_remote_targets() {
        let mut row = Listener {
            identity: identity(std::process::id() as i32).unwrap(),
            name: "NÖDE".into(),
            address: "*:3000".into(),
            port: 3000,
            ipv6: false,
            cwd: Some("/work/project".into()),
            tab: None,
            stoppable: false,
        };
        assert!(row.matches("nöde project 3000"));
        assert!(!row.matches("postgres"));
        assert_eq!(row.http_url().as_deref(), Some("http://127.0.0.1:3000/"));
        row.ipv6 = true;
        assert_eq!(row.http_url().as_deref(), Some("http://[::1]:3000/"));
        row.address = "[::1]:3000".into();
        assert_eq!(row.http_url().as_deref(), Some("http://[::1]:3000/"));
        row.address = "192.168.1.2:3000".into();
        assert!(row.http_url().is_none());
        row.address = "evil.example:3000".into();
        assert!(row.http_url().is_none());
    }

    struct Fixture(std::process::Child);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn sigterm_only_reaches_the_confirmed_fixture_listener() {
        let mut child = Fixture(
            Command::new("/usr/bin/nc")
                .args(["-l", "127.0.0.1", "0"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let pid = child.0.id() as i32;
        let deadline = Instant::now() + Duration::from_secs(5);
        let socket = loop {
            if let Some(socket) = listeners(Some(pid)).unwrap().into_iter().next() {
                break socket;
            }
            assert!(Instant::now() < deadline, "fixture listener did not start");
            assert!(child.0.try_wait().unwrap().is_none(), "nc fixture exited");
            std::thread::sleep(Duration::from_millis(20));
        };
        let root = Root {
            identity: identity(std::process::id() as i32).unwrap(),
            tab: "fixture".into(),
        };
        let row = Listener {
            identity: identity(pid).unwrap(),
            name: socket.name,
            address: socket.address,
            port: socket.port,
            ipv6: socket.ipv6,
            cwd: None,
            tab: Some(root.tab.clone()),
            stoppable: true,
        };
        assert!(terminate(&row, &[]).is_err());
        assert!(child.0.try_wait().unwrap().is_none());
        terminate(&row, &[root]).unwrap();
        loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(status.signal(), Some(libc::SIGTERM));
                break;
            }
            assert!(Instant::now() < deadline, "fixture ignored SIGTERM");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(listeners(Some(pid)).unwrap().is_empty());
    }

    #[test]
    fn owned_listener_discovery_and_process_safety() {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let id = identity(std::process::id() as i32).unwrap();
        let rows = listeners(Some(id.pid)).unwrap();
        assert!(
            rows.iter()
                .any(|r| r.port == socket.local_addr().unwrap().port())
        );
        assert!(cwd(id.pid).is_some());
        assert!(!can_stop(id, &[]));
        let root = Root {
            identity: id,
            tab: "fixture".into(),
        };
        assert!(!can_stop(id, std::slice::from_ref(&root)));
        let mut child = Fixture(Command::new("/bin/sleep").arg("30").spawn().unwrap());
        let child_id = identity(child.0.id() as i32).unwrap();
        assert!(can_stop(child_id, std::slice::from_ref(&root)));
        let published = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros() as u64;
        assert!(session_identity(child_id.pid, published).is_some());
        assert!(session_identity(child_id.pid, 0).is_none());
        let mut stale = child_id;
        stale.started.1 += 1;
        assert!(!can_stop(stale, std::slice::from_ref(&root)));
        assert!(!can_stop(child_id, &[]));
        let row = Listener {
            identity: child_id,
            name: "sleep".into(),
            address: "127.0.0.1:1".into(),
            port: 1,
            ipv6: false,
            cwd: None,
            tab: Some(root.tab.clone()),
            stoppable: true,
        };
        assert!(terminate(&row, &[root]).is_err()); // Not a listener: no signal.
        assert!(child.0.try_wait().unwrap().is_none());
    }
}
