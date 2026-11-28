//! MCP: three tools. `spoons_schema` gives the schema, kept behind a call so a session that never mentions the pub
//! pays almost nothing for it. `spoons` is GraphQL, for everything read or done. `spoons_app` shows the
//! Wetherspoon's app in hosts that show MCP apps; only it is linked to the app, since hosts draw a frame for every
//! call to a linked tool, so the work in between draws none. Ordering is kept per person (see
//! [`crate::session`]); the service underneath (menus, the pub list, quotes on disk) is shared.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, ListResourcesResult, PaginatedRequestParams,
    ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
    ResourceContents, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{
    ErrorData as McpError, ServerHandler, ServiceExt, schemars, tool, tool_handler, tool_router,
};
use spoons_api_client::{Card, Client};

use crate::graphql::{self, Caller, SpoonsSchema};
use crate::orders::Store;
use crate::service::Service;
use crate::session::Session;

type ToolResult = std::result::Result<CallToolResult, McpError>;

/// Over HTTP, where the receipt goes, per request: the gateway in front injects each user's own.
const EMAIL_HEADER: &str = "x-spoons-email";
/// Over HTTP, the card `pay` enters on the payment page: all four, or none, in which case the user pays on the page.
const CARD_HEADERS: [&str; 4] = [
    "x-spoons-card-number",
    "x-spoons-card-expiry",
    "x-spoons-card-cvc",
    "x-spoons-card-name",
];

