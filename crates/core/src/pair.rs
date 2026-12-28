//! A small model for quick things and a big one for hard ones. Where the graphics memory allows
//! it, both stay loaded and work at the same time.

use crate::catalog::{FileKind, Fit, Model, Role};
use crate::engines::Installed;
use crate::hardware::Hardware;
use crate::settings::{Backend, Cards};
use crate::speed::{self, Room, Start};
use crate::stage::{Lease, Place};
use crate::{cards, gguf, services, Core};
use anyhow::Result;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;

/// Kept free for the screen and other programs.
const SPARE_MB: u64 = 900;
/// Anything smaller mixes up who should do what.
const SMALLEST: u64 = 600_000_000;

/// Who does what, for the user to see.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PairView {
    pub quick: String,
    pub strong: String,
}

/// The two models for quick and hard questions, out of what is installed. `main` is the one the
/// user chose for the chat and always one of them, unless the user picked both.
pub fn choose(
    ready: &[Model],
    main: &Model,
    hw: &Hardware,
    quick: Option<&str>,
    strong: Option<&str>,
) -> Option<(Model, Model)> {
    let named = |id: Option<&str>| ready.iter().find(|m| Some(m.id.as_str()) == id && m.is_text());
    let alike = || {
        ready.iter().filter(|m| {
            m.is_text() && m.size() > 0 && m.id != main.id && m.uncensored == main.uncensored && m.fit(hw) == Fit::Great
        })
    };
    // By how much is in it. Twice the size is a difference that shows.
    let strong = named(strong).or_else(|| {
        alike()
            .filter(|m| m.size() * 10 >= main.size() * 16)
            .max_by_key(|m| m.size())
    });
    let quick = named(quick).or_else(|| {
        if strong.is_some_and(|s| s.size() * 10 >= main.size() * 16) {
            return None;
        }
        alike()
            .filter(|m| m.has(Role::Chat) && m.size() >= SMALLEST && m.size() <= main.size() / 2)
            .max_by_key(|m| m.size())
    });
    let (quick, strong) = (quick.unwrap_or(main), strong.unwrap_or(main));
    (quick.id != strong.id).then(|| (quick.clone(), strong.clone()))
}

/// The card for the small model, if the others still have their room then. `cards` are number and
/// memory; `spread` says that a big model may use all of them.
pub fn seat(cards: &[(usize, u64)], quick: u64, others: &[u64], spread: bool) -> Option<usize> {
    let mut order: Vec<&(usize, u64)> = cards.iter().collect();
    // On the smallest card, so the big one stays free for the big model.
    order.sort_by_key(|c| c.1);
    let total: u64 = cards.iter().map(|c| c.1).sum();
    order
        .into_iter()
        .find(|c| {
            quick + SPARE_MB <= c.1
                && others.iter().all(|n| {
                    n + quick + SPARE_MB <= c.1
                        || cards.iter().any(|o| o.0 != c.0 && n + SPARE_MB <= o.1)
                        || (spread
                            && cards.len() > 1
                            && n + quick + SPARE_MB * cards.len() as u64 <= total)
                })
        })
        .map(|c| c.0)
}

/// Room that the small model takes from one of the cards.
#[derive(Clone, Debug)]
pub(crate) struct Aside {
    pub model: String,
    pub place: Place,
    /// Number of the card, when there are several.
    pub card: Option<usize>,
    pub mb: u64,
}

impl Core {
    /// What a model needs with a chat of this length.
    pub(crate) fn need_mb(&self, m: &Model, ctx: u32) -> u64 {
        // The usual allowance covers about 32,000 tokens.
        let draft = speed::draft(m, &self.settings().models_dir)
            .and_then(|p| p.metadata().ok())
            .map_or(0, |d| d.len() / 1024 / 1024);
        m.need_mb() + draft + u64::from(ctx.saturating_sub(32_768)) / 1024 * 40
    }

