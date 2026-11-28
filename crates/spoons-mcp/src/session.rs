//! What one person is ordering: their basket, the pub and table, and the quotes they've made.
//!
//! Kept in memory, per person (the receipt address the gateway sets on every request), so the model and the app
//! share one basket however the host and the gateway spread their calls over MCP sessions: in practice a session
//! can last a single call. Without an address (stdio, or no gateway) it's per MCP session. Left alone for
//! [`IDLE`], it starts afresh: a new visit. Quotes themselves are on disk ([`crate::orders::Store`]), since a
//! payment must be checkable after a restart; only the list of which ones were made lives here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use tokio::sync::watch;

use crate::catalogue::Kind;
use crate::service::PubRef;

/// One product in one size.
#[derive(Clone, Debug)]
pub struct Item {
    pub product_id: u64,
    pub name: String,
    /// The size's label as the menu has it, which is what the till matches.
    pub portion: String,
    pub quantity: u32,
    /// One of it as the menu prices it at the basket's table, or the pub's first sales area before there is one.
    /// `None` when it isn't on that table's menu.
    pub unit_price: Option<f64>,
    pub kind: Kind,
    pub colour: Option<crate::catalogue::Colour>,
    /// Why it can't be quoted as it stands, such as being off the menu for the table.
    pub note: Option<String>,
    /// The options chosen, as (group id, option id), and by name.
    pub picks: Vec<(u64, u64)>,
    pub choices: Vec<String>,
    /// For a meal's included drink: the deal's category it's ordered through, and the meal line it goes with.
    pub listing: Option<u64>,
    pub with: Option<String>,
}

impl Item {
    /// The product, size, options and deal: two pints of one beer are one line, a pudding with chips and one
    /// with mash are two.
    pub fn id(&self) -> String {
        let mut id = line_id(self.product_id, &self.portion);
        for (_, option) in &self.picks {
            id.push_str(&format!("+{option}"));
        }
        if let (Some(listing), Some(with)) = (self.listing, &self.with) {
            id.push_str(&format!("@{listing}/{with}"));
        }
        id
    }
}

pub fn line_id(product_id: u64, portion: &str) -> String {
    format!("{product_id}:{}", portion.to_lowercase())
}

#[derive(Clone, Debug, Default)]
pub struct Basket {
    pub pub_ref: Option<PubRef>,
    pub table: Option<u32>,
    /// The sales area the prices are from.
    pub sales_area: Option<u64>,
    pub items: Vec<Item>,
    /// Goes up with every change, so a view can tell whether what it shows is current.
    pub version: u64,
}

impl Basket {
    /// Keeps each meal's included drinks to as many as there are meals, dropping drinks whose meal has gone.
    pub fn trim_drinks(&mut self) {
        let mut room: std::collections::HashMap<String, u32> = self
            .items
            .iter()
            .filter(|i| i.with.is_none())
            .map(|i| (i.id(), i.quantity))
            .collect();
        for item in &mut self.items {
            let Some(meal) = item.with.clone() else {
                continue;
            };
            let left = room.entry(meal).or_insert(0);
            let keep = item.quantity.min(*left);
            *left -= keep;
            item.quantity = keep;
        }
        self.items.retain(|i| i.quantity > 0);
    }

    pub fn count(&self) -> u32 {
        self.items.iter().map(|item| item.quantity).sum()
    }

    /// The menu's total, when every line has a menu price. The till's is the quote's.
    pub fn total(&self) -> Option<f64> {
        self.items
            .iter()
            .map(|item| {
                item.unit_price
                    .map(|price| price * f64::from(item.quantity))
            })
            .sum::<Option<f64>>()
            // An empty sum is -0.0, which would read "£-0.00".
            .map(|total| (total * 100.0).round() / 100.0 + 0.0)
    }
}

#[derive(Debug)]
pub struct State {
    pub basket: Basket,
    /// Quote ids made in this session, oldest first.
    pub quotes: Vec<String>,
    /// The round being ordered: one order, from the first thing chosen until it's paid for. The app shows a round
    /// in one card.
    pub round: String,
    /// The round each quote was made in.
    pub quote_rounds: HashMap<String, String>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            basket: Basket::default(),
            quotes: Vec::new(),
            round: new_id(),
            quote_rounds: HashMap::new(),
        }
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub struct Session {
    /// Lets the app's own calls reach this basket even if the host gives them an MCP session of their own.
    pub id: String,
    state: Mutex<State>,
    version: watch::Sender<u64>,
    /// What's been put on screen, so a card can follow its round and an older card for it can fold away.
    shown: watch::Sender<Shown>,
    /// Each round's card on screen, taking its results as they come, and when it last checked in.
    live: Mutex<HashMap<String, Live>>,
}

