//! The terminal panel (SPEC §7.2): one PTY per tab running the system shell in the Project root.
//! Output goes to the webview through a channel; closing a tab kills its whole process tree.

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TermEvent {
    Data { data: String },
    Exit,
}

struct Tab {
    master: Box<dyn MasterPty + Send>,
    /// Behind a lock of its own: a write waits while the program does not read, and only its tab waits.
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Box<dyn Child + Send + Sync>,
}

#[derive(Default, Clone)]
pub struct Terminals {
    tabs: Arc<Mutex<HashMap<u32, Tab>>>,
    next: Arc<AtomicU32>,
}

/// The user's shell: `$SHELL` (else `/bin/sh`); PowerShell on Windows.
fn shell() -> CommandBuilder {
    if cfg!(windows) {
        let pwsh = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("pwsh.exe").is_file()));
        CommandBuilder::new(if pwsh { "pwsh.exe" } else { "powershell.exe" })
    } else {
        let mut c = CommandBuilder::new(std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into()));
        c.arg("-l");
        c
    }
}

/// Variables the app may hold for itself and the terminal must not inherit.
fn private_var(key: &str) -> bool {
    let k = key.to_ascii_uppercase();
    k.starts_with("TAURI_") || k.starts_with("OPEN_SCHEMA_") || k == "PGPASSWORD" || k == "PGPASSFILE"
}