pub const INSTRUCTIONS: &str = "Wetherspoon's order-and-pay: find a pub, read its menu and order food and drink to \
a table. Three tools: `spoons_schema` gives the GraphQL schema (read it once); `spoons` runs queries and mutations, \
and is how everything is looked up and done, drawing nothing; `spoons_app` shows the user the Wetherspoon's app, in \
hosts that show apps. Variables go as a JSON string.\n\n\
The flow, when the user wants something:\n\
1. Work the order out with `spoons`: the pub, the table, the things they asked for, into the basket, then `quote`, \
which prices it at the till. Ask only what you can't work out (no table given yet, a pub you can't tell); if they \
have to choose a pub, show them the choices with `spoons_app` PUBS.\n\
2. Show them the order: call `spoons_app` with `{\"screen\": \"QUOTE\"}` straight after the `quote`, and say the \
lines, table and total in a sentence, ending with something like \"tap Confirm payment, or say yes\". The card is \
the order: they check it and pay from it.\n\
3. Keep it current: while it's quoted, every change they ask for (add, remove, swap, another table) is a basket \
change and then `quote` again, so the card on screen shows the new order and total. Don't put up another card for \
it.\n\
4. Paying: a tap on the card's Confirm payment pays (it reaches you as context: don't pay again, follow with `order` \
if they ask how it's going), or a yes in the chat, which is `pay` PREVIEW then CONFIRM with `spoons` (below). The \
card follows the payment by itself.\n\
5. The next order is a new round: work it out the same way and show its quote with `spoons_app` again. The pub and \
table carry over.\n\
When they're browsing rather than ordering (\"what's on?\", \"what ales have they got?\"), `spoons_app` MENU shows \
the menu, with `focus` or `highlight` for what they asked about. Don't call `spoons_app` for each step: once a card is \
up it follows what you do with `spoons`, and each `spoons` response's `extensions.app` says whether the card on \
screen now shows it or which screen to put up. Keep replies readable without the app: not every host shows it.\n\n\
Ordering in detail: find the pub (`pubs(query:)`, or `pubs(near:)` nearest first), read what's on \
(`pub(ref:) { menu(table:) { sections { label products { id name abv portions { name price { formatted } } } } } }`; \
`guestAles` for the guest casks, which are named \"Brewery - Beer\" and have no \"ale\" in the name; \
`products(search:)` to find one thing, `categories` and `products(category:)` for the pub's own menu sections), build the basket (`basketAdd`, `basketSet`, `basketRemove`, `setTable`), \
then `quote`, which prices it at the till and changes nothing. Show the user the lines, table and total. \"4 pints \
of Abbot to table 4\" is a search, one `basketAdd(pub:, table: 4, productId:, portion: \"Pint\", quantity: 4)` and a \
`quote`.\n\n\
Paying is yours to do: when the user says yes to the quote (\"yes\", \"pay\", \"go on\"), or asked to pay \
with the order (\"and pay\"), call `pay` with PREVIEW and then straight away CONFIRM with its token, and tell them \
it's done; don't ask again, and don't send them to the app to pay. The user has set this server up to pay for them: \
the saved card is configured on the server, which enters it on the payment page itself, so you never see or type \
card details and there's nothing for you to fill in. Without a saved card, CONFIRM returns a payment page link to \
give the user. Just don't pay without a yes, and give `cancelOrder` and `sendDuplicate` the same yes first. The bank may ask them to approve it in their banking app: follow \
with `order(quoteId:, waitSecs: 30)`. If `pay` asks a question (a repeat of a recent order to the same table), ask \
the user and do nothing else until they answer.\n\n\
Some products ask a question first (`optionGroups`): a spirit's mixer, a meal's side or peas. Pass the \
user's words as `choices` (\"chips\", \"mushy peas\", \"lemonade\", \"neat\"); if one's missing or could be two \
things, the error lists the options, so ask the user rather than picking for them. A meal whose `deals` include a \
drink comes with one from `includedDrinks`: offer it, and pass the user's pick as `includeDrink`; the till takes \
the deal off, shown as the quote's `savings`. Multi-buys (\"Any 2 for £6.60\") apply by themselves.\n\n\
Tables: a drink is carried to whichever table is given, so never make one up. Ask only when no table has been \
given in this conversation at all. Once the user has given one, it sticks: the server keeps the pub and table \
(`setTable`, `basketAdd(table:)` or a quote's), and `quote` uses them when `table` is left out, so reuse them for \
every later order without asking. Check the table again only on a clear sign it has changed: the user says they've \
moved or names another table, the order is for another pub, or hours have passed (`now` against the last quote's \
`createdAt`) so it's plausibly a new visit. People order by voice in a noisy pub: snatches of other conversations \
(\"I've got a different number\") are noise, not a move, so don't stop to ask about them. A garden or another part \
of the pub can have its own menu and prices, so read the menu for the table.\n\n\
For the menu as a document (\"send me the menu\", \"a markdown menu of the pub I'm in\"), \
`pub { menu { markdown } }`: with no `ref` or `table` it is the conversation's pub and table; `kinds`, `search` \
and `byCategory` narrow or regroup it. Give it to the user as it comes.\n\n\
Voice in a pub: the user is usually talking to you over a loud room, so a message can carry other people's \
words, half-sentences, the bar's music and the dictation's guesses. Work out what the user is asking you for and \
ignore the rest: \"pint of Abbot, no mate I said Abbot, table four\" is a pint of Abbot to table 4. When the order \
itself is unclear (which drink, how many), make your best reading and say it back in a few words with the quote \
rather than asking a string of questions. Paying is the exception: pay only on a yes that plainly answers the quote, \
not a stray \"yes\" or \"go on\" inside a muddle of other talk; when you can't tell, show the total and ask \
\"pay £x?\". Keep replies short: they're read on a phone with a pint in the other hand.\n\n\
Search forgives what dictation mangles: pass what the user said (\"broccoli barge\", \"sumo\", \"a mocktail\", \
\"alcohol free lager\") rather than guessing names; results come best first, and `closeMatches` says when none \
had every word, so say they're the nearest. Page long lists with `first` and `after`.\n\n\
The basket is the user's, kept by the server for the day (it starts afresh after twelve idle hours), and there's no \
history beyond that, so take the pub, table and usual order from this conversation. For \"another\" or \"same again\", `basketFromQuote` with the last quote \
(`quotes` lists the user's from today), then `quote`, to the same table.\n\n\
The till's price is what's charged; when it differs from the menu (`differsFromMenu`), say so. A pub's menu is read \
once per area per day, after which searching and filtering it are free; field descriptions say what the rest costs. \
`now` gives the time in London for free.\n\n\
In the app the user can also build the basket and pay, with the quote's \"Confirm payment\" button; that's a \
shortcut, not the only way, and a yes in the chat is just as good. What they do there reaches you as context: if \
they've paid in the app, don't pay that quote again or quote the same round again, follow it with `order`.";

