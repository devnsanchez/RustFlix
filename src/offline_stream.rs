//! Range-capable loopback endpoint for a single already-open local copy.
use super::open_file;
use crate::stream::{finish, parse, reject};
use reqwest::{Method, StatusCode};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    net::{Ipv4Addr, Shutdown, TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use uuid::Uuid;

pub struct LocalStream {
    url: String,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
struct Source {
    host: String,
    route: String,
    file: Mutex<File>,
    len: u64,
}

impl LocalStream {
    pub fn open(root: &Path, id: &str) -> Result<Self, String> {
        let file = open_file(root, id)?;
        let len = file.metadata().map_err(|_| super::INVALID)?.len();
        let err = |_| "Impossible d’ouvrir la lecture hors connexion.".to_owned();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(err)?;
        listener.set_nonblocking(true).map_err(err)?;
        let host = listener.local_addr().map_err(err)?.to_string();
        let route = format!("/{}", Uuid::new_v4());
        let url = format!("http://{host}{route}");
        let source = Arc::new(Source {
            host,
            route,
            file: Mutex::new(file),
            len,
        });
        let stop = Arc::new(AtomicBool::new(false));
        let signal = stop.clone();
        let worker = thread::Builder::new()
            .name("Média local".into())
            .spawn(move || {
                source.listen(listener, &signal);
            })
            .map_err(err)?;
        Ok(Self {
            url,
            stop,
            worker: Some(worker),
        })
    }
    pub fn url(&self) -> &str {
        &self.url
    }
}
impl Drop for LocalStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}
impl Source {
    fn listen(self: Arc<Self>, listener: TcpListener, stop: &AtomicBool) {
        let mut clients: Vec<(Arc<TcpStream>, JoinHandle<()>)> = Vec::new();
        while !stop.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((socket, _)) => {
                    clients.retain(|(_, handle)| !handle.is_finished());
                    if clients.len() >= 8 || socket.set_nonblocking(false).is_err() {
                        continue;
                    }
                    let socket = Arc::new(socket);
                    let source = self.clone();
                    let peer = socket.clone();
                    if let Ok(handle) =
                        thread::Builder::new()
                            .name("Lecture locale".into())
                            .spawn(move || {
                                if source.serve(&peer).is_ok() {
                                    finish(&peer);
                                }
                            })
                    {
                        clients.push((socket, handle));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::park_timeout(Duration::from_millis(20))
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        // Interrupt readers/writers and release the file before returning to the UI.
        for (peer, _) in &clients {
            let _ = peer.shutdown(Shutdown::Both);
        }
        for (_, handle) in clients {
            let _ = handle.join();
        }
    }
    fn serve(&self, mut socket: &TcpStream) -> io::Result<()> {
        socket.set_nodelay(true)?;
        let (method, range) = match parse(socket, &self.host, &self.route) {
            Ok(req) => req,
            Err(status) => return reject(socket, status),
        };
        let len = self.len;
        let (first, last, status) = match range {
            None => (0, len - 1, StatusCode::OK),
            Some(range) => {
                let Some((a, b)) = interval(&range, len) else {
                    return write!(
                        socket,
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                    );
                };
                (a, b, StatusCode::PARTIAL_CONTENT)
            }
        };
        let mut headers = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nCache-Control: no-store\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n",
            last - first + 1
        );
        if status == StatusCode::PARTIAL_CONTENT {
            headers.push_str(&format!("Content-Range: bytes {first}-{last}/{len}\r\n"));
        }
        headers.push_str("\r\n");
        socket.write_all(headers.as_bytes())?;
        if method == Method::HEAD {
            return Ok(());
        }
        let mut buffer = [0; 65536];
        let mut pos = first;
        while pos <= last {
            let n = (last - pos + 1).min(buffer.len() as u64) as usize;
            {
                let mut file = self
                    .file
                    .lock()
                    .map_err(|_| io::Error::other("Média inaccessible."))?;
                file.seek(SeekFrom::Start(pos))?;
                file.read_exact(&mut buffer[..n])?;
            }
            socket.write_all(&buffer[..n])?;
            pos += n as u64;
        }
        Ok(())
    }
}

fn interval(range: &str, len: u64) -> Option<(u64, u64)> {
    let (a, b) = range.strip_prefix("bytes=")?.split_once('-')?;
    let last = len.checked_sub(1)?;
    let (first, end) = if a.is_empty() {
        let suffix = b.parse().ok()?;
        (len.saturating_sub(suffix), last)
    } else {
        (
            a.parse().ok()?,
            if b.is_empty() {
                last
            } else {
                last.min(b.parse().ok()?)
            },
        )
    };
    (first <= end).then_some((first, end))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges_cover_suffix_eof_and_invalid_inputs() {
        for (range, expected) in [
            ("bytes=-3", Some((7, 9))),
            ("bytes=-42", Some((0, 9))),
            ("bytes=4-82", Some((4, 9))),
            ("bytes=0-0", Some((0, 0))),
            ("bytes=0-", Some((0, 9))),
            ("bytes=-0", None),
            ("bytes=4-3", None),
            ("bytes=10-", None),
            ("bytes=18446744073709551616-", None),
        ] {
            assert_eq!(interval(range, 10), expected);
        }
    }
}
