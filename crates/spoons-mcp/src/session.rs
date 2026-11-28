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
    /// The round being ordered: one order, from the first thing chosen until it's paid for or the basket is
    /// emptied. The app shows a round in one card.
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
    /// The card on screen that's taking its round's results as they come, and when it last checked in.
    live: Mutex<Option<Live>>,
}

/// What's been shown: a count that goes up with each thing, the newest in each round, and the newest itself, with
/// the card showing it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub seq: u64,
    pub rounds: HashMap<String, u64>,
    /// The newest thing's screen and hints, as the app reads them.
    pub view: Option<serde_json::Value>,
    /// The card showing it: a card of the round on screen that took it over, or a new one (`seq`).
    pub by: u64,
}

#[derive(Clone, Debug)]
struct Live {
    card: u64,
    round: String,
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

    /// The round a quote was made in, or for one from before this lifetime, the round being ordered.
    pub fn round_of(&self, quote_id: &str) -> String {
        let state = self.state.lock().unwrap();
        state
            .quote_rounds
            .get(quote_id)
            .cloned()
            .unwrap_or_else(|| state.round.clone())
    }

    /// The round is over (paid for, or the basket emptied): what comes next is a new one, in a card of its own.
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

    /// A card the model asked for (`spoons_app`): a new one, the newest in its round. Returns its number.
    pub fn show_new(&self, round: String, view: serde_json::Value) -> u64 {
        let mut seq = 0;
        self.shown.send_modify(|shown| {
            shown.seq += 1;
            seq = shown.seq;
            shown.view = Some(view);
            shown.by = seq;
            shown.rounds.insert(round, seq);
        });
        seq
    }

    /// Something a `spoons` call did that's worth seeing, handed to the round's card if one is on screen. Returns
    /// that card's number, or `None` when none is, and nothing is recorded: no card shows it.
    pub fn hand_off(&self, round: String, view: serde_json::Value) -> Option<u64> {
        let card = self
            .live
            .lock()
            .unwrap()
            .clone()
            .filter(|l| l.seen.elapsed() < LIVE && l.round == round)
            .map(|l| l.card)?;
        self.shown.send_modify(|shown| {
            shown.seq += 1;
            shown.view = Some(view);
            shown.by = card;
            shown.rounds.insert(round, shown.seq);
        });
        Some(card)
    }

    /// A card on screen checking in to take its round's next results. The newest card claiming it wins.
    pub fn check_in(&self, card: u64, round: String) {
        let mut live = self.live.lock().unwrap();
        let keep = live
            .as_ref()
            .is_some_and(|l| l.card > card && l.seen.elapsed() < LIVE);
        if !keep {
            *live = Some(Live {
                card,
                round,
                seen: Instant::now(),
            });
        }
    }

    /// A card that has left the screen, folded or gone: it takes nothing more.
    pub fn check_out(&self, card: u64) {
        let mut live = self.live.lock().unwrap();
        if live.as_ref().is_some_and(|l| l.card == card) {
            *live = None;
        }
    }

    pub fn shown(&self) -> Shown {
        self.shown.borrow().clone()
    }

    /// Notified on every new card.
    pub fn watch_shown(&self) -> watch::Receiver<Shown> {
        self.shown.subscribe()
    }
}