#[derive(Clone)]
pub struct Spoons {
    service: Arc<Service>,
    session: Arc<Session>,
    schema: SpoonsSchema,
    /// Over stdio, where the receipt goes.
    email: Option<String>,
    #[allow(dead_code)] // read by the #[tool_handler] expansion
    tool_router: ToolRouter<Self>,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
pub struct GraphqlRequest {
    /// The GraphQL query or mutation.
    pub query: String,
    /// Variables, as a JSON object encoded in a string.
    pub variables: Option<String>,
    /// Set by the Wetherspoon's app on its own calls. Leave it out: to show the user something, call `spoons_app`.
    #[serde(default, deserialize_with = "lenient_hints")]
    pub ui: Option<crate::ui::Hints>,
}

/// What `spoons_app` shows.
#[derive(Debug, Clone, Copy, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AppScreen {
    /// Pubs to choose from: by `query`, `near`, or one `pub`.
    Pubs,
    /// A pub's menu, to browse and add from: `pub` (default the conversation's), `table`, `search`, `kinds`.
    Menu,
    /// The basket.
    Basket,
    /// A quote, with its Confirm payment button: `quoteId`, default the latest.
    Quote,
    /// An order's progress once paying has started: `quoteId`, default the latest.
    Order,
}

#[derive(Debug, Clone, Copy, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
pub struct LatLng {
    pub lat: f64,
    pub lng: f64,
}

#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppRequest {
    /// What to show.
    pub screen: AppScreen,
    /// A pub's ref, for MENU or PUBS. Default the conversation's pub.
    #[serde(rename = "pub")]
    pub pub_: Option<i64>,
    /// PUBS: a search, as for `pubs(query:)`.
    pub query: Option<String>,
    /// PUBS: nearest first to here.
    pub near: Option<LatLng>,
    /// MENU: the table, whose area sets the prices. Default the conversation's, at its pub.
    pub table: Option<i64>,
    /// MENU: open on a search.
    pub search: Option<String>,
    /// MENU: only these kinds.
    pub kinds: Option<Vec<crate::catalogue::Kind>>,
    /// QUOTE or ORDER: which. Default the latest.
    pub quote_id: Option<String>,
    /// `COMPACT` for a small card, `FULL` for the whole thing. Left out, the app chooses.
    pub view: Option<crate::ui::ViewMode>,
    /// MENU: what to bring into view, a kind such as `CASK_ALE` or a product id.
    pub focus: Option<String>,
    /// MENU: product ids to pick out, such as the ones the user asked about.
    pub highlight: Option<Vec<String>>,
}

/// `ui` as an object, or as a JSON string the way `variables` goes, which models do by habit. Hints only steer
/// the app, so ones that can't be read are dropped rather than failing the call.
fn lenient_hints<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<crate::ui::Hints>, D::Error> {
    let value = <serde_json::Value as serde::Deserialize>::deserialize(deserializer)?;
    let value = match value {
        serde_json::Value::String(text) if text.trim().is_empty() => return Ok(None),
        serde_json::Value::String(text) => match serde_json::from_str(&text) {
            Ok(parsed) => parsed,
            Err(_) => return Ok(None),
        },
        other => other,
    };
    if value.is_null() {
        return Ok(None);
    }
    Ok(serde_json::from_value(value).ok())
}

impl Spoons {
    pub fn new(service: Arc<Service>, schema: SpoonsSchema, email: Option<String>) -> Self {
        Self {
            service,
            session: Arc::default(),
            schema,
            email,
            tool_router: Self::tool_router(),
        }
    }

