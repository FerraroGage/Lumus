//! Keeps the voice and dictation models loaded, so an answer starts in a moment instead of seconds.
//!
//! The engine is a library. It is loaded by a second copy of this program, so that a crash in it
//! costs one sentence and not the app. Its settings are written at fixed places, which only fit
//! the version they were taken from. With any other version the slower way is used.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout};

/// First argument that turns this program into the helper.
pub const VOICE: &str = "--voice";
/// The engine version the places below belong to.
pub const KNOWN: &str = "2.0.4";
const MOST: usize = 60_000_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    pub library: PathBuf,
    /// Speaks when true, listens otherwise.
    pub speaks: bool,
    pub files: Vec<PathBuf>,
    pub threads: i32,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    pub voice: i32,
}

struct Running {
    setup: Setup,
    _child: Child,
    to: ChildStdin,
    from: ChildStdout,
}

/// One helper with one model.
#[derive(Default)]
pub struct Keeper {
    it: tokio::sync::Mutex<Option<Running>>,
    broken: AtomicBool,
}

impl Keeper {
    /// None means the slower way has to do it.
    pub async fn ask(&self, setup: Setup, body: &[u8]) -> Option<Result<Vec<u8>>> {
        let program = crate::proc::helper()?;
        if self.broken.load(Ordering::Relaxed) || !cfg!(windows) || !setup.library.is_file() {
            return None;
        }
        let mut place = self.it.lock().await;
        // Taken out while it works. Whoever gives up halfway leaves nothing behind that is out of step.
        let mut run = match place.take().filter(|r| r.setup == setup) {
            Some(r) => r,
            None => match Self::begin(program, setup).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!("the voice helper did not start: {e:#}");
                    self.broken.store(true, Ordering::Relaxed);
                    return None;
                }
            },
        };
        match run.pass(body).await {
            Ok(r) => {
                *place = Some(run);
                Some(r)
            }
            Err(e) => {
                tracing::warn!("the voice helper stopped: {e:#}");
                None
            }
        }
    }

    async fn begin(program: &std::path::Path, setup: Setup) -> Result<Running> {
        let mut c = tokio::process::Command::new(program);
        c.arg(VOICE).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        crate::proc::prepare(&mut c);
        let mut child = c.spawn()?;
        let to = child.stdin.take().context("no way in")?;
        let from = child.stdout.take().context("no way out")?;
        let first = serde_json::to_vec(&setup)?;
        let mut r = Running { setup, _child: child, to, from };
        r.pass(&first).await??;
        Ok(r)
    }

    pub async fn runs(&self) -> bool {
        self.it.lock().await.is_some()
    }

    pub async fn stop(&self) {
        self.it.lock().await.take();
    }
}

impl Running {
    /// The outer error means that the helper is gone, the inner one that it could not do this.
    async fn pass(&mut self, body: &[u8]) -> Result<Result<Vec<u8>>> {
        let work = async {
            self.to.write_all(&(body.len() as u32).to_le_bytes()).await?;
            self.to.write_all(body).await?;
            self.to.flush().await?;
            let ok = self.from.read_u8().await?;
            let n = self.from.read_u32_le().await? as usize;
            anyhow::ensure!(ok < 2 && n < MOST, "it answered nonsense");
            let mut b = vec![0; n];
            self.from.read_exact(&mut b).await?;
            anyhow::Ok((ok == 1, b))
        };
        let (ok, b) = tokio::time::timeout(std::time::Duration::from_secs(60), work).await.context("it took too long")??;
        Ok(if ok { Ok(b) } else { Err(anyhow::anyhow!("{}", String::from_utf8_lossy(&b))) })
    }
}

