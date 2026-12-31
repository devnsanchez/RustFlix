//! Two synthetic HTTP connections. Check the decrypted copy, never real media.
use super::*;
use std::net::TcpStream;

#[test]
fn parallel_downloads_need_an_explicit_large_stable_range_and_share_one_slot() {
    let _guard = NETWORK_TEST.lock().unwrap();
    use super::super::transfer::parallel_range;
    let mut headers = header::HeaderMap::new();
    headers.insert(header::CONTENT_LENGTH, "16777217".parse().unwrap());
    headers.insert(header::ETAG, "\"v1\"".parse().unwrap());
    assert!(parallel_range(&headers).is_none());
    headers.insert(header::ACCEPT_RANGES, "bytes".parse().unwrap());
    let (range, slot) = parallel_range(&headers).unwrap();
    assert_eq!((range.first, range.last), (8388608, 16777216));
    assert!(parallel_range(&headers).is_none());
    drop(slot);
    for (key, value) in [
        (header::ETAG, "W/\"v1\""),
        (header::CONTENT_LENGTH, "1024"),
        (header::TRANSFER_ENCODING, "chunked"),
        (header::CONTENT_ENCODING, "gzip"),
    ] {
        let mut modified = headers.clone();
        modified.insert(key, value.parse().unwrap());
        assert!(parallel_range(&modified).is_none());
    }
}

#[test]
fn disjoint_encrypted_blocks_reject_overlap_and_unfinished_prefix() {
    let dir = Folder::new();
    let new_writer = |name| {
        protection::Writer::new(File::create_new(dir.0.join(name)).unwrap(), &mut [0; 32]).unwrap()
    };
    let mut writer = new_writer("gap");
    let mid = BLOCK_SIZE as u64;
    assert!(writer.split_at(mid + 1).is_err());
    writer.split_at(mid).unwrap();
    assert!(writer.split_at(mid).is_err());
    writer.push_part(true, b"suffix").unwrap();
    assert!(writer.finish().is_err());
    let mut writer = new_writer("overlap");
    writer.split_at(mid).unwrap();
    let block = vec![1; BLOCK_SIZE];
    writer.push_part(true, &block).unwrap();
    writer.push(&block).unwrap();
    assert!(writer.push(&block).is_err());
}

fn metadata(listener: &TcpListener) -> TcpStream {
    let (mut socket, _) = listener.accept().unwrap();
    assert!(request(&mut socket).starts_with("get /library/metadata/42 "));
    let metadata =
        json!({"MediaContainer":{"Metadata":[{"type":"episode","ratingKey":"42","Media":[
        {"Part":[{"key":"/library/parts/7/10/file.mp4"}]}]}]}})
        .to_string();
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\
         Content-Type: application/json\r\n\r\n{metadata}",
        metadata.len()
    );
    socket.write_all(response.as_bytes()).unwrap();
    socket
}

#[test]
fn cancelling_with_both_streams_stalled_keeps_no_partial_copy() {
    let _guard = NETWORK_TEST.lock().unwrap();
    let dir = Folder::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server::local(
        &format!("http://{}", listener.local_addr().unwrap()),
        "fictional",
    );
    let cancelled = AtomicBool::new(false);
    let (end, stopped) = mpsc::channel();
    thread::scope(|scope| {
        let flag = &cancelled;
        scope.spawn(move || {
            let _metadata = metadata(&listener);
            let (mut primary, _) = listener.accept().unwrap();
            assert!(!request(&mut primary).contains("\r\nrange:"));
            primary
                .write_all(
                    b"HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nAccept-Ranges: bytes\r\n\
                  Content-Length: 16777216\r\nConnection: close\r\n\r\nabc",
                )
                .unwrap();
            listener.set_nonblocking(true).unwrap();
            let start = Instant::now();
            let mut secondary = loop {
                if let Ok((socket, _)) = listener.accept() {
                    break socket;
                }
                assert!(start.elapsed() < WAIT);
                thread::sleep(Duration::from_millis(2));
            };
            secondary.set_nonblocking(false).unwrap();
            let request = request(&mut secondary);
            assert!(request.contains("range: bytes=8388608-16777215\r\n"));
            assert!(request.contains("if-range: \"v1\"\r\n"));
            secondary
                .write_all(
                    b"HTTP/1.1 206 Partial Content\r\nETag: \"v1\"\r\n\
                  Content-Range: bytes 8388608-16777215/16777216\r\n\
                  Content-Length: 8388608\r\nConnection: close\r\n\r\nxyz",
                )
                .unwrap();
            flag.store(true, Ordering::Release);
            stopped.recv_timeout(WAIT).unwrap();
            drop((primary, secondary));
        });
        let error = download(&dir.0, &server, &item(), &cancelled, |_, _| {}).unwrap_err();
        assert_eq!(error, CANCELLED);
        assert!(fs::read_dir(&dir.0).unwrap().next().is_none());
        end.send(()).unwrap();
    });
    // Let the two disconnected network workers drop their buffers and slot.
    let start = Instant::now();
    while super::super::transfer::busy() {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(2));
    }
}