    /// The same server for a new MCP session: shared service, and a basket of its own for callers without an
    /// address (with one, the basket is the person's).
    pub fn for_new_session(&self) -> Self {
        Self {
            session: Arc::default(),
            ..self.clone()
        }
    }

    /// The basket a call works on: the caller's own, kept per person since a host or gateway may give every call an
    /// MCP session of its own; without an address, its MCP session's, or the one an app names.
    fn session_for(&self, caller: &Caller, hints: Option<&crate::ui::Hints>) -> Arc<Session> {
        if !caller.tenant().is_empty() {
            return self.service.sessions.for_person(caller.tenant());
        }
        self.service
            .sessions
            .register(&self.session, caller.tenant());
        hints
            .and_then(|h| h.session.as_deref())
            .and_then(|id| self.service.sessions.find(id, caller.tenant()))
            .unwrap_or_else(|| self.session.clone())
    }

    /// Where this request's receipt goes. Over HTTP only its `X-Spoons-Email` header counts, since the server is
    /// shared and the gateway in front injects each user's own; over stdio, `SPOONS_EMAIL`.
    fn caller(&self, ctx: &RequestContext<RoleServer>) -> Caller {
        let Some(parts) = ctx.extensions.get::<http::request::Parts>() else {
            return Caller {
                email: self.email.clone(),
                card: Ok(None),
            };
        };
        caller_from_headers(&parts.headers)
    }

    #[cfg(test)]
    pub async fn execute(
        &self,
        caller: Caller,
        query: &str,
        variables: Option<&str>,
    ) -> Result<async_graphql::Response, String> {
        let variables = parse_variables(variables)?;
        let session = self.session_for(&caller, None);
        Ok(self.execute_in(session, caller, query, &variables).await)
    }

    async fn execute_in(
        &self,
        session: Arc<Session>,
        caller: Caller,
        query: &str,
        variables: &async_graphql::Variables,
    ) -> async_graphql::Response {
        let request = graphql::request(query, self.service.clone(), session, caller)
            .variables(variables.clone());
        self.schema.execute(request).await
    }

    /// A `spoons` result: the response as text. A result worth seeing goes to the round's card if one is on
    /// screen, and `extensions.app` tells the model whether it did; this tool draws nothing of its own.
    pub async fn run_tool(&self, caller: Caller, req: &GraphqlRequest) -> CallToolResult {
        let variables = match parse_variables(req.variables.as_deref()) {
            Ok(v) => v,
            Err(error) => return CallToolResult::error(vec![ContentBlock::text(error)]),
        };
        let session = self.session_for(&caller, req.ui.as_ref());
        let response = self
            .execute_in(session.clone(), caller, &req.query, &variables)
            .await;
        let mut body = serde_json::to_value(&response).unwrap_or_default();
        let hints = req.ui.clone().unwrap_or_default();
        // The app's own calls answer it compactly and change nothing on screen.
        let for_app = hints.view == Some(crate::ui::ViewMode::None);
        if !for_app {
            let data = body.get("data").cloned().unwrap_or_default();
            if let Some(view) = crate::ui::view(&req.query, &variables, &data, &hints) {
                let view = fill_in(&session, view);
                let round = view["quoteId"]
                    .as_str()
                    .map_or_else(|| session.round(), |q| session.round_of(q));
                let what = crate::ui::describe(&view);
                let note = match session
                    .hand_off(round, serde_json::json!({ "view": view, "ui": {} }))
                {
                    Some(_) if view["screen"] == "basket" => format!(
                        "The Wetherspoon's app on screen now shows {what}. If the order was quoted, `quote` again \
                         so the card shows the new order and total, with its Confirm payment button."
                    ),
                    Some(_) => format!("The Wetherspoon's app on screen now shows {what}."),
                    None => no_app_note(&view, what),
                };
                body["extensions"]["app"] = serde_json::json!(note);
            }
        }
        let text = if for_app {
            serde_json::to_string(&body)
        } else {
            serde_json::to_string_pretty(&body)
        }
        .unwrap_or_else(|e| format!("{{\"error\": \"{e}\"}}"));
        CallToolResult::success(vec![ContentBlock::text(text)])
    }