/// The helper itself. Ends when nobody writes to it any more.
pub fn voice_main() -> ! {
    use std::io::{Read, Write};
    fn next(i: &mut impl Read) -> Option<Vec<u8>> {
        let mut n = [0u8; 4];
        i.read_exact(&mut n).ok()?;
        let n = u32::from_le_bytes(n) as usize;
        let mut b = vec![0; (n < MOST).then_some(n)?];
        i.read_exact(&mut b).ok()?;
        Some(b)
    }
    let (mut i, mut o) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut model = None;
    while let Some(b) = next(&mut i) {
        let r = match &model {
            None => serde_json::from_slice::<Setup>(&b).map_err(anyhow::Error::from).and_then(|s| engine::Model::load(&s)).map(|m| {
                model = Some(m);
                vec![]
            }),
            Some(m) => m.run(&b),
        };
        let (ok, b) = match r {
            Ok(b) => (1u8, b),
            Err(e) => (0, format!("{e:#}").into_bytes()),
        };
        let mut all = vec![ok];
        all.extend((b.len() as u32).to_le_bytes());
        all.extend(b);
        if o.write_all(&all).and_then(|_| o.flush()).is_err() {
            break;
        }
    }
    std::process::exit(0)
}

#[cfg(windows)]
pub mod engine {
    use super::*;
    use std::ffi::{c_char, c_void, CStr, CString};
    use windows::core::{s, HSTRING, PCSTR};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};

    #[repr(C)]
    struct Sound {
        samples: *const f32,
        n: i32,
        rate: i32,
    }
    #[repr(C)]
    struct Heard {
        text: *const c_char,
    }
    type Make = unsafe extern "C" fn(*const c_void) -> *mut c_void;
    type Free = unsafe extern "C" fn(*const c_void);

    /// Settings for the engine: zeros, with values at the places taken from its header.
    struct Block {
        words: Vec<u64>,
        keep: Vec<CString>,
    }
    impl Block {
        fn new(size: usize) -> Self {
            Self { words: vec![0; size.div_ceil(8)], keep: vec![] }
        }
        fn put<T: Copy>(&mut self, at: usize, v: T) {
            assert!(at + size_of::<T>() <= self.words.len() * 8 && at % align_of::<T>() == 0);
            // Inside the block and aligned, as checked above.
            unsafe { self.words.as_mut_ptr().cast::<u8>().add(at).cast::<T>().write(v) }
        }
        fn text(&mut self, at: usize, s: &str) -> Result<()> {
            let c = CString::new(s)?;
            self.put(at, c.as_ptr());
            self.keep.push(c);
            Ok(())
        }
        fn at(&self) -> *const c_void {
            self.words.as_ptr().cast()
        }
    }

    pub struct Model {
        lib: HMODULE,
        it: *mut c_void,
        speaks: bool,
    }

    unsafe fn call<T: Copy>(lib: HMODULE, name: PCSTR) -> Result<T> {
        assert_eq!(size_of::<T>(), size_of::<usize>());
        let f = unsafe { GetProcAddress(lib, name) }.context("the voice engine lacks a function")?;
        Ok(unsafe { std::mem::transmute_copy(&f) })
    }

    impl Model {
        pub fn load(s: &Setup) -> Result<Self> {
            // Looks for its other libraries beside itself, not in Windows, which has an older one.
            let lib = unsafe { LoadLibraryExW(&HSTRING::from(s.library.as_os_str()), None, LOAD_WITH_ALTERED_SEARCH_PATH) }?;
            let version: unsafe extern "C" fn() -> *const c_char = unsafe { call(lib, s!("SherpaOnnxGetVersionStr")) }?;
            let version = unsafe { CStr::from_ptr(version()) }.to_string_lossy().into_owned();
            anyhow::ensure!(version == KNOWN, "version {version} is not known here");
            let files: Vec<String> = s.files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
            let (mut b, make) = if s.speaks {
                anyhow::ensure!(files.len() == 7, "the voice needs seven files");
                let mut b = Block::new(456);
                for (n, f) in files.iter().enumerate() {
                    b.text(368 + n * 8, f)?;
                }
                b.put(56, s.threads);
                b.text(64, "cpu")?;
                b.put(432, 1i32);
                b.put(448, 0.2f32);
                (b, s!("SherpaOnnxCreateOfflineTts"))
            } else {
                anyhow::ensure!(files.len() == 4, "dictation needs four files");
                let mut b = Block::new(640);
                b.put(0, 16000i32);
                b.put(4, 80i32);
                for (at, f) in [8, 16, 24, 104].into_iter().zip(&files) {
                    b.text(at, f)?;
                }
                b.put(112, s.threads);
                b.text(120, "cpu")?;
                b.text(128, "nemo_transducer")?;
                b.text(544, "greedy_search")?;
                (b, s!("SherpaOnnxCreateOfflineRecognizer"))
            };
            // A little room behind it costs nothing.
            b.words.extend([0; 32]);
            let make: Make = unsafe { call(lib, make) }?;
            let it = unsafe { make(b.at()) };
            anyhow::ensure!(!it.is_null(), "the model could not be loaded");
            Ok(Self { lib, it, speaks: s.speaks })
        }

        pub fn run(&self, body: &[u8]) -> Result<Vec<u8>> {
            if self.speaks {
                self.speak(&serde_json::from_slice(body)?)
            } else {
                self.hear(body)
            }
        }

        fn speak(&self, l: &Line) -> Result<Vec<u8>> {
            let mut b = Block::new(104);
            b.put(0, 0.2f32);
            b.put(4, 1.08f32);
            b.put(8, l.voice);
            b.put(40, 5i32);
            b.text(48, r#"{"lang":"en"}"#)?;
            let text = CString::new(l.text.replace('\0', ""))?;
            type Say = unsafe extern "C" fn(*const c_void, *const c_char, *const c_void, *const c_void, *mut c_void) -> *const Sound;
            unsafe {
                let say: Say = call(self.lib, s!("SherpaOnnxOfflineTtsGenerateWithConfig"))?;
                let free: Free = call(self.lib, s!("SherpaOnnxDestroyOfflineTtsGeneratedAudio"))?;
                let a = say(self.it, text.as_ptr(), b.at(), std::ptr::null(), std::ptr::null_mut());
                if a.is_null() {
                    bail!("the voice engine made no sound");
                }
                let wav = if (*a).n > 0 && !(*a).samples.is_null() {
                    let v: Vec<i16> =
                        std::slice::from_raw_parts((*a).samples, (*a).n as usize).iter().map(|x| (x.clamp(-1.0, 1.0) * 32767.0) as i16).collect();
                    Some(crate::speech::Wav::mono((*a).rate as u32, &v).bytes())
                } else {
                    None
                };
                free(a.cast());
                wav.context("the voice engine made no sound")
            }
        }

        fn hear(&self, wav: &[u8]) -> Result<Vec<u8>> {
            let (rate, v) = crate::speech::Wav::read_mono(wav)?;
            let v: Vec<f32> = v.into_iter().map(|x| x as f32 / 32768.0).collect();
            type Open = unsafe extern "C" fn(*const c_void) -> *const c_void;
            type Take = unsafe extern "C" fn(*const c_void, i32, *const f32, i32);
            type Decode = unsafe extern "C" fn(*const c_void, *const c_void);
            type Get = unsafe extern "C" fn(*const c_void) -> *const Heard;
            unsafe {
                let open: Open = call(self.lib, s!("SherpaOnnxCreateOfflineStream"))?;
                let take: Take = call(self.lib, s!("SherpaOnnxAcceptWaveformOffline"))?;
                let decode: Decode = call(self.lib, s!("SherpaOnnxDecodeOfflineStream"))?;
                let get: Get = call(self.lib, s!("SherpaOnnxGetOfflineStreamResult"))?;
                let free_heard: Free = call(self.lib, s!("SherpaOnnxDestroyOfflineRecognizerResult"))?;
                let free: Free = call(self.lib, s!("SherpaOnnxDestroyOfflineStream"))?;
                let st = open(self.it);
                if st.is_null() {
                    bail!("dictation could not start");
                }
                take(st, rate as i32, v.as_ptr(), v.len() as i32);
                decode(self.it, st);
                let h = get(st);
                let text = if h.is_null() || (*h).text.is_null() { vec![] } else { CStr::from_ptr((*h).text).to_bytes().to_vec() };
                if !h.is_null() {
                    free_heard(h.cast());
                }
                free(st);
                Ok(text)
            }
        }
    }
}

#[cfg(not(windows))]
pub mod engine {
    use super::*;
    pub struct Model;
    impl Model {
        pub fn load(_: &Setup) -> Result<Self> {
            bail!("only on Windows")
        }
        pub fn run(&self, _: &[u8]) -> Result<Vec<u8>> {
            bail!("only on Windows")
        }
    }
}