/// What's been shown: a count that goes up with each thing, and each round's newest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub seq: u64,
    pub rounds: HashMap<String, InRound>,
}

/// A round's newest thing shown: its number, the card showing it (a card of the round on screen that was handed it,
/// or a new one, numbered `seq`), and its screen and hints as the app reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct InRound {
    pub seq: u64,
    pub by: u64,
    pub view: serde_json::Value,
}

#[derive(Clone, Debug)]
struct Live {
    card: u64,
    seen: Instant,
}

/// How recently a card must have checked in to count as on screen and take the next result.
const LIVE: Duration = Duration::from_secs(12);

impl Default for Session {
    fn default() -> Self {
        Self {
            id: new_id(),
            state: Mutex::default(),
            version: watch::channel(0).0,
            shown: watch::channel(Shown::default()).0,
            live: Mutex::default(),
        }
    }
}

/// How long a person's ordering is kept with nothing done to it.
pub const IDLE: Duration = Duration::from_secs(12 * 60 * 60);

/// Live sessions by id, each with the receipt address it belongs to, so an app's call can name its conversation's
/// basket and nobody else's; and each person's own.
#[derive(Default)]
pub struct Registry {
    sessions: Mutex<HashMap<String, (String, Weak<Session>)>>,
    people: Mutex<HashMap<String, (Arc<Session>, Instant)>>,
}

impl Registry {
    /// This person's ordering, kept across every call they make, fresh after [`IDLE`].
    pub fn for_person(&self, tenant: &str) -> Arc<Session> {
        let now = Instant::now();
        let mut people = self.people.lock().unwrap();
        people.retain(|_, (_, used)| now.duration_since(*used) < IDLE);
        let (session, used) = people
            .entry(tenant.to_owned())
            .or_insert_with(|| (Arc::default(), now));
        *used = now;
        session.clone()
    }

    pub fn register(&self, session: &Arc<Session>, tenant: &str) {
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|_, (_, s)| s.strong_count() > 0);
        sessions
            .entry(session.id.clone())
            .or_insert_with(|| (tenant.to_owned(), Arc::downgrade(session)));
    }

    /// The session with this id, if it's alive and the caller's own.
    pub fn find(&self, id: &str, tenant: &str) -> Option<Arc<Session>> {
        let sessions = self.sessions.lock().unwrap();
        let (owner, session) = sessions.get(id)?;
        (owner == tenant).then(|| session.upgrade()).flatten()
    }
}

impl Session {
    pub fn basket(&self) -> Basket {
        self.state.lock().unwrap().basket.clone()
    }

    pub fn quotes(&self) -> Vec<String> {
        self.state.lock().unwrap().quotes.clone()
    }

    /// A quote made now, in the round being ordered.
    pub fn remember_quote(&self, quote_id: &str) {
        let mut state = self.state.lock().unwrap();
        state.quotes.push(quote_id.to_owned());
        let round = state.round.clone();
        state.quote_rounds.insert(quote_id.to_owned(), round);
    }

    /// The round being ordered.
    pub fn round(&self) -> String {
        self.state.lock().unwrap().round.clone()
    }

    /// The round a quote was made in. One from before this lifetime is a round of its own, so it never takes over
    /// a card showing the order going on now.
    pub fn round_of(&self, quote_id: &str) -> String {
        let state = self.state.lock().unwrap();
        state
            .quote_rounds
            .get(quote_id)
            .cloned()
            .unwrap_or_else(|| format!("quote:{quote_id}"))
    }

    /// The round is paid for: what comes next is a new one, in a card of its own.
    pub fn end_round(&self) {
        self.state.lock().unwrap().round = new_id();
    }