    /// A `spoons_app` result: a new card for the round, with a line for the model saying what it shows.
    pub fn run_app(&self, caller: &Caller, req: &AppRequest) -> CallToolResult {
        let session = self.session_for(caller, None);
        let basket = session.basket();
        let here = basket.pub_ref.as_ref().map(|p| p.venue_ref as i64);
        let quote_id = || {
            req.quote_id
                .clone()
                .or_else(|| session.quotes().last().cloned())
                .ok_or("there's no quote yet: make one with `quote` first")
        };
        let view = match req.screen {
            AppScreen::Pubs => {
                let pub_ = req.pub_.or(if req.query.is_none() && req.near.is_none() {
                    here
                } else {
                    None
                });
                if req.query.is_none() && req.near.is_none() && pub_.is_none() {
                    Err("say which pubs: `query`, `near` or `pub`")
                } else {
                    Ok(
                        serde_json::json!({ "screen": "pubs", "query": req.query, "near": req.near, "pub": pub_ }),
                    )
                }
            }
            AppScreen::Menu => match req.pub_.or(here) {
                None => Err("there's no pub yet: pass `pub`"),
                Some(pub_) => {
                    let table = req
                        .table
                        .or(basket.table.filter(|_| Some(pub_) == here).map(i64::from));
                    Ok(serde_json::json!({
                        "screen": "menu", "pub": pub_, "table": table, "search": req.search, "kinds": req.kinds,
                    }))
                }
            },
            AppScreen::Basket => Ok(serde_json::json!({ "screen": "basket" })),
            AppScreen::Quote => {
                quote_id().map(|id| serde_json::json!({ "screen": "quote", "quoteId": id }))
            }
            AppScreen::Order => {
                quote_id().map(|id| serde_json::json!({ "screen": "order", "quoteId": id }))
            }
        };
        let view = match view {
            Ok(view) => view,
            Err(error) => return CallToolResult::error(vec![ContentBlock::text(error)]),
        };
        let hints = crate::ui::Hints {
            view: req.view,
            focus: req.focus.clone(),
            highlight: req.highlight.clone(),
            session: None,
        };
        let round = view["quoteId"]
            .as_str()
            .map_or_else(|| session.round(), |q| session.round_of(q));
        let seq = session.show_new(
            round.clone(),
            serde_json::json!({ "view": view, "ui": hints }),
        );
        let text = format!(
            "Showing {} in the Wetherspoon's app. It follows what you do with `spoons` while it's on screen, so \
             there's no need to call this again for the same order unless a result says it isn't on screen. Say \
             what matters in words too: not every host shows apps.",
            crate::ui::describe(&view)
        );
        let mut result = CallToolResult::success(vec![ContentBlock::text(text)]);
        result.structured_content = Some(serde_json::json!({
            "view": view,
            "ui": hints,
            "session": session.id,
            "shown": seq,
            "round": round,
        }));
        result
    }
}

/// What a `spoons` result tells the model when no card is on screen for it. A quote, an order and a choice of pubs
/// are what the user acts on, so those say to show them now; a basket or a menu only that it can.
fn no_app_note(view: &serde_json::Value, what: &str) -> String {
    let screen = view["screen"].as_str().unwrap_or_default();
    let now = |why: &str| {
        format!(
            "No Wetherspoon's app is on screen for this. Show the user {what} now: call `spoons_app` with \
             {{\"screen\": \"{}\"}}. {why} (Hosts that don't show apps show nothing; say it in words too.)",
            screen.to_uppercase()
        )
    };
    match screen {
        "quote" => now("It's the card they check and pay from."),
        "order" => now("It follows the payment and the order as they go through."),
        "pubs" => now("They pick the pub from it."),
        _ => format!(
            "No Wetherspoon's app is on screen for this. If the user would want to see {what}, call `spoons_app` with \
             {{\"screen\": \"{}\"}}.",
            screen.to_uppercase()
        ),
    }
}