fn request(socket: &mut TcpStream) -> String {
    let timeout = Some(Duration::from_secs(30));
    socket.set_read_timeout(timeout).unwrap();
    socket.set_write_timeout(Some(WAIT)).unwrap();
    let mut reader = BufReader::new(socket);
    let mut req = String::new();
    while !req.ends_with("\r\n\r\n") {
        assert!(reader.read_line(&mut req).unwrap() > 0);
    }
    let req = req.to_ascii_lowercase();
    assert!(req.contains("x-plex-token: fictional\r\n"));
    req
}

fn serve(mut socket: TcpStream, body: &[u8], paced: bool) {
    for chunk in body.chunks(128 * 1024) {
        if paced {
            thread::sleep(Duration::from_millis(6));
        }
        // The client may close the original stream after taking the suffix,
        // or reject a changed suffix before reading its body. Windows also
        // interrupts pending writes on shutdown after the client has finished.
        // Validate delivery by reading back every byte of the completed file.
        if socket.write_all(chunk).is_err() {
            break;
        }
    }
}

fn measure(paced: bool, data: &[u8], changed: bool) -> (Duration, usize) {
    let dir = Folder::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server::local(
        &format!("http://{}", listener.local_addr().unwrap()),
        "fictional",
    );
    let (end, stopped) = mpsc::channel::<()>();
    let (elapsed, requests) = thread::scope(|scope| {
        let handle = scope.spawn(move || {
            // Keep the response sockets alive until the download signals completion.
            // Early FIN can reset queued loopback writes on Windows under load.
            let _metadata = metadata(&listener);
            let mut responses = Vec::new();
            listener.set_nonblocking(true).unwrap();
            let limit = Instant::now() + Duration::from_secs(20);
            while Instant::now() < limit
                && matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty))
            {
                let (mut socket, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                socket.set_nonblocking(false).unwrap();
                responses.push(socket.try_clone().unwrap());
                let req = request(&mut socket);
                assert!(req.starts_with("get /library/parts/7/10/file.mp4?download=1 "));
                let len = data.len();
                let mut tag = "v1";
                let mut status = "HTTP/1.1 200 OK\r\n".to_owned();
                let body = if let Some(range) =
                    req.lines().find_map(|s| s.strip_prefix("range: bytes="))
                {
                    assert!(req.contains("if-range: \"v1\"\r\n"));
                    let (first, last) = range.split_once('-').unwrap();
                    let first = first.parse::<usize>().unwrap();
                    let last = last.parse::<usize>().unwrap();
                    status = format!(
                        "HTTP/1.1 206 Partial Content\r\n\
                         Content-Range: bytes {first}-{last}/{len}\r\n"
                    );
                    if changed {
                        tag = "v2";
                        &data[..=last - first]
                    } else {
                        &data[first..=last]
                    }
                } else {
                    data
                };
                let headers = format!(
                    "{status}Content-Type: video/mp4\r\nETag: \"{tag}\"\r\n\
                     Accept-Ranges: bytes\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(headers.as_bytes()).unwrap();
                scope.spawn(move || serve(socket, body, paced));
            }
            // The winning streams are fully consumed. Wake any sender that
            // still has a rejected or superseded response in its socket buffer.
            for response in &responses {
                let _ = response.shutdown(std::net::Shutdown::Both);
            }
            responses.len()
        });
        let begin = Instant::now();
        let mut last = 0;
        download(
            &dir.0,
            &server,
            &item(),
            &AtomicBool::new(false),
            |done, total| {
                assert!((last..=total).contains(&done));
                last = done;
            },
        )
        .unwrap();
        let elapsed = begin.elapsed();
        assert_eq!(last as usize, data.len());
        drop(end);
        (elapsed, handle.join().unwrap())
    });
    let mut file = open_file(&dir.0, "42").unwrap();
    let mut buf = vec![0; BLOCK_SIZE];
    for (i, chunk) in data.chunks(BLOCK_SIZE).enumerate() {
        let current = &mut buf[..chunk.len()];
        file.read_at((i * BLOCK_SIZE) as u64, current).unwrap();
        assert!(current == chunk, "mismatch at block {i}");
    }
    (elapsed, requests)
}

#[test]
fn split_and_changed_revision_fallback_both_publish_the_exact_original() {
    let _guard = NETWORK_TEST.lock().unwrap();
    let data: Vec<u8> = (0..16 * 1024 * 1024 + 271)
        .map(|i| (i % 251) as u8)
        .collect();
    for changed in [false, true] {
        let (_, requests) = measure(false, &data, changed);
        assert_eq!(requests, 2);
    }
}

#[test]
#[ignore = "Local encrypted transfer benchmark"]
fn bench_download() {
    let _guard = NETWORK_TEST.lock().unwrap();
    let data: Vec<u8> = (0..32 * 1024 * 1024 + 271)
        .map(|i| (i % 251) as u8)
        .collect();
    for paced in [true, false] {
        measure(paced, &data, false);
        let mut times = Vec::new();
        for _ in 0..5 {
            let (elapsed, requests) = measure(paced, &data, false);
            eprintln!("paced={paced}, requests={requests}, elapsed={elapsed:?}");
            times.push(elapsed);
        }
        times.sort();
        eprintln!(
            "paced={paced}, p50={:?}, {:.2} MiB/s",
            times[2],
            data.len() as f64 / 1048576.0 / times[2].as_secs_f64()
        );
    }
}
