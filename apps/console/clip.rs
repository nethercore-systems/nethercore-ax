//! Operator-selected FFmpeg encoder for opt-in headless clip export.
use crate::launch::MIX_RATE;
use crate::launch::frames::{Clip, ClipPlan};
use crate::{Failure, Result, files, input};
use std::{
    ffi::OsString,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

pub const WAIT: Duration = Duration::from_secs(10);
const WRITE_CHUNK: usize = 4096;

pub struct Request {
    pub clip: Clip,
    pub plan: ClipPlan,
    pub sha256: String,
}

impl Request {
    pub fn read(file: &str, ticks: u16, slots: usize) -> Result<Self> {
        let bytes = files::bytes(file, "clip", crate::launch::INPUT_BYTES)?;
        let clip: Clip = input::parse(&bytes, "clip")?;
        let plan = clip
            .validate(ticks, slots)
            .map_err(|detail| Failure::input("invalid_capture", "clip").detail(detail))?;
        Ok(Self {
            clip,
            plan,
            sha256: files::hash(&bytes),
        })
    }
}

pub fn validate_tool(arg: &str) -> Result<PathBuf> {
    let path = Path::new(arg);
    if !path.is_absolute() {
        return Err(Failure::input("invalid_tool", "ffmpeg")
            .detail("Give --ffmpeg an absolute path to a trusted executable.".into()));
    }
    let meta = fs::metadata(path).map_err(|_| {
        Failure::host("tool_unavailable", "ffmpeg")
            .detail("The selected --ffmpeg executable is unavailable.".into())
    })?;
    if !meta.is_file() {
        return Err(Failure::host("tool_unavailable", "ffmpeg")
            .detail("Give --ffmpeg an absolute path to an executable file.".into()));
    }
    #[cfg(windows)]
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err(Failure::host("tool_unavailable", "ffmpeg")
            .detail("Give --ffmpeg an absolute Windows .exe path.".into()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(Failure::host("tool_unavailable", "ffmpeg")
                .detail("The selected --ffmpeg file is not executable.".into()));
        }
    }
    Ok(path.to_owned())
}

pub fn pixel_format(clip: &Clip) -> &'static str {
    if clip.size[0].is_multiple_of(2) && clip.size[1].is_multiple_of(2) {
        "yuv420p"
    } else {
        "yuv444p"
    }
}

pub fn arguments(clip: &Clip, audio: Option<&Path>) -> Vec<OsString> {
    let mut args = Vec::new();
    for arg in [
        "-v", "error", "-nostdin", "-f", "rawvideo", "-pix_fmt", "rgba",
    ] {
        args.push(arg.into());
    }
    args.push("-s".into());
    args.push(format!("{}x{}", clip.size[0], clip.size[1]).into());
    args.push("-framerate".into());
    args.push(clip.fps.to_string().into());
    args.push("-i".into());
    args.push("pipe:0".into());
    if let Some(path) = audio {
        args.push("-f".into());
        args.push("wav".into());
        args.push("-i".into());
        args.push(path.as_os_str().to_owned());
    }
    args.push("-map".into());
    args.push("0:v".into());
    if audio.is_some() {
        args.push("-map".into());
        args.push("1:a".into());
    }
    for arg in [
        "-c:v",
        "libx264",
        "-crf",
        "14",
        "-pix_fmt",
        pixel_format(clip),
        "-preset",
        "fast",
    ] {
        args.push(arg.into());
    }
    if audio.is_some() {
        for arg in ["-c:a", "aac", "-b:a", "192k"] {
            args.push(arg.into());
        }
    }
    args.push("-movie_timescale".into());
    args.push(MIX_RATE.to_string().into());
    for arg in ["-f", "mp4", "fd:"] {
        args.push(arg.into());
    }
    args
}

pub struct Encoder {
    child: Option<Child>,
    frames: Option<mpsc::SyncSender<Vec<u8>>>,
    acks: mpsc::Receiver<io::Result<Vec<u8>>>,
    writer: Option<thread::JoinHandle<()>>,
    output: fs::File,
    progress: Arc<AtomicU64>,
    timeout: Duration,
    finished: bool,
}