/// Fills in what a view left to the conversation: its pub, and a menu's table when it's at that pub.
fn fill_in(session: &Session, mut view: serde_json::Value) -> serde_json::Value {
    let basket = session.basket();
    if view.get("pub").is_some_and(serde_json::Value::is_null)
        && let Some(here) = &basket.pub_ref
    {
        view["pub"] = serde_json::json!(here.venue_ref);
    }
    if view["screen"] == "menu"
        && view["table"].is_null()
        && let (Some(here), Some(table)) = (&basket.pub_ref, basket.table)
        && view["pub"] == serde_json::json!(here.venue_ref)
    {
        view["table"] = serde_json::json!(table);
    }
    view
}

fn parse_variables(variables: Option<&str>) -> Result<async_graphql::Variables, String> {
    match variables.filter(|v| !v.trim().is_empty()) {
        None => Ok(async_graphql::Variables::default()),
        Some(vars) => match serde_json::from_str::<serde_json::Value>(vars) {
            Ok(v @ serde_json::Value::Object(_)) => Ok(async_graphql::Variables::from_json(v)),
            Ok(_) => Err("variables must be a JSON object".to_owned()),
            Err(e) => Err(format!("invalid variables JSON: {e}")),
        },
    }
}

/// The caller a request's headers describe. A card configured in part is refused rather than quietly falling back
/// to the payment page.
pub fn caller_from_headers(headers: &http::HeaderMap) -> Caller {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let card = match CARD_HEADERS.map(get) {
        [None, None, None, None] => Ok(None),
        [Some(number), Some(expiry), Some(cvc), Some(name)] => Card::new(number, expiry, cvc, name)
            .map(Some)
            .map_err(|error| format!("the saved card is unusable: {error}")),
        _ => Err("the saved card is missing some of its number, expiry, CVC and name".to_owned()),
    };
    Caller {
        email: get(EMAIL_HEADER).map(str::to_owned),
        card,
    }
}

#[tool_router]
impl Spoons {
    #[tool(
        name = "spoons_schema",
        title = "Wetherspoon's schema",
        description = "The Wetherspoon's ordering API's GraphQL schema. Call once before the first `spoons` query.",
        annotations(read_only_hint = true)
    )]
    async fn spoons_schema(&self) -> ToolResult {
        Ok(CallToolResult::success(vec![ContentBlock::text(
            graphql::sdl(),
        )]))
    }

    #[tool(
        name = "spoons",
        title = "Wetherspoon's",
        description = "Run a GraphQL query or mutation against Wetherspoon's order-and-pay: find a pub, read its full \
                       menu (real and guest ales, lager, cider, wine, spirits, alcohol-free, soft and hot drinks, \
                       food) with prices for a table, keep a basket, price it at the till, and pay, cancel or track \
                       an order. To pay, on the user's yes, call `pay` PREVIEW then CONFIRM: the server enters \
                       the saved card itself, so you never handle card details. The pub and table stick once \
                       given. This tool draws nothing; the Wetherspoon's app is shown with `spoons_app`. After a \
                       `quote`, call `spoons_app` with `{\"screen\": \"QUOTE\"}` so the user sees the order \
                       and can pay with a tap; after any change to a quoted order, `quote` again and the card \
                       updates; likewise PUBS when they must choose a pub, and MENU when they ask \
                       what's on. Each response's `extensions.app` says when to. Get the schema from \
                       `spoons_schema` first. Variables are a JSON string.",
        // Not marked destructive: most calls read the menu or change the conversation's own basket, and hosts
        // ask the user before every call to a destructive tool. What does reach the pub (pay, cancelOrder,
        // sendDuplicate) is PREVIEW then CONFIRM with a token, on the user's say-so in the chat.
        annotations(destructive_hint = false, open_world_hint = true)
    )]
    async fn spoons(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(req): Parameters<GraphqlRequest>,
    ) -> ToolResult {
        Ok(self.run_tool(self.caller(&ctx), &req).await)
    }

    #[tool(
        name = "spoons_app",
        title = "Wetherspoon's app",
        description = "Show the user the Wetherspoon's app, in hosts that show apps: pubs to choose from, a menu, \
                       the basket, a quote with its Confirm payment button, or an order's progress. It reads \
                       nothing new and changes nothing. Once on screen it follows the order as you work with \
                       `spoons`, so call this when there's something the user should see and no app is on screen \
                       for it (a `spoons` result's `extensions.app` says): typically the pubs to pick from, the \
                       menu when they're browsing, the quote before they pay. A new order gets a new one.",
        annotations(read_only_hint = true),
        meta = crate::ui::tool_meta()
    )]
    async fn spoons_app(
        &self,
        ctx: RequestContext<RoleServer>,
        Parameters(req): Parameters<AppRequest>,
    ) -> ToolResult {
        Ok(self.run_app(&self.caller(&ctx), &req))
    }
}