/// Decodes UTF-8 across reads: an incomplete sequence at the end waits for the next read.
fn decode(pending: &mut Vec<u8>, chunk: &[u8]) -> String {
    pending.extend_from_slice(chunk);
    let valid = match std::str::from_utf8(pending) {
        Ok(_) => pending.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => pending.len(),
    };
    let rest = pending.split_off(valid);
    let out = String::from_utf8_lossy(pending).into_owned();
    *pending = rest;
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn kill_session(sid: libc::pid_t) {
    let _ = std::process::Command::new("pkill").args(["-KILL", "-s", &sid.to_string()]).output();
}

/// The `pkill` of macOS cannot select a session: look for its processes one by one.
#[cfg(target_os = "macos")]
fn kill_session(sid: libc::pid_t) {
    let Ok(out) = std::process::Command::new("/bin/ps").args(["-axo", "pid="]).output() else { return };
    for pid in String::from_utf8_lossy(&out.stdout).split_whitespace().filter_map(|p| p.parse::<libc::pid_t>().ok()) {
        // SAFETY: plain system calls; a process that is already gone gives -1 and is skipped.
        unsafe {
            if libc::getsid(pid) == sid {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}

fn kill_tree(child: &mut Box<dyn Child + Send + Sync>) {
    if let Some(pid) = child.process_id() {
        #[cfg(unix)]
        {
            // The shell leads its own session (setsid). Jobs started from an interactive shell get
            // process groups of their own, so the whole session goes, not only the shell's group.
            kill_session(pid as libc::pid_t);
            // SAFETY: plain signal to the shell's process group; harmless if it is already gone.
            unsafe {
                libc::killpg(pid as libc::pid_t, libc::SIGKILL);
            }
        }
        #[cfg(windows)]
        {
            let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).output();
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Kills the tab's processes and ends a write that was still waiting for them.
fn end_tab(mut tab: Tab) {
    kill_tree(&mut tab.child);
    // Linux does not wake a write on the PTY when the program that was not reading ends. Discarding
    // the input it left does: the write goes on, and then nothing has the PTY open to block it again.
    #[cfg(target_os = "linux")]
    for _ in 0..100 {
        // A free lock means that no write is running.
        if !matches!(tab.writer.try_lock(), Err(std::sync::TryLockError::WouldBlock)) {
            break;
        }
        if let Some(fd) = tab.master.as_raw_fd() {
            discard_input(fd);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(target_os = "linux")]
fn discard_input(master: std::os::fd::RawFd) {
    use std::os::fd::AsRawFd;
    use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
    let mut name = [0u8; 64];
    // SAFETY: the buffer and its length go together.
    if unsafe { libc::ptsname_r(master, name.as_mut_ptr().cast(), name.len()) } != 0 {
        return;
    }
    let len = name.iter().position(|b| *b == 0).unwrap_or(0);
    let path = std::ffi::OsStr::from_bytes(&name[..len]);
    let Ok(pty) = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY).open(path) else { return };
    // SAFETY: a plain call on a descriptor that is open until the end of this function.
    unsafe {
        libc::tcflush(pty.as_raw_fd(), libc::TCIFLUSH);
    }
}

impl Terminals {
    /// Starts a shell in `cwd` with the extra variables `env`; `on_event` gets its output and its end.
    pub fn open(&self, cwd: &Path, cols: u16, rows: u16, env: &[(&str, String)], on_event: impl Fn(TermEvent) + Send + 'static) -> Result<u32, String> {
        let pair = native_pty_system().openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }).map_err(|e| e.to_string())?;
        let mut cmd = shell();
        cmd.cwd(cwd);
        for (k, _) in std::env::vars_os() {
            if k.to_str().is_some_and(private_var) {
                cmd.env_remove(&k);
            }
        }
        cmd.env("TERM", "xterm-256color");
        for (k, v) in env {
            cmd.env(k, v);
        }
        let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
        drop(pair.slave);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        self.tabs.lock().unwrap_or_else(|e| e.into_inner()).insert(id, Tab { master: pair.master, writer: Arc::new(Mutex::new(writer)), child });
        let tabs = self.tabs.clone();
        std::thread::spawn(move || {
            let (mut buf, mut pending) = ([0u8; 16 * 1024], vec![]);
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let data = decode(&mut pending, &buf[..n]);
                        if !data.is_empty() {
                            on_event(TermEvent::Data { data });
                        }
                    }
                }
            }
            // Taken out first: the other tabs must not wait on the lock while this one is killed.
            let tab = tabs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
            if let Some(tab) = tab {
                end_tab(tab);
            }
            on_event(TermEvent::Exit);
        });
        Ok(id)
    }

    fn with<T>(&self, id: u32, f: impl FnOnce(&mut Tab) -> Result<T, String>) -> Result<T, String> {
        let mut tabs = self.tabs.lock().unwrap_or_else(|e| e.into_inner());
        f(tabs.get_mut(&id).ok_or(open_schema_core::lang::pick("Terminale chiuso", "Terminal closed"))?)
    }

    pub fn write(&self, id: u32, data: &str) -> Result<(), String> {
        // The lock shared by all tabs is released before writing.
        let writer = self.with(id, |t| Ok(t.writer.clone()))?;
        let mut writer = writer.lock().unwrap_or_else(|e| e.into_inner());
        writer.write_all(data.as_bytes()).and_then(|_| writer.flush()).map_err(|e| e.to_string())
    }

    pub fn resize(&self, id: u32, cols: u16, rows: u16) -> Result<(), String> {
        self.with(id, |t| t.master.resize(PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 }).map_err(|e| e.to_string()))
    }

    pub fn close(&self, id: u32) {
        let tab = self.tabs.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
        if let Some(tab) = tab {
            end_tab(tab);
        }
    }

    pub fn close_all(&self) {
        let ids: Vec<u32> = self.tabs.lock().unwrap_or_else(|e| e.into_inner()).keys().copied().collect();
        ids.into_iter().for_each(|id| self.close(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::sync::mpsc;
    #[cfg(unix)]
    use std::time::{Duration, Instant};

    #[cfg(unix)]
    fn collect(rx: &mpsc::Receiver<TermEvent>, until: impl Fn(&str) -> bool) -> String {
        let (mut out, start) = (String::new(), Instant::now());
        while start.elapsed() < Duration::from_secs(10) {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(TermEvent::Data { data }) => out.push_str(&data),
                Ok(TermEvent::Exit) => break,
                Err(_) => {}
            }
            if until(&out) {
                break;
            }
        }
        out
    }

    #[test]
    fn utf8_split_across_reads() {
        let mut p = vec![];
        let bytes = "è€".as_bytes();
        assert_eq!(decode(&mut p, &bytes[..1]), "");
        assert_eq!(decode(&mut p, &bytes[1..3]), "è");
        assert_eq!(decode(&mut p, &bytes[3..]), "€");
        assert_eq!(decode(&mut p, b"\xff ok"), "\u{fffd} ok");
        assert!(p.is_empty());
    }

    #[test]
    fn private_variables_are_dropped() {
        assert!(private_var("TAURI_ENV_X") && private_var("open_schema_private_dbs") && private_var("PGPASSWORD"));
        assert!(!private_var("PATH") && !private_var("HOME") && !private_var("GITHUB_TOKEN"));
    }

    #[cfg(unix)]
    #[test]
    fn runs_in_the_project_and_kills_the_whole_tree() {
        // SAFETY: test-only; no other thread of this test binary reads these variables.
        unsafe {
            std::env::set_var("SHELL", "/bin/sh");
            std::env::set_var("OPEN_SCHEMA_SECRET", "s3cret");
        }
        let dir = tempfile::tempdir().unwrap();
        let t = Terminals::default();
        let (tx, rx) = mpsc::channel();
        // The "Analizza" prompt arrives as a variable, never parsed by the shell.
        let id = t.open(dir.path(), 80, 24, &[("OPEN_SCHEMA_ANALYZE", "it's \"x\" $(no) `no`".into())], move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        t.resize(id, 100, 30).unwrap();
        t.write(id, "pwd; echo \"secret=[$OPEN_SCHEMA_SECRET]\"; printf 'p=[%s]\\n' \"$OPEN_SCHEMA_ANALYZE\"; sleep 300 & echo bg=$!\n").unwrap();
        let out = collect(&rx, |o| o.lines().any(|l| l.starts_with("bg=") && l.trim().len() > 3));
        let real = dir.path().canonicalize().unwrap();
        assert!(out.contains(real.to_str().unwrap()), "{out}");
        assert!(out.contains("secret=[]"), "{out}");
        assert!(out.contains("p=[it's \"x\" $(no) `no`]"), "{out}");
        let line = out.lines().find(|l| l.starts_with("bg=") && l.trim().len() > 3).unwrap();
        let pid: i32 = line.trim_start_matches("bg=").trim().parse().unwrap();
        t.close(id);
        assert!(t.write(id, "x").is_err());
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            // The child may linger as a zombie of the killed shell: that is gone too.
            (unsafe { libc::kill(pid, 0) != 0 }) || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.contains(") Z"))
        });
        assert!(gone, "background job {pid} survived");
        // The reader ends with Exit once the PTY closes.
        let exited = (0..100).any(|_| matches!(rx.recv_timeout(Duration::from_millis(100)), Ok(TermEvent::Exit)));
        assert!(exited);
    }

    #[cfg(unix)]
    #[test]
    fn exit_of_the_shell_is_reported_and_close_all_cleans_up() {
        unsafe { std::env::set_var("SHELL", "/bin/sh") };
        let dir = tempfile::tempdir().unwrap();
        let t = Terminals::default();
        let (tx, rx) = mpsc::channel();
        let id = t.open(dir.path(), 80, 24, &[], move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        t.write(id, "exit\n").unwrap();
        let start = Instant::now();
        let mut exited = false;
        while start.elapsed() < Duration::from_secs(10) && !exited {
            exited = matches!(rx.recv_timeout(Duration::from_millis(100)), Ok(TermEvent::Exit));
        }
        assert!(exited);
        assert!(t.resize(id, 10, 10).is_err());
        let id2 = t.open(dir.path(), 80, 24, &[], |_| {}).unwrap();
        t.close_all();
        assert!(t.write(id2, "x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_blocked_paste_does_not_stop_the_other_tabs() {
        unsafe { std::env::set_var("SHELL", "/bin/sh") };
        let t = Terminals::default();
        let dir = tempfile::tempdir().unwrap();
        let a = t.open(dir.path(), 80, 24, &[], |_| {}).unwrap();
        let b = t.open(dir.path(), 80, 24, &[], |_| {}).unwrap();
        // Tab `a` runs a program that does not read its input.
        t.write(a, "stty raw -echo; sleep 30\r").unwrap();
        std::thread::sleep(Duration::from_secs(1));
        let (done, blocked) = mpsc::channel();
        let paste = t.clone();
        std::thread::spawn(move || done.send(paste.write(a, &"x".repeat(200_000))));
        std::thread::sleep(Duration::from_secs(1));
        let (tx, rx) = mpsc::channel();
        let other = t.clone();
        std::thread::spawn(move || tx.send(other.write(b, "echo hi\r")));
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "tab b is blocked by the paste in tab a");
        let (tx, rx) = mpsc::channel();
        let closing = t.clone();
        std::thread::spawn(move || {
            closing.close(a);
            closing.close_all();
            tx.send(())
        });
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok(), "closing is blocked by the paste in tab a");
        // Killing the program ends the write too: no thread stays behind.
        assert!(blocked.recv_timeout(Duration::from_secs(5)).is_ok(), "the paste is still blocked after the close");
    }
}