impl Encoder {
    pub fn spawn(
        ffmpeg: &Path,
        clip: &Clip,
        audio: Option<&Path>,
        stdout: fs::File,
        timeout: Duration,
    ) -> Result<Self> {
        let output = stdout.try_clone().map_err(|error| {
            Failure::host("tool_unavailable", "ffmpeg")
                .detail(format!("Could not prepare encoder output: {error}"))
        })?;
        let mut command = Command::new(ffmpeg);
        command
            .args(arguments(clip, audio))
            .stdin(Stdio::piped())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::null());
        Self::start(command, output, timeout)
    }

    fn start(mut command: Command, output: fs::File, timeout: Duration) -> Result<Self> {
        let mut child = command.spawn().map_err(|error| {
            Failure::host("tool_unavailable", "ffmpeg").detail(format!(
                "Could not start the selected --ffmpeg executable: {error}"
            ))
        })?;
        let stdin = child.stdin.take().unwrap();
        let (frame_tx, frame_rx) = mpsc::sync_channel::<Vec<u8>>(1);
        let (ack_tx, ack_rx) = mpsc::channel::<io::Result<Vec<u8>>>();
        let started = Instant::now();
        let progress = Arc::new(AtomicU64::new(0));
        let writer_progress = progress.clone();
        let writer = thread::Builder::new()
            .name("ax-clip-encoder".into())
            .spawn(move || {
                let mut stdin = stdin;
                while let Ok(frame) = frame_rx.recv() {
                    let mut failed = None;
                    for chunk in frame.chunks(WRITE_CHUNK) {
                        if let Err(error) = stdin.write_all(chunk) {
                            failed = Some(error);
                            break;
                        }
                        writer_progress
                            .store(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
                    }
                    if failed.is_none() {
                        let _ = stdin.flush();
                        writer_progress
                            .store(started.elapsed().as_nanos() as u64, Ordering::Relaxed);
                    }
                    let result = match failed {
                        Some(error) => Err(error),
                        None => Ok(frame),
                    };
                    let failed = result.is_err();
                    if ack_tx.send(result).is_err() || failed {
                        break;
                    }
                }
            });
        let writer = match writer {
            Ok(writer) => writer,
            Err(error) => {
                drop(frame_tx);
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::host("tool_unavailable", "ffmpeg")
                    .detail(format!("Could not start encoder input thread: {error}")));
            }
        };
        Ok(Self {
            child: Some(child),
            frames: Some(frame_tx),
            acks: ack_rx,
            writer: Some(writer),
            output,
            progress,
            timeout,
            finished: false,
        })
    }

    pub fn write_frame(&mut self, frame: Vec<u8>) -> Result<Vec<u8>> {
        let sent = self
            .frames
            .as_ref()
            .is_some_and(|sender| sender.send(frame).is_ok());
        if !sent {
            return Err(self.fail(
                "encoder_failed",
                "FFmpeg stopped before the next frame was written.".into(),
            ));
        }
        let mut last = self.progress.load(Ordering::Relaxed);
        let mut last_change = Instant::now();
        let result = loop {
            let remaining = self.timeout.saturating_sub(last_change.elapsed());
            if remaining.is_zero() {
                break Err(mpsc::RecvTimeoutError::Timeout);
            }
            match self
                .acks
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
                Ok(result) => break Ok(result),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let current = self.progress.load(Ordering::Relaxed);
                    if current != last {
                        last = current;
                        last_change = Instant::now();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err(mpsc::RecvTimeoutError::Disconnected);
                }
            }
        };
        match result {
            Ok(Ok(frame)) => Ok(frame),
            Ok(Err(error)) => Err(self.fail(
                "encoder_failed",
                format!("FFmpeg could not accept a frame: {error}"),
            )),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(self.fail(
                "encoder_timeout",
                format!(
                    "FFmpeg made no input progress for {:.1} s.",
                    self.timeout.as_secs_f64()
                ),
            )),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(self.fail(
                "encoder_failed",
                "FFmpeg stopped before the next frame was accepted.".into(),
            )),
        }
    }

    fn cleanup(&mut self) -> Option<ExitStatus> {
        self.finished = true;
        self.frames.take();
        let mut status = None;
        if let Some(mut child) = self.child.take() {
            match child.try_wait() {
                Ok(Some(done)) => status = Some(done),
                _ => {
                    let _ = child.kill();
                    status = child.wait().ok();
                }
            }
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
        status
    }

    fn fail(&mut self, reason: &'static str, mut detail: String) -> Failure {
        if let Some(status) = self.cleanup() {
            detail.push_str(&format!(" FFmpeg status: {status}."));
        }
        Failure::host(reason, "ffmpeg")
            .phase("presentation")
            .detail(detail)
    }

    pub fn finish(&mut self) -> Result<()> {
        if self.finished {
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .detail("FFmpeg was already closed.".into()));
        }
        self.finished = true;
        self.frames.take();
        if let Some(writer) = self.writer.take()
            && writer.join().is_err()
        {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .detail("FFmpeg input writer stopped unexpectedly.".into()));
        }
        let Some(mut child) = self.child.take() else {
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .detail("FFmpeg process is missing.".into()));
        };
        let mut last_size = self.output.metadata().map(|meta| meta.len()).unwrap_or(0);
        let mut last_progress = Instant::now();
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {
                    let size = self
                        .output
                        .metadata()
                        .map(|meta| meta.len())
                        .unwrap_or(last_size);
                    if size > last_size {
                        last_size = size;
                        last_progress = Instant::now();
                    }
                    if last_progress.elapsed() >= self.timeout {
                        timed_out = true;
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        if timed_out {
            return Err(Failure::host("encoder_timeout", "ffmpeg")
                .phase("presentation")
                .detail(format!(
                    "FFmpeg made no output progress for {:.1} s while finalizing.",
                    self.timeout.as_secs_f64()
                )));
        }
        let Some(status) = status else {
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .detail("Could not collect the FFmpeg exit status.".into()));
        };
        if !status.success() {
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .detail(format!("FFmpeg exited with {status}.")));
        }
        let written = self
            .output
            .metadata()
            .map_err(|_| {
                Failure::host("encoder_failed", "ffmpeg")
                    .phase("presentation")
                    .detail("Could not inspect encoder output.".into())
            })?
            .len();
        if written == 0 {
            return Err(Failure::host("encoder_failed", "ffmpeg")
                .phase("presentation")
                .detail("FFmpeg exited successfully without writing any output.".into()));
        }
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.cleanup();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn clip(start: u16, end: u16, fps: u32) -> Clip {
        Clip {
            version: 1,
            profile: "vulkan".into(),
            view: "slot:1".into(),
            size: [320, 256],
            start,
            end,
            fps,
        }
    }

    #[test]
    fn clip_validation_and_selection() {
        let request = clip(0, 240, 30);
        let plan = request.validate(1200, 2).unwrap();
        assert_eq!((plan.frames, plan.period, plan.slot), (60, 4, Some(1)));
        assert_eq!(request.selection(plan, 0).unwrap().tick, 0);
        assert_eq!(request.selection(plan, 30).unwrap().tick, 120);
        assert_eq!(request.selection(plan, 59).unwrap().tick, 236);
        assert!(request.selection(plan, 60).is_none());
        let spectator = Clip {
            view: "spectator".into(),
            start: 120,
            end: 240,
            ..request.clone()
        };
        let plan = spectator.validate(240, 2).unwrap();
        assert_eq!((plan.frames, plan.slot), (30, None));
        assert_eq!(spectator.selection(plan, 0).unwrap().tick, 120);

        let bad = [
            (
                Clip {
                    version: 2,
                    ..request.clone()
                },
                "version 2",
            ),
            (
                Clip {
                    profile: "other".into(),
                    ..request.clone()
                },
                "profile",
            ),
            (
                Clip {
                    view: "slot:3".into(),
                    ..request.clone()
                },
                "slot:N",
            ),
            (
                Clip {
                    size: [0, 256],
                    ..request.clone()
                },
                "0x256",
            ),
            (
                Clip {
                    fps: 0,
                    ..request.clone()
                },
                "divisor",
            ),
            (
                Clip {
                    fps: 7,
                    ..request.clone()
                },
                "divisor",
            ),
            (
                Clip {
                    fps: 240,
                    ..request.clone()
                },
                "divisor",
            ),
            (
                Clip {
                    start: 240,
                    end: 240,
                    ..request.clone()
                },
                "start < end",
            ),
            (
                Clip {
                    start: 0,
                    end: 1201,
                    ..request.clone()
                },
                "0 to 1199",
            ),
            (
                Clip {
                    start: 0,
                    end: 238,
                    ..request.clone()
                },
                "not a multiple",
            ),
        ];
        for (request, expected) in bad {
            let error = request.validate(1200, 2).unwrap_err();
            assert!(
                error.contains(expected),
                "{error} should contain {expected}"
            );
        }
    }

    #[test]
    fn clip_arguments_match_requested_route() {
        let request = clip(0, 240, 30);
        let silent = arguments(&request, None);
        let text: Vec<String> = silent
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(text.windows(2).any(|w| w == ["-s", "320x256"]));
        assert!(text.windows(2).any(|w| w == ["-framerate", "30"]));
        assert!(text.windows(2).any(|w| w == ["-map", "0:v"]));
        assert!(text.windows(2).any(|w| w == ["-c:v", "libx264"]));
        assert!(text.windows(2).any(|w| w == ["-crf", "14"]));
        assert!(text.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]));
        assert!(text.windows(2).any(|w| w == ["-preset", "fast"]));
        assert!(text.windows(2).any(|w| w == ["-f", "mp4"]));
        assert_eq!(text.last().map(String::as_str), Some("fd:"));
        assert!(
            !text
                .iter()
                .any(|a| matches!(a.as_str(), "lavfi" | "anullsrc" | "aac" | "-c:a" | "-b:a"))
        );
        assert!(!text.windows(2).any(|w| w == ["-map", "1:a"]));

        let audio = std::path::absolute("mix.wav").unwrap();
        let with_audio = arguments(&request, Some(&audio));
        let text: Vec<String> = with_audio
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(text.windows(2).any(|w| w == ["-f", "wav"]));
        assert!(text.windows(2).any(|w| w == ["-map", "1:a"]));
        assert!(text.windows(2).any(|w| w == ["-c:a", "aac"]));
        assert!(text.windows(2).any(|w| w == ["-b:a", "192k"]));
        assert!(text.contains(&audio.to_string_lossy().into_owned()));

        let odd = Clip {
            size: [321, 256],
            ..request.clone()
        };
        assert_eq!(pixel_format(&odd), "yuv444p");
        assert_eq!(pixel_format(&request), "yuv420p");
        let odd_text: Vec<String> = arguments(&odd, None)
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(odd_text.windows(2).any(|w| w == ["-pix_fmt", "yuv444p"]));
    }

    #[test]
    fn clip_movie_timescale_keeps_nonintegral_millisecond_audio() {
        let request = Clip {
            start: 1,
            end: 9,
            size: [322, 256],
            ..clip(1, 9, 30)
        };
        let plan = request.validate(15, 2).unwrap();
        assert_eq!((plan.frames, plan.period), (2, 4));
        let samples = usize::from(request.end - request.start) * crate::launch::MIX_FRAMES;
        assert_eq!(samples, 3200);
        assert_ne!(samples % (MIX_RATE as usize / 1000), 0);

        let audio = std::path::absolute("mix.wav").unwrap();
        let rate = MIX_RATE.to_string();
        for args in [arguments(&request, None), arguments(&request, Some(&audio))] {
            let text: Vec<String> = args
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let scale = text
                .windows(2)
                .position(|w| w[0] == "-movie_timescale" && w[1] == rate)
                .expect("shared mix-rate movie timescale");
            let format = text.windows(2).position(|w| w == ["-f", "mp4"]).unwrap();
            assert!(scale < format);
            assert_eq!(text.last().map(String::as_str), Some("fd:"));
        }
    }

    #[test]
    fn tool_validation_rejects_relative_and_missing_early() {
        let relative = validate_tool("ffmpeg.exe").unwrap_err();
        assert_eq!(
            (relative.exit, relative.reason, relative.field.as_str()),
            (2, "invalid_tool", "ffmpeg")
        );
        let dir = tempfile::tempdir().unwrap();
        let missing = std::path::absolute(dir.path().join("missing.exe")).unwrap();
        let error = validate_tool(missing.to_str().unwrap()).unwrap_err();
        assert_eq!(
            (error.exit, error.reason, error.field.as_str()),
            (5, "tool_unavailable", "ffmpeg")
        );
        let directory = std::path::absolute(dir.path()).unwrap();
        assert_eq!(
            validate_tool(directory.to_str().unwrap())
                .unwrap_err()
                .reason,
            "tool_unavailable"
        );
    }

    #[test]
    fn publish_with_preserves_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("clip.mp4"), b"existing").unwrap();
        let error = files::publish_with(dir.path(), "clip.mp4", |file| {
            file.write_all(b"replacement")
        })
        .unwrap_err();
        assert!(error.to_string().contains("clip.mp4"));
        assert_eq!(
            std::fs::read(dir.path().join("clip.mp4")).unwrap(),
            b"existing"
        );
        assert!(!dir.path().join("clip.mp4.partial").exists());
        files::publish_with(dir.path(), "new.mp4", |file| file.write_all(b"new")).unwrap();
        assert_eq!(std::fs::read(dir.path().join("new.mp4")).unwrap(), b"new");
        assert!(!dir.path().join("new.mp4.partial").exists());
    }

    #[test]
    fn fake_encoder_child() {
        let Ok(mode) = std::env::var("AX_CLIP_FAKE") else {
            return;
        };
        let mut stdin = std::io::stdin().lock();
        match mode.as_str() {
            "ok" => {
                let mut sink = Vec::new();
                let _ = stdin.read_to_end(&mut sink);
                std::process::exit(0);
            }
            "fail" => std::process::exit(7),
            "stall-input" => {
                std::thread::sleep(Duration::from_secs(30));
                std::process::exit(0);
            }
            "stall-finalize" => {
                let mut sink = Vec::new();
                let _ = stdin.read_to_end(&mut sink);
                std::thread::sleep(Duration::from_secs(30));
                std::process::exit(0);
            }
            "slow-input" => {
                let mut buf = [0u8; 4096];
                while stdin.read(&mut buf).unwrap_or(0) > 0 {
                    std::thread::sleep(Duration::from_millis(5));
                }
                std::process::exit(0);
            }
            "slow-output" => {
                let mut sink = Vec::new();
                let _ = stdin.read_to_end(&mut sink);
                let mut out = std::io::stdout().lock();
                for _ in 0..10 {
                    out.write_all(b"x").unwrap();
                    out.flush().unwrap();
                    std::thread::sleep(Duration::from_millis(40));
                }
                std::process::exit(0);
            }
            _ => std::process::exit(0),
        }
    }

    fn fake_encoder(mode: &str, timeout: Duration) -> (tempfile::TempDir, Encoder) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output.bin");
        let file = fs::File::create(&path).unwrap();
        let output = file.try_clone().unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "clip::tests::fake_encoder_child", "--nocapture"])
            .env("AX_CLIP_FAKE", mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(file))
            .stderr(Stdio::null());
        let encoder = Encoder::start(command, output, timeout).unwrap();
        (dir, encoder)
    }

    #[test]
    fn encoder_rejects_empty_output_before_publication() {
        let dir = tempfile::tempdir().unwrap();
        let mut failure = None;
        let published = files::publish_with(dir.path(), "clip.mp4", |file| {
            let output = file.try_clone().unwrap();
            let mut command = Command::new(std::env::current_exe().unwrap());
            command
                .args(["--exact", "clip::tests::fake_encoder_child", "--nocapture"])
                .env("AX_CLIP_FAKE", "ok")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let mut encoder = Encoder::start(command, output, Duration::from_secs(2)).unwrap();
            encoder.write_frame(vec![0; 1024]).unwrap();
            match encoder.finish() {
                Ok(()) => Ok(()),
                Err(error) => {
                    failure = Some(error);
                    Err(io::Error::other("empty encoder output"))
                }
            }
        });
        assert!(published.is_err());
        let error = failure.unwrap();
        assert_eq!(
            (error.exit, error.reason, error.field.as_str()),
            (5, "encoder_failed", "ffmpeg")
        );
        let detail = error.detail.unwrap();
        assert!(detail.contains("without writing any output"), "{detail}");
        assert!(!dir.path().join("clip.mp4").exists());
        assert!(!dir.path().join("clip.mp4.partial").exists());
    }

    #[test]
    fn encoder_success_and_failure_cleanup() {
        let (_dir, mut encoder) = fake_encoder("ok", Duration::from_secs(2));
        let returned = encoder.write_frame(vec![7; 8192]).unwrap();
        assert_eq!(returned, vec![7; 8192]);
        encoder.finish().unwrap();

        let (_dir, mut encoder) = fake_encoder("fail", Duration::from_secs(2));
        let error = match encoder.write_frame(vec![0; 8192]) {
            Ok(_) => encoder.finish().unwrap_err(),
            Err(error) => error,
        };
        assert_eq!(
            (error.exit, error.reason, error.field.as_str()),
            (5, "encoder_failed", "ffmpeg")
        );
    }

    #[test]
    fn encoder_bounds_stalls_and_allows_progress() {
        let (_dir, mut encoder) = fake_encoder("stall-input", Duration::from_millis(200));
        let start = Instant::now();
        let error = encoder.write_frame(vec![0; 256 * 1024]).unwrap_err();
        assert_eq!(error.reason, "encoder_timeout");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );

        let (_dir, mut encoder) = fake_encoder("stall-finalize", Duration::from_millis(200));
        let frame = encoder.write_frame(vec![0; 4096]).unwrap();
        assert_eq!(frame.len(), 4096);
        let start = Instant::now();
        let error = encoder.finish().unwrap_err();
        assert_eq!(error.reason, "encoder_timeout");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{:?}",
            start.elapsed()
        );

        let (_dir, mut encoder) = fake_encoder("slow-input", Duration::from_millis(600));
        let returned = encoder.write_frame(vec![0; 1024 * 1024]).unwrap();
        assert_eq!(returned.len(), 1024 * 1024);
        encoder.finish().unwrap();

        let (_dir, mut encoder) = fake_encoder("slow-output", Duration::from_millis(200));
        encoder.write_frame(vec![0; 1024]).unwrap();
        encoder.finish().unwrap();
    }
}
