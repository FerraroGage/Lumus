//! "Make faster": gets the small file that guesses ahead, then times the model with different
//! settings on this PC and keeps the quickest.

use crate::catalog::{FileKind, Model, ModelFile};
use crate::downloads::{self, Meter};
use crate::engines::Engine;
use crate::paths::{write_atomic, Paths};
use crate::speed::{self, Pace, Tune, Tuned, Tunes};
use crate::{gguf, Core, Event, Tuning};
use anyhow::{bail, Context, Result};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

const AHEAD: &str = "ahead-";

pub(crate) fn load(paths: &Paths) -> Tunes {
    std::fs::read(paths.root.join("tunes.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Clears the note about a running search, however it ends.
struct Running<'a>(&'a Core);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        *self.0.tuning.lock() = None;
        self.0.emit(Event::Changed);
    }
}

impl Core {
    pub fn tuning(&self) -> Option<Tuning> {
        self.tuning.lock().clone()
    }

    pub fn stop_tuning(&self) {
        if let Some(t) = self.tuning.lock().as_ref() {
            t.cancel.cancel();
        }
    }

    fn tell_tuning(&self, f: impl FnOnce(&mut Tuning)) {
        let mut now = self.tuning.lock();
        if let Some(t) = now.as_mut() {
            f(t);
            let t = t.clone();
            drop(now);
            self.emit(Event::Tuning { now: t });
        }
    }

    /// Finds the quickest way to run a model here. Takes some minutes.
    pub async fn tune(self: &Arc<Self>, id: &str) -> Result<Tuned> {
        let m = self.installed_model(id)?;
        anyhow::ensure!(m.is_text(), "Only chat and coding models can be made faster.");
        let cancel = CancellationToken::new();
        {
            let mut t = self.tuning.lock();
            anyhow::ensure!(t.is_none(), "Another model is being timed. Wait for it or stop it first.");
            anyhow::ensure!(self.busy().is_empty(), "Wait until the answer is finished.");
            *t = Some(Tuning {
                model: id.into(),
                done: 0,
                of: 6,
                text: "Getting ready".into(),
                first: None,
                best: None,
                cancel: cancel.clone(),
            });
        }
        let _running = Running(self);
        self.tell_tuning(|_| {});
        let r = self.search(&m, &cancel).await;
        // The last one tried may not be the best one.
        self.stage.unload().await;
        if cancel.is_cancelled() {
            bail!("Stopped. Nothing was changed.");
        }
        r
    }

    async fn search(self: &Arc<Self>, m: &Model, cancel: &CancellationToken) -> Result<Tuned> {
        let e = self.need_engine(Engine::Text, None).await?;
        let flags = speed::flags(&e).await;
        let s = self.settings();
        let facts = m
            .path_of(FileKind::Model, &s.models_dir)
            .map(|p| gguf::facts(&p))
            .unwrap_or_default();
        if !facts.ahead && speed::draft(m, &s.models_dir).is_none() {
            self.tell_tuning(|t| t.text = "Looking for a file that lets it guess ahead".into());
            match self.fetch_ahead(m, cancel, &mut |_, _, _| {}).await {
                Ok(true) => tracing::info!("{} can guess ahead now", m.id),
                Ok(false) => {}
                Err(e) => tracing::warn!("no file to guess ahead: {e:#}"),
            }
        }
        anyhow::ensure!(!cancel.is_cancelled(), "stopped");
        let _card = tokio::select! {
            _ = cancel.cancelled() => bail!("stopped"),
            g = self.painting.lock() => g,
        };
        self.stage.unload().await;
        let (place, mut room) = self.seat_for(&e, m, false, s.context, None).await;
        // It is alone now, but has to get along with the others later.
        room.need_mb = self.need_mb(m, s.context);
        let draft = speed::draft(m, &s.models_dir);
        let can = facts.ahead || draft.is_some();
        let first = speed::usual(&room, can);
        let time = async |t: &Tune| -> Result<Pace> {
            let start = speed::start(t, &flags, &facts, draft.as_deref(), &room);
            let acquire = self.stage.acquire(m, &e, &s.models_dir, s.context, &place, &start, |_| {});
            let l = tokio::select! {
                _ = cancel.cancelled() => bail!("stopped"),
                l = acquire => l?,
            };
            anyhow::ensure!(!l.fell_back(), "it does not start like this");
            speed::measure(&self.local, &l, cancel).await
        };
        self.tell_tuning(|t| t.text = "Timing the usual way".into());
        let before = match time(&first).await {
            Ok(p) => p,
            Err(e) if cancel.is_cancelled() => return Err(e),
            // The careful settings did not work here. Compare with the plainest instead.
            Err(e) => {
                tracing::warn!("{}: {e:#}", m.id);
                time(&Tune::default()).await?
            }
        };
        let (mut best, mut pace) = (first, before);
        self.tell_tuning(|t| {
            t.done = 1;
            (t.first, t.best) = (Some(before), Some(before));
        });
        for round in 0..speed::ROUNDS {
            let base = best;
            for t in speed::tries(&base, &first, can, &flags, &room, round) {
                self.tell_tuning(|n| n.text = format!("Trying {}", t.words(&base)));
                match time(&t).await {
                    Ok(p) => {
                        tracing::info!("{} with {t:?}: {p:?}", m.id);
                        if p.beats(&pace) {
                            (best, pace) = (t, p);
                        }
                    }
                    Err(e) if cancel.is_cancelled() => return Err(e),
                    Err(e) => tracing::info!("{} with {t:?}: {e:#}", m.id),
                }
                self.tell_tuning(|n| {
                    n.done += 1;
                    n.of = n.of.max(n.done + 1);
                    n.best = Some(pace);
                });
            }
        }
        let t = Tuned {
            tune: best,
            on: speed::place_name(e.backend, place.only.as_ref().map(|o| o.1.as_str())),
            before,
            after: pace,
        };
        let mut all = self.tunes.write();
        all.insert(m.id.clone(), t.clone());
        write_atomic(
            &self.paths.root.join("tunes.json"),
            &serde_json::to_vec_pretty(&*all)?,
        )?;
        Ok(t)
    }

    // ---- the file that guesses ahead ----

    pub(crate) fn ahead_job(id: &str) -> String {
        format!("{AHEAD}{id}")
    }

    pub(crate) fn from_ahead_job(id: &str) -> Option<&str> {
        id.strip_prefix(AHEAD)
    }

    /// Gets the file from the folder the model came from. False when there is none.
    pub(crate) async fn fetch_ahead(
        &self,
        m: &Model,
        cancel: &CancellationToken,
        on: &mut (dyn FnMut(u64, u64, u64) + Send),
    ) -> Result<bool> {
        if m.external_path.is_some() || !m.is_text() {
            return Ok(false);
        }
        let s = self.settings();
        let repo = &m
            .files
            .iter()
            .find(|f| f.kind == FileKind::Model)
            .context("This model has no weights file")?
            .repo;
        let files = downloads::hub_files(&self.http, repo, &s.hf_token).await?;
        let Some(d) = speed::draft_of(&files) else {
            return Ok(false);
        };
        let f = ModelFile {
            repo: repo.clone(),
            path: d.path.clone(),
            kind: FileKind::Draft,
            size: d.size,
        };
        let mut meter = Meter::new(0);
        downloads::fetch(
            &self.http,
            &f,
            &f.local(&s.models_dir),
            &s.hf_token,
            cancel,
            &mut |n, _| {
                if meter.tick(n) {
                    on(n, f.size, meter.speed as u64);
                }
            },
        )
        .await?;
        Ok(true)
    }
}
