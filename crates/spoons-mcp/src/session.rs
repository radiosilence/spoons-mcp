//! What one MCP session (one conversation) is ordering: its basket, and the quotes it has made.
//!
//! Kept in memory, per session, so the model and anything rendering the session's results share one basket, and
//! nothing outlives the conversation: the server keeps no history between conversations. Quotes themselves are on
//! disk ([`crate::orders::Store`]), since a payment must be checkable after a restart; only the list of which ones
//! this session made lives here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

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
            .map(|total| (total * 100.0).round() / 100.0)
    }
}

#[derive(Debug, Default)]
pub struct State {
    pub basket: Basket,
    /// Quote ids made in this session, oldest first.
    pub quotes: Vec<String>,
}

pub struct Session {
    /// Lets the app's own calls reach this basket even if the host gives them an MCP session of their own.
    pub id: String,
    state: Mutex<State>,
    version: watch::Sender<u64>,
    /// The latest card the model's calls put on screen, so older cards for the same round can fold away.
    shown: watch::Sender<Shown>,
}

/// The cards results have put up: a count that goes up with each one, and the newest card about each quote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub seq: u64,
    pub quotes: HashMap<String, u64>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string(),
            state: Mutex::default(),
            version: watch::channel(0).0,
            shown: watch::channel(Shown::default()).0,
        }
    }
}

/// Live sessions by id, each with the receipt address it belongs to, so an app's call can name its conversation's
/// basket and nobody else's.
#[derive(Default)]
pub struct Registry {
    sessions: Mutex<HashMap<String, (String, Weak<Session>)>>,
}

impl Registry {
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

    pub fn remember_quote(&self, quote_id: &str) {
        self.state.lock().unwrap().quotes.push(quote_id.to_owned());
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

    /// Records that a result of the model's put a card on screen, and returns its place in line.
    pub fn show(&self, quote: Option<String>) -> u64 {
        let mut seq = 0;
        self.shown.send_modify(|shown| {
            shown.seq += 1;
            seq = shown.seq;
            if let Some(quote) = quote {
                shown.quotes.insert(quote, seq);
            }
        });
        seq
    }

    pub fn shown(&self) -> Shown {
        self.shown.borrow().clone()
    }

    /// Notified on every new card.
    pub fn watch_shown(&self) -> watch::Receiver<Shown> {
        self.shown.subscribe()
    }
}