    /// The small and the big model, when there are two and the user wants them to share the work.
    pub fn pair(&self) -> Option<(Model, Model)> {
        let s = self.settings();
        if !s.sizes.on || self.remote_up() || self.own().is_some_and(|m| m.base.is_some()) {
            return None;
        }
        let main = self.pick(Role::Chat).ok()?;
        if services::is_cloud(&main.id) {
            return None;
        }
        let far = self.cloud_for(services::Use::Hard).map(|m| m.id);
        choose(
            &self.ready_models(),
            &main,
            &self.hw(),
            s.sizes.quick.as_deref(),
            far.as_deref().or(s.sizes.strong.as_deref()),
        )
    }

    pub(crate) fn pair_view(&self) -> Option<PairView> {
        self.pair().map(|(q, s)| PairView {
            quick: q.name,
            strong: s.name,
        })
    }

    /// Where the small model can stay without being in the way of the others.
    pub(crate) async fn aside(&self, e: &Installed) -> Option<Aside> {
        if e.backend == Backend::Cpu {
            return None;
        }
        let (quick, strong) = self.pair()?;
        let s = self.settings();
        let mb = self.need_mb(&quick, s.context);
        if services::is_cloud(&quick.id) {
            return None;
        }
        let mut others = vec![];
        if !services::is_cloud(&strong.id) {
            others.push(self.need_mb(&strong, s.context));
        }
        others.extend(
            self.pick(Role::Code)
                .ok()
                .filter(|c| c.id != quick.id && !services::is_cloud(&c.id))
                .map(|c| self.need_mb(&c, s.context)),
        );
        let mut list = self.cards_of(e).await;
        if s.cards == Cards::One {
            list.truncate(1);
        }
        let several = !list.is_empty();
        let all: Vec<(usize, u64)> = if several {
            list.iter().map(|c| (c.number, c.mb)).collect()
        } else {
            vec![(0, self.pc().vram_mb())]
        };
        let card = seat(&all, mb, &others, true)?;
        let only = list
            .iter()
            .find(|c| c.number == card)
            .and_then(|c| cards::only(std::slice::from_ref(c)));
        Some(Aside {
            model: quick.id,
            place: Place::aside(only),
            card: several.then_some(card),
            mb,
        })
    }

    /// The model for a question. Without a pair it is the chat model for everything.
    pub async fn load_for(self: &Arc<Self>, hard: bool, chat: Option<&str>) -> Result<Lease> {
        let id = self.model_for(hard).await;
        self.load(Role::Chat, id.as_deref(), chat).await
    }

    pub(crate) async fn model_for(&self, hard: bool) -> Option<String> {
        let (quick, strong) = self.pair()?;
        if hard {
            return Some(strong.id);
        }
        // With room for one only, the big one goes on while it is there. Changing takes longer
        // than it saves.
        if self.stage.has(&strong.id) && !self.stage.has(&quick.id) && !self.beside().await {
            return Some(strong.id);
        }
        Some(quick.id)
    }

    /// Whether both models can stay loaded.
    pub async fn beside(&self) -> bool {
        match crate::engines::installed(&self.paths, crate::engines::Engine::Text) {
            Some(e) => self.aside(&e).await.is_some(),
            None => false,
        }
    }

    /// How to start a model in this place, and what was measured there.
    pub(crate) async fn start_for(
        &self,
        e: &Installed,
        m: &Model,
        place: &Place,
        room: Room,
    ) -> Start {
        let s = self.settings();
        let flags = speed::flags(e).await;
        let facts = m
            .path_of(FileKind::Model, &s.models_dir)
            .map(|p| gguf::facts(&p))
            .unwrap_or_default();
        let draft = speed::draft(m, &s.models_dir);
        let on = speed::place_name(e.backend, place.only.as_ref().map(|o| o.1.as_str()));
        let measured = self
            .tunes
            .read()
            .get(&m.id)
            .filter(|t| t.on == on)
            .map(|t| t.tune);
        let mut tune =
            measured.unwrap_or_else(|| speed::usual(&room, facts.ahead || draft.is_some()));
        if !s.write_ahead {
            tune.ahead = 0;
        }
        tune.small_memory |= s.small_memory && room.card_mb.is_some();
        speed::start(&tune, &flags, &facts, draft.as_deref(), &room)
    }

