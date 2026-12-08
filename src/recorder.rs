//! Screen recorder: captures a fixed screen region at a constant frame rate into a
//! Motion-JPEG AVI, optionally with microphone audio (PCM 16-bit mono 44.1 kHz via waveIn).

use crate::avi::{AudioFormat, AviWriter};
use crate::img::{encode_jpeg, Shot};
use crate::win::{self, Rect4};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
#[cfg(windows)]
use windows_sys::Win32::Media::Audio::*;
#[cfg(windows)]
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};

const MIN_DIM: i32 = 16;
const AUDIO_FORMAT: AudioFormat = AudioFormat {
    channels: 1,
    sample_rate: 44_100,
    bits: 16,
};
#[cfg(windows)]
const AUDIO_BUFFERS: usize = 8;
const AUDIO_BUFFER_BYTES: usize = 44_100 / 10 * 2; // 100 ms
const MAX_CAPTURE_FAILURES: u32 = 300;

#[cfg(not(windows))]
const WAVE_MAPPER: u32 = u32::MAX;

/// Microphone selection. `id == u32::MAX` (WAVE_MAPPER) is the system default input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
}

impl AudioDevice {
    /// The system default recording device.
    pub fn default_input() -> Self {
        AudioDevice {
            id: WAVE_MAPPER,
            name: "Dispositivo padrão".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    /// 1..=30 (clamped).
    pub fps: u32,
    /// JPEG quality 1..=100.
    pub jpeg_quality: u8,
    pub include_cursor: bool,
    pub audio: Option<AudioDevice>,
    /// Draw a translucent yellow disc under the mouse pointer.
    pub highlight_cursor: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            fps: 10,
            jpeg_quality: 75,
            include_cursor: true,
            audio: None,
            highlight_cursor: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RecordingSummary {
    pub path: PathBuf,
    /// Length of the video timeline (`frames / fps`).
    pub seconds: f32,
}

// ------------------------------------------------------------------ pure helpers

/// Round a size down to even numbers, at least 16 (JPEG/video friendly, constant across frames).
pub fn even_dims(w: i32, h: i32) -> (i32, i32) {
    ((w & !1).max(MIN_DIM), (h & !1).max(MIN_DIM))
}

/// Intersection of `r` with `bounds`; `None` when empty or degenerate.
pub fn fit_rect_in(bounds: Rect4, r: Rect4) -> Option<Rect4> {
    let (bx, by, bw, bh) = (
        bounds.0 as i64,
        bounds.1 as i64,
        bounds.2 as i64,
        bounds.3 as i64,
    );
    let (rx, ry, rw, rh) = (r.0 as i64, r.1 as i64, r.2 as i64, r.3 as i64);
    if bw <= 0 || bh <= 0 || rw <= 0 || rh <= 0 {
        return None;
    }
    let x0 = bx.max(rx);
    let y0 = by.max(ry);
    let x1 = (bx + bw).min(rx + rw);
    let y1 = (by + bh).min(ry + rh);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
}

/// Final capture rectangle: the request clamped to `bounds`, with even dimensions (>= 16) that
/// stay inside `bounds`. Errors when nothing of the request is on screen.
fn plan_capture(bounds: Rect4, area: Rect4) -> Result<Rect4, String> {
    let c = fit_rect_in(bounds, area).ok_or("A região de gravação está fora da tela")?;
    let (w, h) = even_dims(c.2, c.3);
    if w > bounds.2 || h > bounds.3 {
        return Err("A tela é pequena demais para gravar".into());
    }
    let x = c.0.min(bounds.0 + bounds.2 - w).max(bounds.0);
    let y = c.1.min(bounds.1 + bounds.3 - h).max(bounds.1);
    Ok((x, y, w, h))
}

/// Crop or pad (white) so the frame is exactly `w`x`h`.
fn conform(s: Shot, w: u32, h: u32) -> Shot {
    if s.w == w && s.h == h {
        return s;
    }
    let mut out = Shot::filled(w, h, [255, 255, 255, 255]);
    let cw = s.w.min(w) as usize * 4;
    for y in 0..s.h.min(h) as usize {
        let src = y * s.w as usize * 4;
        let dst = y * w as usize * 4;
        out.rgba[dst..dst + cw].copy_from_slice(&s.rgba[src..src + cw]);
    }
    out
}

/// Blend a translucent yellow disc centred at (`cx`, `cy`) (frame coordinates) into the frame.
pub fn draw_cursor_highlight(shot: &mut Shot, cx: i32, cy: i32) {
    const R: i32 = 20;
    const ALPHA: u32 = 100; // of 255
    const COLOR: [u32; 3] = [255, 230, 0];
    let (w, h) = (shot.w as i32, shot.h as i32);
    for y in (cy - R).max(0)..(cy + R + 1).min(h) {
        for x in (cx - R).max(0)..(cx + R + 1).min(w) {
            let (dx, dy) = (x - cx, y - cy);
            if dx * dx + dy * dy > R * R {
                continue;
            }
            let i = (y as usize * shot.w as usize + x as usize) * 4;
            for (c, col) in COLOR.iter().enumerate() {
                let old = shot.rgba[i + c] as u32;
                shot.rgba[i + c] = ((old * (255 - ALPHA) + col * ALPHA + 127) / 255) as u8;
            }
        }
    }
}

/// `<dir>\Video-YYYY-MM-DD_HHMMSS.avi`, made unique with `-2`, `-3`, ... and creating `dir`.
/// `time` is `[year, month, day, hour, minute, second]` (see `win::local_time_fields`).
pub fn default_video_name(dir: &str, time: [u16; 6]) -> PathBuf {
    if !dir.is_empty() {
        let _ = std::fs::create_dir_all(dir);
    }
    let stem = format!(
        "Video-{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        time[0], time[1], time[2], time[3], time[4], time[5]
    );
    let base = PathBuf::from(dir);
    let mut p = base.join(format!("{stem}.avi"));
    let mut n = 2;
    while p.exists() {
        p = base.join(format!("{stem}-{n}.avi"));
        n += 1;
    }
    p
}

// ------------------------------------------------------------------ audio (waveIn)

#[cfg(windows)]
/// Input devices usable for recording; empty when none.
pub fn list_audio_inputs() -> Vec<AudioDevice> {
    // SAFETY: plain winmm queries; the caps struct is a valid, writable out-parameter.
    let n = unsafe { waveInGetNumDevs() };
    let mut out = Vec::new();
    for id in 0..n {
        let mut caps = WAVEINCAPSW::default();
        let r = unsafe {
            waveInGetDevCapsW(
                id as usize,
                &mut caps,
                std::mem::size_of::<WAVEINCAPSW>() as u32,
            )
        };
        if r != 0 {
            continue;
        }
        let pname = caps.szPname; // copy: the struct is packed
        let len = pname.iter().position(|&c| c == 0).unwrap_or(pname.len());
        let name = String::from_utf16_lossy(&pname[..len]);
        out.push(AudioDevice { id, name });
    }
    out
}

#[cfg(windows)]
/// An open waveIn device with rotating buffers, polled via WHDR_DONE (no callbacks).
struct AudioIn {
    h: HWAVEIN,
    hdrs: Vec<*mut WAVEHDR>,
    _data: Vec<Box<[u8]>>,
    next: usize,
    running: bool,
}

#[cfg(windows)]
impl AudioIn {
    fn open(id: u32) -> Result<AudioIn, String> {
        let f = AUDIO_FORMAT;
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: f.channels,
            nSamplesPerSec: f.sample_rate,
            nAvgBytesPerSec: f.bytes_per_sec(),
            nBlockAlign: f.block_align() as u16,
            wBitsPerSample: f.bits,
            cbSize: 0,
        };
        let mut h: HWAVEIN = std::ptr::null_mut();
        // SAFETY: `fmt` outlives the call; `h` is a valid out-pointer; CALLBACK_NULL needs no callback.
        let r = unsafe { waveInOpen(&mut h, id, &fmt, 0, 0, CALLBACK_NULL) };
        if r != 0 || h.is_null() {
            return Err(format!("Não foi possível abrir o microfone (erro {r})"));
        }
        let mut a = AudioIn {
            h,
            hdrs: Vec::new(),
            _data: Vec::new(),
            next: 0,
            running: false,
        };
        for _ in 0..AUDIO_BUFFERS {
            let mut data = vec![0u8; AUDIO_BUFFER_BYTES].into_boxed_slice();
            let hdr = Box::into_raw(Box::new(WAVEHDR {
                lpData: data.as_mut_ptr(),
                dwBufferLength: AUDIO_BUFFER_BYTES as u32,
                ..WAVEHDR::default()
            }));
            a.hdrs.push(hdr); // owned by `a` from here: Drop frees it
            a._data.push(data); // heap block address is stable across the move
                                // SAFETY: `hdr` points to a live WAVEHDR whose buffer is kept alive by `a._data`.
            let r = unsafe { waveInPrepareHeader(a.h, hdr, std::mem::size_of::<WAVEHDR>() as u32) };
            if r != 0 {
                return Err(format!("Falha ao preparar o buffer de áudio (erro {r})"));
            }
            // SAFETY: header prepared above.
            let r = unsafe { waveInAddBuffer(a.h, hdr, std::mem::size_of::<WAVEHDR>() as u32) };
            if r != 0 {
                return Err(format!("Falha ao enfileirar o buffer de áudio (erro {r})"));
            }
        }
        Ok(a)
    }

    fn start(&mut self) -> Result<(), String> {
        if self.running {
            return Ok(());
        }
        // SAFETY: valid open handle.
        let r = unsafe { waveInStart(self.h) };
        if r != 0 {
            return Err(format!("Falha ao iniciar a captura de áudio (erro {r})"));
        }
        self.running = true;
        Ok(())
    }

    /// Stop capturing; the partially filled buffer is returned by the driver (harvest it next).
    fn stop(&mut self) {
        if self.running {
            // SAFETY: valid open handle.
            unsafe { waveInStop(self.h) };
            self.running = false;
        }
    }

    /// Pass every completed buffer, in order, to `sink` and requeue it.
    fn harvest<E>(&mut self, mut sink: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        for _ in 0..self.hdrs.len() {
            let hdr = self.hdrs[self.next];
            // SAFETY: `hdr` is a live prepared header; the driver updates dwFlags/dwBytesRecorded
            // asynchronously, hence volatile reads of single fields through the raw pointer.
            let done = unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*hdr).dwFlags)) }
                & WHDR_DONE
                != 0;
            if !done {
                break;
            }
            let n = unsafe { std::ptr::read_volatile(std::ptr::addr_of!((*hdr).dwBytesRecorded)) }
                as usize;
            let n = n.min(AUDIO_BUFFER_BYTES);
            // SAFETY: the buffer is AUDIO_BUFFER_BYTES long and owned by `self._data`.
            let res = sink(&self._data[self.next][..n]);
            // Requeue even on sink error so teardown stays consistent.
            unsafe { waveInAddBuffer(self.h, hdr, std::mem::size_of::<WAVEHDR>() as u32) };
            self.next = (self.next + 1) % self.hdrs.len();
            res?;
        }
        Ok(())
    }
}

