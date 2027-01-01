//! Wait for local playback requests or shutdown without periodic polling.
use mio::{Events, Interest, Poll, Token, Waker, net::TcpListener};
use std::{
    io,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) struct Listener {
    socket: TcpListener,
    poll: Poll,
    events: Events,
    signal: Arc<Signal>,
}

pub(crate) struct Signal {
    stopped: AtomicBool,
    waker: Waker,
}

impl Signal {
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake();
    }

    pub fn wake(&self) {
        // The listener may already have exited after a complete transcode.
        let _ = self.waker.wake();
    }
}

impl Listener {
    pub fn bind() -> io::Result<(Self, String, Arc<Signal>)> {
        let mut socket = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let host = socket.local_addr()?.to_string();
        let poll = Poll::new()?;
        poll.registry()
            .register(&mut socket, Token(0), Interest::READABLE)?;
        let signal = Arc::new(Signal {
            stopped: AtomicBool::new(false),
            waker: Waker::new(poll.registry(), Token(1))?,
        });
        let listener = Self {
            socket,
            poll,
            events: Events::with_capacity(2),
            signal: signal.clone(),
        };
        Ok((listener, host, signal))
    }

    /// Drain pending connections before sleeping. Recheck shutdown even if
    /// connections are continuously queued or stop arrived before poll().
    pub fn accept(&mut self, mut cleanup: impl FnMut()) -> io::Result<Option<TcpStream>> {
        while !self.signal.is_stopped() {
            cleanup();
            match self.socket.accept() {
                Ok((socket, _)) => {
                    let socket = TcpStream::from(socket);
                    socket.set_nonblocking(false)?;
                    return Ok(Some(socket));
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted
                            | io::ErrorKind::ConnectionReset
                            | io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
            if let Err(e) = self.poll.poll(&mut self.events, None)
                && e.kind() != io::ErrorKind::Interrupted
            {
                return Err(e);
            }
        }
        Ok(None)
    }

    pub fn signal(&self) -> Arc<Signal> {
        self.signal.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, thread, time::Duration};

    #[test]
    fn shutdown_wakes_an_idle_listener_and_preempts_queued_clients() {
        let (mut listener, host, stop) = Listener::bind().unwrap();
        let _pending = TcpStream::connect(host).unwrap();
        stop.stop();
        assert!(listener.accept(|| {}).unwrap().is_none());

        let (mut listener, _host, stop) = Listener::bind().unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let result = listener.accept(|| {
                let _ = tx.send(false);
            });
            assert!(result.unwrap().is_none());
            tx.send(true).unwrap();
        });
        assert!(!rx.recv_timeout(Duration::from_secs(5)).unwrap());
        stop.stop();
        while !rx.recv_timeout(Duration::from_secs(5)).unwrap() {}
        worker.join().unwrap();
    }

    #[test]
    fn accepts_back_to_back_connections_then_rearms() {
        let (mut listener, host, stop) = Listener::bind().unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            while let Some(socket) = listener.accept(|| {}).unwrap() {
                tx.send(socket.peer_addr().unwrap().port()).unwrap();
            }
        });
        for _ in 0..2 {
            let sockets: Vec<_> = (0..3).map(|_| TcpStream::connect(&host).unwrap()).collect();
            let mut expected = sockets
                .iter()
                .map(|s| s.local_addr().unwrap().port())
                .collect::<Vec<_>>();
            let mut ports = (0..3)
                .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
                .collect::<Vec<_>>();
            ports.sort_unstable();
            expected.sort_unstable();
            assert_eq!(ports, expected);
        }
        stop.stop();
        worker.join().unwrap();
    }
}