    /// Changes the basket, all or nothing: an error leaves it as it was.
    pub fn change<T>(
        &self,
        change: impl FnOnce(&mut Basket) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut state = self.state.lock().unwrap();
        let mut basket = state.basket.clone();
        let result = change(&mut basket)?;
        basket.trim_drinks();
        basket.version = state.basket.version + 1;
        let version = basket.version;
        state.basket = basket;
        drop(state);
        self.version.send_replace(version);
        Ok(result)
    }

    /// Notified on every change, for a view that waits for one.
    pub fn watch(&self) -> watch::Receiver<u64> {
        self.version.subscribe()
    }

    /// A card the model asked for (`spoons_app`): a new one, the newest in its round. It counts as on screen at
    /// once, so what the model does next reaches it before it has had time to load and check in. Returns its number.
    pub fn show_new(&self, round: String, view: serde_json::Value) -> u64 {
        let mut seq = 0;
        self.shown.send_modify(|shown| {
            shown.seq += 1;
            seq = shown.seq;
            shown
                .rounds
                .insert(round.clone(), InRound { seq, by: seq, view });
        });
        self.live.lock().unwrap().insert(
            round,
            Live {
                card: seq,
                seen: Instant::now(),
            },
        );
        seq
    }

    /// Something a `spoons` call did that's worth seeing, handed to the round's card if one is on screen. Returns
    /// that card's number, or `None` when none is, and nothing is recorded: no card shows it.
    pub fn hand_off(&self, round: String, view: serde_json::Value) -> Option<u64> {
        let card = self
            .live
            .lock()
            .unwrap()
            .get(&round)
            .filter(|l| l.seen.elapsed() < LIVE)
            .map(|l| l.card)?;
        self.shown.send_modify(|shown| {
            shown.seq += 1;
            let seq = shown.seq;
            shown.rounds.insert(
                round,
                InRound {
                    seq,
                    by: card,
                    view,
                },
            );
        });
        Some(card)
    }

    /// A card on screen checking in to take its round's next results. The newest card of the round wins; other
    /// rounds' cards don't stand in its way.
    pub fn check_in(&self, card: u64, round: String) {
        let mut live = self.live.lock().unwrap();
        live.retain(|_, l| l.seen.elapsed() < LIVE);
        let keep = live.get(&round).is_some_and(|l| l.card > card);
        if !keep {
            live.insert(
                round,
                Live {
                    card,
                    seen: Instant::now(),
                },
            );
        }
    }

    /// A card that has left the screen, folded or gone: it takes nothing more.
    pub fn check_out(&self, card: u64) {
        self.live.lock().unwrap().retain(|_, l| l.card != card);
    }

    pub fn shown(&self) -> Shown {
        self.shown.borrow().clone()
    }

    /// Notified on every new card.
    pub fn watch_shown(&self) -> watch::Receiver<Shown> {
        self.shown.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Each round keeps its own newest thing: a new round's card doesn't hide what the last one was handed.
    #[test]
    fn a_round_keeps_what_it_was_handed() {
        let session = Session::default();
        let first = session.round();
        let card = session.show_new(first.clone(), json!({ "view": "basket" }));
        assert_eq!(
            session.hand_off(first.clone(), json!({ "view": "order" })),
            Some(card)
        );
        session.end_round();
        let next = session.round();
        assert_ne!(next, first);
        // The new round isn't the old card's.
        assert_eq!(
            session.hand_off(next.clone(), json!({ "view": "menu" })),
            None
        );
        let other = session.show_new(next.clone(), json!({ "view": "menu" }));
        let shown = session.shown();
        assert_eq!(shown.rounds[&first].by, card);
        assert_eq!(shown.rounds[&first].view, json!({ "view": "order" }));
        assert_eq!(shown.rounds[&next].by, other);
        // Each round has its own card on screen: the newer round's doesn't stand in the older one's way.
        session.check_in(card, first.clone());
        assert_eq!(
            session.hand_off(first.clone(), json!({ "view": "order" })),
            Some(card)
        );
        assert_eq!(
            session.hand_off(next.clone(), json!({ "view": "basket" })),
            Some(other)
        );
        session.check_out(card);
        assert_eq!(
            session.hand_off(first.clone(), json!({ "view": "order" })),
            None
        );
        // A quote this lifetime never made is a round of its own.
        assert_eq!(session.round_of("unknown"), "quote:unknown");
    }
}
