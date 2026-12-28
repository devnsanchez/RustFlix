//! Open a single viewer per Windows session. The signal has no payload,
//! cannot request an exit, and does not require polling a file or a broker.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
};

pub(crate) struct Instance(OwnedHandle);

impl Instance {
    pub fn enter() -> Result<Option<Self>, String> {
        Self::claim(r"Local\devnsanchez.RustFlix.Open")
    }

    fn claim(name: &str) -> Result<Option<Self>, String> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        // SAFETY: NUL-terminated name, default security, no inheritance.
        // Capture GetLastError before any other Windows call.
        let (raw, error) = unsafe {
            let raw = CreateEventW(ptr::null(), 0, 0, name.as_ptr());
            (raw, GetLastError())
        };
        if raw.is_null() {
            return Err("Impossible de vérifier si RustFlix est déjà ouvert.".into());
        }
        // SAFETY: a successful CreateEventW returns an owned kernel handle.
        let handle = unsafe { OwnedHandle::from_raw_handle(raw) };
        if error != ERROR_ALREADY_EXISTS {
            return Ok(Some(Self(handle)));
        }
        // SAFETY: our handle remains open until the signal has been sent.
        if unsafe { SetEvent(handle.as_raw_handle()) } == 0 {
            return Err("Impossible de joindre la session RustFlix ouverte.".into());
        }
        Ok(None)
    }

    pub fn listen(self, wake: impl Fn() + Send + 'static) -> Result<Listener, String> {
        let status = Arc::new(Status {
            event: self.0,
            requested: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
        });
        let worker = status.clone();
        let thread = thread::Builder::new()
            .name("rustflix-instance".into())
            .spawn(move || {
                // SAFETY: the worker owns a reference to the event while waiting.
                while unsafe { WaitForSingleObject(worker.event.as_raw_handle(), INFINITE) }
                    == WAIT_OBJECT_0
                {
                    if worker.stopping.load(Ordering::Acquire) {
                        break;
                    }
                    worker.requested.store(true, Ordering::Release);
                    wake();
                }
            })
            .map_err(|_| "Impossible d’activer la réouverture de RustFlix.".to_owned())?;
        Ok(Listener {
            status,
            thread: Some(thread),
        })
    }
}

struct Status {
    event: OwnedHandle,
    requested: AtomicBool,
    stopping: AtomicBool,
}

pub(crate) struct Listener {
    status: Arc<Status>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Listener {
    pub fn take_request(&self) -> bool {
        self.status.requested.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.status.stopping.store(true, Ordering::Release);
        // SAFETY: signal a live event to unblock the sleeping listener.
        if unsafe { SetEvent(self.status.event.as_raw_handle()) } != 0
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn repeat_launch_before_and_after_startup_reuses_the_same_session() {
        let name = format!(r"Local\RustFlix-Test-{}", uuid::Uuid::new_v4());
        let primary = Instance::claim(&name).unwrap().unwrap();
        assert!(Instance::claim(&name).unwrap().is_none());
        let (tx, rx) = mpsc::channel();
        let listener = primary.listen(move || tx.send(()).unwrap()).unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(listener.take_request());
        assert!(!listener.take_request());
        assert!(Instance::claim(&name).unwrap().is_none());
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(listener.take_request());
        drop(listener);
        assert!(Instance::claim(&name).unwrap().is_some());
    }
}