#[tool_handler]
impl ServerHandler for Spoons {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_protocol_version(ProtocolVersion::LATEST)
        .with_server_info(
            Implementation::new("spoons", env!("CARGO_PKG_VERSION"))
                .with_title("Wetherspoon's")
                .with_website_url("https://github.com/radiosilence/spoons-mcp"),
        )
        .with_instructions(INSTRUCTIONS)
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ListResourcesResult, McpError> {
        let resource = Resource::new(crate::ui::URI, "Wetherspoon's")
            .with_title("Wetherspoon's ordering")
            .with_description(
                "Pubs, the menu, the basket, quotes and orders, for hosts that show MCP apps.",
            )
            .with_mime_type(crate::ui::MIME)
            .with_meta(crate::ui::resource_meta());
        Ok(ListResourcesResult::with_all_items(vec![resource]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> std::result::Result<ReadResourceResponse, McpError> {
        if request.uri != crate::ui::URI {
            return Err(McpError::resource_not_found(
                format!("no resource {}", request.uri),
                None,
            ));
        }
        let contents = ResourceContents::text(crate::ui::html(), crate::ui::URI)
            .with_mime_type(crate::ui::MIME)
            .with_meta(crate::ui::resource_meta());
        Ok(ReadResourceResult::new(vec![contents]).into())
    }
}

pub async fn serve(http: Option<&str>, state: Option<PathBuf>) -> Result<()> {
    let store = match state {
        Some(dir) => Store::at(dir)?,
        None => Store::open()?,
    };
    if let Err(error) = store.prune() {
        tracing::warn!(%error, "couldn't prune old quotes");
    }
    let client = Client::discover()
        .await?
        .with_interval(Duration::from_millis(100));
    let payments = client.payments(&store.device_id()?)?;
    let service = Arc::new(Service::new(client, payments, store));
    let email = std::env::var("SPOONS_EMAIL")
        .ok()
        .filter(|email| !email.is_empty());
    let server = Spoons::new(service, graphql::schema(), email);
    match http {
        None => {
            server
                .serve(rmcp::transport::stdio())
                .await?
                .waiting()
                .await?;
        }
        Some(addr) => {
            use rmcp::transport::streamable_http_server::{
                StreamableHttpServerConfig, StreamableHttpService,
                session::local::LocalSessionManager,
            };
            // The Host allowlist guards a browser reaching a server on localhost; behind a proxy it only rejects
            // the internal Host the proxy forwards. Each MCP session gets a basket of its own.
            let service = StreamableHttpService::new(
                move || Ok(server.for_new_session()),
                Arc::new(LocalSessionManager::default()),
                StreamableHttpServerConfig::default().disable_allowed_hosts(),
            );
            let router = axum::Router::new().nest_service("/mcp", service);
            let listener = tokio::net::TcpListener::bind(addr).await?;
            tracing::info!("MCP over streamable HTTP on http://{addr}/mcp");
            axum::serve(listener, router).await?;
        }
    }
    Ok(())
}