#[cfg(windows)]
impl Drop for AudioIn {
    fn drop(&mut self) {
        // SAFETY: reset returns all queued buffers, after which they can be unprepared and freed;
        // every header was created by Box::into_raw in `open`.
        unsafe {
            waveInReset(self.h);
            for &hdr in &self.hdrs {
                waveInUnprepareHeader(self.h, hdr, std::mem::size_of::<WAVEHDR>() as u32);
                drop(Box::from_raw(hdr));
            }
            waveInClose(self.h);
        }
    }
}

// ------------------------------------------------------------------ audio (PulseAudio/PipeWire)

/// Input devices usable for recording (`pactl`, monitors of outputs excluded); empty when none.
#[cfg(not(windows))]
pub fn list_audio_inputs() -> Vec<AudioDevice> {
    audio_sources()
        .into_iter()
        .enumerate()
        .map(|(i, name)| AudioDevice { id: i as u32, name })
        .collect()
}

#[cfg(not(windows))]
fn audio_sources() -> Vec<String> {
    let Ok(out) = Command::new("pactl")
        .args(["list", "short", "sources"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.split('\t').nth(1))
        .filter(|n| !n.ends_with(".monitor"))
        .map(str::to_string)
        .collect()
}

/// A `parecord` child streaming raw 16-bit mono PCM. A reader thread drops the data while the
/// recording is paused, so a paused span never reaches the file.
#[cfg(not(windows))]
struct AudioIn {
    child: Child,
    buf: Arc<Mutex<Vec<u8>>>,
    capturing: Arc<AtomicBool>,
    reader: Option<JoinHandle<()>>,
}

#[cfg(not(windows))]
impl AudioIn {
    fn open(id: u32) -> Result<AudioIn, String> {
        let f = AUDIO_FORMAT;
        let mut cmd = Command::new("parecord");
        cmd.args([
            "--raw",
            "--format=s16le",
            &format!("--rate={}", f.sample_rate),
            &format!("--channels={}", f.channels),
        ]);
        if id != WAVE_MAPPER {
            let name = audio_sources()
                .into_iter()
                .nth(id as usize)
                .ok_or("Microfone não encontrado")?;
            cmd.arg(format!("--device={name}"));
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Não foi possível abrir o microfone (parecord): {e}"))?;
        let mut out = child.stdout.take().ok_or("parecord sem saída")?;
        let buf = Arc::new(Mutex::new(Vec::new()));
        let capturing = Arc::new(AtomicBool::new(false));
        let (b, c) = (buf.clone(), capturing.clone());
        let reader = std::thread::spawn(move || {
            use std::io::Read;
            let mut chunk = [0u8; 4096];
            while let Ok(n) = out.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                if c.load(Ordering::SeqCst) {
                    b.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .extend_from_slice(&chunk[..n]);
                }
            }
        });
        Ok(AudioIn {
            child,
            buf,
            capturing,
            reader: Some(reader),
        })
    }

    fn start(&mut self) -> Result<(), String> {
        self.capturing.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn stop(&mut self) {
        self.capturing.store(false, Ordering::SeqCst);
    }

    /// Pass the PCM received so far, in whole samples and `AUDIO_BUFFER_BYTES` pieces, to `sink`.
    fn harvest<E>(&mut self, mut sink: impl FnMut(&[u8]) -> Result<(), E>) -> Result<(), E> {
        let data = {
            let mut b = self.buf.lock().unwrap_or_else(|e| e.into_inner());
            let whole = b.len() & !1;
            b.drain(..whole).collect::<Vec<u8>>()
        };
        for piece in data.chunks(AUDIO_BUFFER_BYTES) {
            sink(piece)?;
        }
        Ok(())
    }
}

#[cfg(not(windows))]
impl Drop for AudioIn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

// ------------------------------------------------------------------ recorder

/// Recording time excluding paused spans.
struct Clock {
    accum: Duration,
    running_since: Option<Instant>,
}

impl Clock {
    fn active(&self) -> Duration {
        self.accum + self.running_since.map_or(Duration::ZERO, |t| t.elapsed())
    }
}

struct Shared {
    stop: AtomicBool,
    finished: AtomicBool,
    clock: Mutex<Clock>,
}

impl Shared {
    fn clock(&self) -> std::sync::MutexGuard<'_, Clock> {
        self.clock.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Recorder {
    shared: Arc<Shared>,
    handle: Option<JoinHandle<Result<RecordingSummary, String>>>,
}

impl Recorder {
    /// Open the output file (and microphone) and start recording `area` in a worker thread.
    pub fn start(path: PathBuf, area: Rect4, opts: Options) -> Result<Recorder, String> {
        let rect = plan_capture(win::virtual_screen(), area)?;
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            clock: Mutex::new(Clock {
                accum: Duration::ZERO,
                running_since: None,
            }),
        });
        let (tx, rx) = mpsc::channel::<Result<(), String>>();
        let sh = shared.clone();
        let handle = std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let r = worker(&sh, path, rect, opts, &tx);
                if let Err(e) = &r {
                    let _ = tx.send(Err(e.clone())); // no-op if start already got its answer
                }
                sh.finished.store(true, Ordering::SeqCst);
                r
            })
            .map_err(|e| format!("Não foi possível iniciar a gravação: {e}"))?;
        match rx.recv() {
            Ok(Ok(())) => Ok(Recorder {
                shared,
                handle: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                let _ = handle.join();
                Err("A gravação terminou inesperadamente".into())
            }
        }
    }

    pub fn pause(&self) {
        let mut c = self.shared.clock();
        if let Some(t) = c.running_since.take() {
            c.accum += t.elapsed();
        }
    }

    pub fn resume(&self) {
        let mut c = self.shared.clock();
        if c.running_since.is_none() && !self.shared.stop.load(Ordering::SeqCst) {
            c.running_since = Some(Instant::now());
        }
    }

    pub fn is_paused(&self) -> bool {
        self.shared.clock().running_since.is_none()
    }

    /// Recording time, not counting pauses.
    pub fn elapsed(&self) -> Duration {
        self.shared.clock().active()
    }

    /// False once the worker has ended (stopped, or failed on an I/O error: `stop` reports it).
    pub fn is_running(&self) -> bool {
        !self.shared.finished.load(Ordering::SeqCst)
    }

    /// Stop, finalise the file and report what was written (or the first error that occurred).
    pub fn stop(mut self) -> Result<RecordingSummary, String> {
        self.join()
    }

    fn join(&mut self) -> Result<RecordingSummary, String> {
        // Freeze the clock first: the worker fills late frames from `active()`, which must not
        // keep growing while the file is being finalised.
        self.pause();
        self.shared.stop.store(true, Ordering::SeqCst);
        match self.handle.take() {
            Some(h) => h
                .join()
                .unwrap_or_else(|_| Err("A gravação falhou inesperadamente".into())),
            None => Err("A gravação já foi encerrada".into()),
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if self.handle.is_some() {
            let _ = self.join();
        }
    }
}

struct Frames {
    rect: Rect4,
    opts: Options,
}

impl Frames {
    fn grab(&self) -> Result<Vec<u8>, String> {
        let (x, y, w, h) = self.rect;
        let shot = win::capture_rect(x, y, w, h, self.opts.include_cursor)?;
        let mut shot = conform(shot, w as u32, h as u32);
        if self.opts.highlight_cursor {
            let (px, py) = win::cursor_pos();
            draw_cursor_highlight(&mut shot, px - x, py - y);
        }
        encode_jpeg(&shot, self.opts.jpeg_quality)
    }
}

fn worker(
    sh: &Shared,
    path: PathBuf,
    rect: Rect4,
    mut opts: Options,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Result<RecordingSummary, String> {
    opts.fps = opts.fps.clamp(1, 30);
    opts.jpeg_quality = opts.jpeg_quality.clamp(1, 100);
    let fps = opts.fps;
    let io_err = |e: std::io::Error| format!("Erro ao gravar o arquivo de vídeo: {e}");

    let mut audio = match &opts.audio {
        Some(d) => Some(AudioIn::open(d.id)?),
        None => None,
    };
    let file = std::fs::File::create(&path)
        .map_err(|e| format!("Não foi possível criar {}: {e}", path.display()))?;
    let out = BufWriter::with_capacity(1 << 20, file);
    let (w, h) = (rect.2 as u32, rect.3 as u32);
    let mut avi = if audio.is_some() {
        AviWriter::with_audio(out, w, h, fps, AUDIO_FORMAT)
    } else {
        AviWriter::new(out, w, h, fps)
    }
    .map_err(io_err)?;
    let frames = Frames { rect, opts };

    // SAFETY: balanced with timeEndPeriod below; only raises the timer resolution.
    #[cfg(windows)]
    unsafe {
        timeBeginPeriod(1)
    };
    let result = record_loop(sh, &frames, &mut avi, &mut audio, ready);
    #[cfg(windows)]
    unsafe {
        timeEndPeriod(1)
    };
    drop(audio);

    {
        // Freeze the clock so `elapsed()` stays put after the worker ended.
        let mut c = sh.clock();
        if let Some(t) = c.running_since.take() {
            c.accum += t.elapsed();
        }
    }
    let n = avi.frames() as u32;
    let fin = avi.finish().and_then(|mut o| o.flush());
    result?;
    fin.map_err(io_err)?;
    Ok(RecordingSummary {
        path,
        seconds: n as f32 / fps as f32,
    })
}

fn record_loop<W: std::io::Write + std::io::Seek>(
    sh: &Shared,
    frames: &Frames,
    avi: &mut AviWriter<W>,
    audio: &mut Option<AudioIn>,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Result<(), String> {
    let fps = frames.opts.fps as u128;
    let io_err = |e: std::io::Error| format!("Erro ao gravar o arquivo de vídeo: {e}");
    let mut last: Option<Vec<u8>> = None;
    let mut failures = 0u32;
    let mut n: u128 = 0; // frames written

    if let Some(a) = audio.as_mut() {
        a.start()?;
    }
    sh.clock().running_since = Some(Instant::now());
    let _ = ready.send(Ok(()));

    loop {
        let stopping = sh.stop.load(Ordering::SeqCst);
        let (active, running) = {
            let c = sh.clock();
            (c.active(), c.running_since.is_some())
        };

        // Audio: record while running; on pause, stop the device so the paused span is never
        // captured (the partial buffer from before the pause is still written).
        if let Some(a) = audio.as_mut() {
            if running && !stopping {
                a.start()?;
            } else {
                a.stop();
            }
            a.harvest(|pcm| avi.add_audio(pcm)).map_err(io_err)?;
        }

        // Frame k is due at k / fps of active time; frame 0 is due immediately.
        let due = active.as_micros() * fps / 1_000_000 + 1;
        if n < due {
            // Late: repeat the previous picture for the missed slots, then grab a fresh one.
            if let Some(prev) = &last {
                while n + 1 < due {
                    avi.add_frame(prev).map_err(io_err)?;
                    n += 1;
                }
            }
            match frames.grab() {
                Ok(j) => {
                    failures = 0;
                    avi.add_frame(&j).map_err(io_err)?;
                    last = Some(j);
                    n += 1;
                }
                Err(e) => {
                    failures += 1;
                    if failures >= MAX_CAPTURE_FAILURES {
                        return Err(e);
                    }
                    // Transient failure (e.g. secure desktop): hold the previous picture.
                    match &last {
                        Some(prev) => {
                            avi.add_frame(prev).map_err(io_err)?;
                            n += 1;
                        }
                        None => std::thread::sleep(Duration::from_millis(10)),
                    }
                }
            }
            if stopping && n > 0 {
                break;
            }
            continue;
        }
        if stopping {
            break;
        }
        // Sleep until the next frame is due (at most 10 ms so audio and pause/stop stay responsive).
        let wait = if running {
            let next = Duration::from_micros((n * 1_000_000 / fps) as u64);
            next.saturating_sub(active).min(Duration::from_millis(10))
        } else {
            Duration::from_millis(10)
        };
        std::thread::sleep(wait.max(Duration::from_millis(1)));
    }

    if let Some(a) = audio.as_mut() {
        a.stop();
        a.harvest(|pcm| avi.add_audio(pcm)).map_err(io_err)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avi::{inspect, inspect_full};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("zash-rec-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn region() -> Rect4 {
        let v = win::virtual_screen();
        (v.0, v.1, 160, 120)
    }

    fn opts(fps: u32) -> Options {
        Options {
            fps,
            jpeg_quality: 70,
            include_cursor: false,
            audio: None,
            highlight_cursor: false,
        }
    }

    /// Every frame chunk must be a complete JPEG (SOI ... EOI).
    fn check_jpegs(bytes: &[u8], frames: &[(usize, usize)]) {
        for &(o, l) in frames {
            assert!(l >= 4);
            assert_eq!(&bytes[o..o + 2], &[0xFF, 0xD8], "SOI");
            assert_eq!(&bytes[o + l - 2..o + l], &[0xFF, 0xD9], "EOI");
        }
    }

    #[test]
    fn even_dims_rounds_down_with_floor() {
        assert_eq!(even_dims(161, 121), (160, 120));
        assert_eq!(even_dims(160, 120), (160, 120));
        assert_eq!(even_dims(3, 5), (16, 16));
        assert_eq!(even_dims(17, 1000), (16, 1000));
        assert_eq!(even_dims(-4, 0), (16, 16));
    }

    #[test]
    fn fit_rect_in_clamps_and_rejects() {
        let b = (-100, 0, 1000, 500);
        assert_eq!(fit_rect_in(b, (0, 0, 10, 10)), Some((0, 0, 10, 10)));
        assert_eq!(
            fit_rect_in(b, (-150, -20, 100, 100)),
            Some((-100, 0, 50, 80))
        );
        assert_eq!(
            fit_rect_in(b, (850, 450, 200, 200)),
            Some((850, 450, 50, 50))
        );
        assert_eq!(fit_rect_in(b, (900, 0, 10, 10)), None); // starts at the right edge
        assert_eq!(fit_rect_in(b, (0, 500, 10, 10)), None);
        assert_eq!(fit_rect_in(b, (0, 0, 0, 10)), None);
        assert_eq!(fit_rect_in(b, (0, 0, -5, 10)), None);
        assert_eq!(fit_rect_in((0, 0, 0, 0), (0, 0, 10, 10)), None);
        assert_eq!(
            fit_rect_in((0, 0, i32::MAX, i32::MAX), (i32::MAX - 5, 0, i32::MAX, 5)),
            Some((i32::MAX - 5, 0, 5, 5))
        ); // no overflow
    }

    #[test]
    fn plan_capture_stays_even_and_inside() {
        let b = (0, 0, 1920, 1080);
        assert_eq!(
            plan_capture(b, (10, 10, 161, 121)).unwrap(),
            (10, 10, 160, 120)
        );
        // clamped on the right edge: width 5 -> 16, shifted left to remain on screen
        assert_eq!(
            plan_capture(b, (1915, 10, 100, 100)).unwrap(),
            (1904, 10, 16, 100)
        );
        assert!(plan_capture(b, (5000, 5000, 100, 100)).is_err());
        assert!(plan_capture((0, 0, 10, 10), (0, 0, 10, 10)).is_err());
    }

    #[test]
    fn conform_crops_and_pads() {
        let s = Shot::filled(10, 6, [1, 2, 3, 255]);
        let c = conform(s.clone(), 16, 4);
        assert_eq!((c.w, c.h, c.rgba.len()), (16, 4, 16 * 4 * 4));
        assert_eq!(&c.rgba[..4], &[1, 2, 3, 255]); // copied area
        assert_eq!(&c.rgba[10 * 4..10 * 4 + 4], &[255, 255, 255, 255]); // padding
        let same = conform(s, 10, 6);
        assert_eq!((same.w, same.h), (10, 6));
    }

    #[test]
    fn cursor_highlight_blends_inside_disc_only() {
        let mut s = Shot::filled(100, 100, [0, 0, 0, 255]);
        draw_cursor_highlight(&mut s, 50, 50);
        let px = |x: usize, y: usize| s.rgba[(y * 100 + x) * 4..(y * 100 + x) * 4 + 3].to_vec();
        assert!(px(50, 50)[0] > 50 && px(50, 50)[2] == 0);
        assert_eq!(px(5, 5), vec![0, 0, 0]);
        // near the edge and outside the frame must not panic
        draw_cursor_highlight(&mut s, -10, 105);
        draw_cursor_highlight(&mut s, 1000, 1000);
    }

    #[test]
    fn default_video_name_is_unique_and_creates_dir() {
        let root = tmp("names");
        let dir = root.join("sub").join("videos");
        let t = [2026, 3, 7, 9, 5, 1];
        let p1 = default_video_name(dir.to_str().unwrap(), t);
        assert!(dir.is_dir());
        assert_eq!(
            p1.file_name().unwrap().to_str().unwrap(),
            "Video-2026-03-07_090501.avi"
        );
        std::fs::write(&p1, b"x").unwrap();
        let p2 = default_video_name(dir.to_str().unwrap(), t);
        assert_eq!(
            p2.file_name().unwrap().to_str().unwrap(),
            "Video-2026-03-07_090501-2.avi"
        );
        std::fs::write(&p2, b"x").unwrap();
        let p3 = default_video_name(dir.to_str().unwrap(), t);
        assert_eq!(
            p3.file_name().unwrap().to_str().unwrap(),
            "Video-2026-03-07_090501-3.avi"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn real_recording_produces_valid_mjpeg_avi() {
        #[cfg(not(windows))]
        if win::continuous_capture().is_err() {
            println!("skipped: continuous capture needs an X11 session");
            return;
        }
        let dir = tmp("real");
        let path = dir.join("a.avi");
        let rec = Recorder::start(path.clone(), region(), opts(10)).expect("start");
        assert!(!rec.is_paused());
        std::thread::sleep(Duration::from_millis(1200));
        assert!(rec.elapsed() >= Duration::from_millis(1100));
        let sum = rec.stop().expect("stop");
        assert_eq!(sum.path, path);

        let bytes = std::fs::read(&path).unwrap();
        let info = inspect_full(&bytes).unwrap();
        assert!(
            (8..=16).contains(&info.frames.len()),
            "frames {}",
            info.frames.len()
        );
        assert_eq!((info.width, info.height, info.fps), (160, 120, 10));
        assert_eq!(info.total_frames as usize, info.frames.len());
        assert_eq!((info.streams, info.audio_chunks.len()), (1, 0));
        assert!((sum.seconds - info.frames.len() as f32 / 10.0).abs() < 1e-3);
        assert_eq!(info.width % 2 + info.height % 2, 0);
        check_jpegs(&bytes, &info.frames);
        // all frames decode at the same size
        for &(o, l) in &info.frames {
            let d = crate::img::decode(&bytes[o..o + l]).unwrap();
            assert_eq!((d.w, d.h), (160, 120));
        }
        let (w, h, fps, fr) = inspect(&bytes).unwrap();
        assert_eq!((w, h, fps, fr.len()), (160, 120, 10, info.frames.len()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odd_region_gets_even_dimensions() {
        #[cfg(not(windows))]
        if win::continuous_capture().is_err() {
            println!("skipped: continuous capture needs an X11 session");
            return;
        }
        let dir = tmp("odd");
        let path = dir.join("o.avi");
        let v = win::virtual_screen();
        let mut o = opts(10);
        o.highlight_cursor = true;
        o.include_cursor = true;
        let rec = Recorder::start(path.clone(), (v.0, v.1, 161, 123), o).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        rec.stop().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let info = inspect_full(&bytes).unwrap();
        assert!(info.frames.len() >= 2);
        assert_eq!((info.width, info.height), (160, 122));
        check_jpegs(&bytes, &info.frames);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pause_time_is_not_in_the_timeline() {
        #[cfg(not(windows))]
        if win::continuous_capture().is_err() {
            println!("skipped: continuous capture needs an X11 session");
            return;
        }
        let dir = tmp("pause");
        let path = dir.join("p.avi");
        let rec = Recorder::start(path.clone(), region(), opts(10)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        rec.pause();
        assert!(rec.is_paused());
        let at_pause = rec.elapsed();
        std::thread::sleep(Duration::from_millis(1000));
        assert!(
            rec.elapsed() - at_pause < Duration::from_millis(20),
            "clock must freeze"
        );
        rec.resume();
        assert!(!rec.is_paused());
        std::thread::sleep(Duration::from_millis(500));
        let sum = rec.stop().unwrap();
        assert!((sum.seconds - 1.0).abs() <= 0.4, "seconds {}", sum.seconds);
        let bytes = std::fs::read(&path).unwrap();
        let info = inspect_full(&bytes).unwrap();
        assert_eq!(info.total_frames as usize, info.frames.len());
        let secs = info.frames.len() as f32 / info.fps as f32;
        assert!((secs - 1.0).abs() <= 0.4, "file duration {secs}");
        check_jpegs(&bytes, &info.frames);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dropping_recorder_leaves_valid_file() {
        #[cfg(not(windows))]
        if win::continuous_capture().is_err() {
            println!("skipped: continuous capture needs an X11 session");
            return;
        }
        let dir = tmp("drop");
        let path = dir.join("d.avi");
        let rec = Recorder::start(path.clone(), region(), opts(15)).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        drop(rec);
        let bytes = std::fs::read(&path).unwrap();
        let info = inspect_full(&bytes).unwrap();
        assert!(info.frames.len() >= 3, "frames {}", info.frames.len());
        assert_eq!(info.total_frames as usize, info.frames.len());
        check_jpegs(&bytes, &info.frames);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn immediate_stop_still_writes_one_frame() {
        #[cfg(not(windows))]
        if win::continuous_capture().is_err() {
            println!("skipped: continuous capture needs an X11 session");
            return;
        }
        let dir = tmp("imm");
        let path = dir.join("i.avi");
        Recorder::start(path.clone(), region(), opts(30))
            .unwrap()
            .stop()
            .unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(!inspect_full(&bytes).unwrap().frames.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_reports_errors_in_portuguese() {
        let dir = tmp("err");
        // missing parent directory
        let bad = dir.join("nope").join("x.avi");
        let e = Recorder::start(bad, region(), opts(10))
            .err()
            .expect("must fail");
        assert!(e.contains("Não foi possível criar"), "{e}");
        // off-screen region
        let v = win::virtual_screen();
        let e = Recorder::start(
            dir.join("y.avi"),
            (v.0 + v.2 + 500, v.1, 100, 100),
            opts(10),
        )
        .err()
        .expect("must fail");
        assert!(e.contains("fora da tela"), "{e}");
        assert!(!dir.join("y.avi").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_audio_inputs_has_named_devices() {
        for d in list_audio_inputs() {
            assert!(d.id != WAVE_MAPPER);
        }
    }

    #[test]
    fn audio_recording_interleaves_pcm() {
        #[cfg(not(windows))]
        if win::continuous_capture().is_err() {
            println!("skipped: continuous capture needs an X11 session");
            return;
        }
        let devs = list_audio_inputs();
        if devs.is_empty() {
            println!("skipped: no audio device");
            return;
        }
        let dir = tmp("audio");
        let path = dir.join("au.avi");
        let mut o = opts(10);
        o.audio = Some(AudioDevice::default_input());
        let rec = match Recorder::start(path.clone(), region(), o) {
            Ok(r) => r,
            Err(e) if e.contains("microfone") => {
                println!("skipped: audio device cannot be opened ({e})");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        std::thread::sleep(Duration::from_millis(1000));
        rec.pause();
        std::thread::sleep(Duration::from_millis(600));
        rec.resume();
        std::thread::sleep(Duration::from_millis(500));
        let sum = rec.stop().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let info = inspect_full(&bytes).unwrap();
        assert!(info.audio_bytes > 0);
        assert_eq!(info.streams, 2);
        assert_eq!(info.audio, Some(AUDIO_FORMAT));
        assert_eq!(info.audio_bytes % 2, 0);
        let audio_secs = info.audio_bytes as f32 / AUDIO_FORMAT.bytes_per_sec() as f32;
        // ~1.5 s recorded, 0.6 s paused must be absent
        assert!((audio_secs - 1.5).abs() < 0.5, "audio seconds {audio_secs}");
        assert!(
            (sum.seconds - 1.5).abs() < 0.5,
            "video seconds {}",
            sum.seconds
        );
        check_jpegs(&bytes, &info.frames);
        // idx1 mixes both streams and points at the right chunks
        for e in &info.index {
            let at = info.movi_tag + e.offset as usize;
            assert_eq!(&bytes[at..at + 4], &e.id);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
