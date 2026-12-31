//! Keep the original GET alive while asking for one validated suffix. The
//! reader that claims the suffix first owns it. A slow probe never stalls the
//! original download, and a server ignoring Range cannot duplicate bytes.
use super::*;
use crate::stream::Segment;
use reqwest::blocking::Response;
use std::{
    io::{BufRead, BufReader},
    sync::Arc,
};

const MIN_PARALLEL_BYTES: u64 = 16 * 1024 * 1024;
static EXTRA_READER: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
pub(super) fn busy() -> bool {
    EXTRA_READER.load(Ordering::Acquire)
}

// At most one extra HTTP request across all titles, even during cancellation.
pub(super) struct Slot;
impl Drop for Slot {
    fn drop(&mut self) {
        EXTRA_READER.store(false, Ordering::Release);
    }
}

pub(super) fn parallel_range(headers: &header::HeaderMap) -> Option<(Segment, Slot)> {
    let mut range = Segment::identify(StatusCode::OK, headers)?;
    if range.total < MIN_PARALLEL_BYTES
        || !headers
            .get(header::ACCEPT_RANGES)?
            .as_bytes()
            .eq_ignore_ascii_case(b"bytes")
    {
        return None;
    }
    protection::encoded_len(range.total)?;
    range.first = (range.total / 2).next_multiple_of(BLOCK_SIZE as u64);
    EXTRA_READER
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .ok()?;
    Some((range, Slot))
}

fn suffix(server: &Server, path: &str, range: &Segment) -> Result<Option<Response>, String> {
    let request = media_request(server, path)?
        .header(
            header::RANGE,
            format!("bytes={}-{}", range.first, range.last),
        )
        .header(header::IF_RANGE, range.validator.clone());
    let Ok(reply) = request.send() else {
        return Ok(None);
    };
    if matches!(
        reply.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return Err(DENIED.into());
    }
    if reply.status() != StatusCode::PARTIAL_CONTENT
        || !valid_media(reply.headers())
        || Segment::identify(reply.status(), reply.headers()).as_ref() != Some(range)
    {
        return Ok(None);
    }
    Ok(Some(reply))
}

pub(super) fn split(
    server: &Server,
    path: &str,
    mut reply: Response,
    (range, slot): (Segment, Slot),
    tx: &mpsc::SyncSender<Packet>,
    returned: mpsc::Receiver<Block>,
) -> Result<(), String> {
    let mid = range.first;
    let (recycle, buffers) = mpsc::sync_channel(BLOCKS);
    tx.send(Ok(Event::Split(mid, recycle)))
        .map_err(|_| CANCELLED)?;
    // Taking the suffix's buffer pool is an exclusive claim. The writer
    // tracks completion of both intervals, irrespective of which GET wins.
    let available = Arc::new(Mutex::new(Some(buffers)));
    let worker = available.clone();
    let (server, path, events) = (server.clone(), path.to_owned(), tx.clone());
    let _ = thread::Builder::new()
        .name("Plage Plex".into())
        .spawn(move || {
            let _slot = slot;
            let reply = match suffix(&server, &path, &range) {
                Ok(Some(reply)) => reply,
                Ok(None) => return,
                Err(error) => {
                    let _ = events.send(Err(error));
                    return;
                }
            };
            // Headers alone are insufficient. Keep the original stream if
            // the secondary connection stalls or fails before its first byte.
            let mut reply = BufReader::with_capacity(BLOCK_SIZE, reply);
            if !matches!(reply.fill_buf(),Ok(bytes) if !bytes.is_empty()) {
                return;
            }
            let pool = worker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(buffers) = pool {
                let result = send_body(reply, &events, buffers, Event::Tail);
                let _ = events.send(result.map(|_| Event::Done));
            }
        });
    let mut prefix = (&mut reply).take(mid);
    send_body(&mut prefix, tx, returned, Event::Bytes)?;
    if prefix.limit() != 0 {
        return Err("Le fichier reçu est incomplet.".into());
    }
    let pool = available.lock().map_err(|_| STORAGE)?.take();
    if let Some(buffers) = pool {
        // Includes unavailable workers, late headers and unsupported ranges.
        send_body(reply, tx, buffers, Event::Tail)?;
        tx.send(Ok(Event::Done)).map_err(|_| CANCELLED)?;
    }
    Ok(())
}