    /// Loads what the next message needs while the user is still writing it.
    pub async fn get_ready(self: &Arc<Self>, chat: Option<&str>) {
        let s = self.settings();
        let free = || !self.drawing() && self.busy().is_empty();
        if !s.get_ready || self.remote_up() || !free() {
            return;
        }
        let Ok(_one) = self.readying.try_lock() else {
            return;
        };
        // Another program may be in the middle of something with a different model.
        let quick = match self.model_for(false).await {
            Some(id) => id,
            None => match self.pick(Role::Chat) {
                Ok(m) => m.id,
                Err(_) => return,
            },
        };
        let beside = self.beside().await;
        if !self.stage.has(&quick) && !beside && self.stage.recent(Duration::from_secs(180)) {
            return;
        }
        if let Err(e) = crate::conductor::read_ahead(self, chat).await {
            tracing::info!("could not get ready: {e:#}");
            return;
        }
        if let (true, Some((_, strong))) = (beside && free(), self.pair()) {
            let taken = services::is_cloud(&strong.id) || !self.stage.has(&strong.id) && self.stage.others_recent(&quick);
            if !taken {
                let _ = self.load(Role::Chat, Some(&strong.id), None).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hardware::Gpu;
    use serde_json::json;

    fn m(id: &str, gb: f64, roles: &[&str], uncensored: bool) -> Model {
        serde_json::from_value(json!({"id": id, "name": id, "maker": "", "summary": "", "roles": roles,
            "license": "", "uncensored": uncensored, "files": [{"repo": "a/b", "path": "x", "size": (gb * 1e9) as u64}]}))
        .unwrap()
    }
    fn hw(gb: &[u64]) -> Hardware {
        Hardware {
            ram_mb: 32 * 1024,
            gpus: gb
                .iter()
                .map(|g| Gpu {
                    vram_mb: g * 1024,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
        .shared()
    }

    #[test]
    fn finds_a_partner_for_the_chat_model() {
        let all = [
            m("small", 2.7, &["chat", "code"], false),
            m("tiny", 0.3, &["chat"], false),
            m("coder", 12.0, &["code"], false),
            m("wild", 16.0, &["chat"], true),
            m("painter", 9.0, &["image"], false),
        ];
        let hw = hw(&[16, 10]);
        let ids = |main: usize, q: Option<&str>, s: Option<&str>| {
            choose(&all, &all[main], &hw, q, s).map(|(a, b)| (a.id, b.id))
        };
        let two = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(ids(0, None, None), two("small", "coder"));
        assert_eq!(ids(2, None, None), two("small", "coder"));
        assert_eq!(ids(3, None, None), None, "no partner of its kind");
        assert_eq!(ids(0, Some("tiny"), None), two("tiny", "coder"));
        assert_eq!(ids(0, None, Some("small")), None);
        // Nothing bigger runs well here.
        let little = Hardware {
            ram_mb: 16 * 1024,
            ..Default::default()
        };
        assert!(choose(&all, &all[0], &little, None, None).is_none());
    }

    #[test]
    fn the_small_one_never_takes_room_the_big_one_needs() {
        let two = [(1, 16_000), (0, 10_000)];
        // The big one gets the big card.
        assert_eq!(seat(&two, 4_700, &[14_000], true), Some(0));
        // It only fits on both, and there is enough on both for the two of them.
        assert_eq!(seat(&two, 4_000, &[19_000], true), Some(0));
        assert_eq!(seat(&two, 4_000, &[24_000], true), None);
        assert_eq!(seat(&two, 4_000, &[19_000], false), None);
        // One card.
        assert_eq!(seat(&[(0, 24_000)], 4_000, &[18_000], true), Some(0));
        assert_eq!(seat(&[(0, 8_000)], 4_000, &[6_000], true), None);
        assert_eq!(seat(&[(0, 0)], 4_000, &[], true), None);
    }
}
