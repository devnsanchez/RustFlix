//! Render with the actual playback options, without opening a device or a window.
use super::{PlaybackOptions, Player, Signal};
use std::ffi::CString;
use std::fs;
use std::process::Command;
use std::time::{Duration, Instant};

#[test]
#[ignore = "Requires FFmpeg in PATH and the bundled libmpv"]
fn dialogue_downmix() {
    let dir = format!("target/qa/audio-{}", uuid::Uuid::new_v4());
    fs::create_dir_all(&dir).unwrap();
    // At 4095 peak, 1.414 gives 5791 per side, twice the usual 0.707 mix.
    let centre = [5791, 5791];
    let loud = [i16::MAX, i16::MAX];
    let cases = [
        ("5.1(side)|FC=c0", "ac3", false, &centre[..]),
        ("7.1|FC=c0", "flac", false, &centre),
        ("5.1(side)|SL=c0", "eac3", false, &[2048, 0]),
        ("5.1|FC=c0", "aac", false, &centre),
        ("stereo|FL=c0", "flac", false, &[4095, 0]),
        ("stereo|FR=c0", "flac", false, &[0, 4095]),
        ("5.1|FL=6*c0|FR=6*c0|FC=6*c0", "flac", false, &loud),
        ("5.1(side)|FC=c0", "ac3", true, &[0, 0, 4095, 0, 0, 0]),
    ];
    for (index, (pan, codec, native_audio, expected)) in cases.into_iter().enumerate() {
        let source = format!("{dir}/{index}.mka");
        let output = format!("{dir}/{index}.wav");
        let tone = format!("sine=f=1000:r=48000:d=0.32,pan={pan}");
        let encode = Command::new("ffmpeg")
            .args([
                "-nostdin", "-v", "error", "-f", "lavfi", "-i", &tone, "-c:a", codec, &source,
            ])
            .output()
            .unwrap();
        assert!(
            encode.status.success(),
            "{pan}: {} {}",
            encode.status,
            String::from_utf8_lossy(&encode.stderr)
        );

        let p = Player::new().unwrap();
        p.option(c"vo", c"null").unwrap();
        p.option(c"ao", c"pcm").unwrap();
        p.option(c"audio-format", c"s16").unwrap();
        p.option(c"ao-pcm-file", &CString::new(output.as_str()).unwrap())
            .unwrap();
        let options = PlaybackOptions {
            native_audio,
            ..Default::default()
        };
        p.start(&CString::new(source.as_str()).unwrap(), pan, 0, &options)
            .unwrap();
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(8), "{pan}");
            if let Signal::End(reason) = p.signal(0.1) {
                assert_eq!(reason, 0, "{pan}");
                break;
            }
        }
        drop(p); // Flush the WAV header and close the output.

        let wav = fs::read(&output).unwrap();
        let channels = u16::from_le_bytes([wav[22], wav[23]]) as usize;
        assert_eq!(channels, expected.len(), "{pan}");
        let data = wav.windows(4).position(|w| w == b"data").unwrap() + 8;
        let mut peaks = vec![0_i16; channels];
        let mut full_scale = 0;
        // Skip codec transients. The centre must reach both speakers in phase.
        for frame in wav[data..].chunks_exact(channels * 2).skip(4800).take(4800) {
            let (samples, _) = frame.as_chunks::<2>();
            for (peak, &sample) in peaks.iter_mut().zip(samples) {
                *peak = (*peak).max(i16::from_le_bytes(sample));
            }
            let left = i16::from_le_bytes(samples[0]);
            let right = i16::from_le_bytes(samples[1]);
            if expected == centre {
                // Allow independent rounding/dither on conversion to s16.
                assert!(left.abs_diff(right) <= 2, "{pan}: {left} vs {right}");
            }
            full_scale += usize::from(left.unsigned_abs() >= 32766);
        }
        if expected == loud {
            // 100 cycles, two peaks per cycle. Hard clipping would flatten
            // much more of the sine wave than those isolated peaks.
            assert!(full_scale < 250, "{full_scale} full-scale frames");
        }
        for (peak, target) in peaks.iter().zip(expected) {
            assert!(peak.abs_diff(*target) < 80, "{pan}: {peaks:?}");
        }
        fs::remove_file(output).unwrap();
        fs::remove_file(source).unwrap();
    }
    fs::remove_dir(dir).unwrap();
}
