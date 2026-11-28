// The app's state, and the things a tap can do. Every action is GraphQL through the `spoons` tool, and every
// change the user makes is told to the model.

import { useEffect, useState } from "preact/hooks";
import { app, gql, openLink, say, tellModel } from "./bridge";
import * as Q from "./queries";
import type { Basket, Hints, OptionPick, OrderStatus, PayLike, Portion, Product, Quote, View } from "./types";

export interface State {
  /** What the latest tool result asked to show; `null` shows nothing. */
  view: View | null;
  hints: Hints;
  compact: boolean;
  basket: Basket | null;
  busy: boolean;
  toast: { text: string; tone: "ok" | "bad" } | null;
  /** Screens the user has moved through in the app, for the back button. */
  history: View[];
  /** This card's place among the cards the model's results have put up, when it is one. */
  seq: number | null;
  /** The newest of the model's results this card shows: its own, or a later one it took over. */
  adopted: number | null;
  /** The lifetime of the ordering this card's numbers are from. */
  epoch: string | null;
  /** A newer card has taken over from this one, which shows nothing more. */
  gone: boolean;
  /** A newer card is up, but whether this one is a receipt to keep waits on its quote's status: drawn hidden. */
  held: boolean;
  /** The status of the quote this card shows, once it has loaded. */
  quoteStatus: { id: string; status: OrderStatus } | null;
  /** The quote this card is the receipt of, once paying it has started: kept whatever screen the card moves to. */
  receipt: string | null;
  /** The newest result, the card showing it, and the newest about this card's quote, as last heard. */
  latest: { shown: number; by: number; shownFor: number; quote: string; epoch: string | null } | null;
}

let state: State = {
  view: null,
  hints: {},
  compact: false,
  basket: null,
  busy: false,
  toast: null,
  history: [],
  seq: null,
  adopted: null,
  epoch: null,
  gone: false,
  held: false,
  quoteStatus: null,
  receipt: null,
  latest: null,
};

const listeners = new Set<() => void>();

export function get(): State {
  return state;
}

export function set(patch: Partial<State>) {
  state = { ...state, ...patch };
  listeners.forEach((l) => l());
}

export function useStore(): State {
  const [, force] = useState(0);
  useEffect(() => {
    const l = () => force((n) => n + 1);
    listeners.add(l);
    return () => void listeners.delete(l);
  }, []);
  return state;
}

let toastTimer: ReturnType<typeof setTimeout> | undefined;
export function toast(text: string, tone: "ok" | "bad" = "ok") {
  set({ toast: { text, tone } });
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => set({ toast: null }), 3200);
}

/** Results about money or a basket are small; lists and menus deserve the room. */
export function compactByDefault(view: View | null, hints: Hints): boolean {
  if (hints.view === "COMPACT") return true;
  if (hints.view === "FULL") return false;
  return view?.screen === "basket";
}

/** Moves to a screen the user chose, remembering where they were. */
export function go(view: View) {
  const { view: current, history } = state;
  set({ view, history: current ? [...history, current].slice(-8) : history, compact: false });
  decide();
}

export function back() {
  const history = [...state.history];
  const previous = history.pop();
  if (previous) set({ view: previous, history });
  decide();
}

function newBasket(basket: Basket) {
  if (!state.basket || basket.version >= state.basket.version) set({ basket });
}

type Result = { success: boolean; error: string | null; basket: Basket };

async function change(op: string, variables: Record<string, unknown>, said: (b: Basket) => string) {
  set({ busy: true });
  try {
    const data = await gql<Record<string, Result>>(op, variables);
    const result = Object.values(data)[0];
    newBasket(result.basket);
    if (!result.success) {
      toast(result.error ?? "That didn’t work.", "bad");
      return false;
    }
    void tellModel(`In the Wetherspoon's app, the user ${said(result.basket)} Basket now: ${result.basket.summary}`, {
      basket: result.basket,
    });
    return true;
  } catch (e) {
    toast(String((e as Error).message ?? e), "bad");
    return false;
  } finally {
    set({ busy: false });
  }
}

/** What a product needs before it's added: answers to its questions, and a meal's drink. */
export interface Extras {
  options?: OptionPick[];
  /** Read back to the user: "Chips, Mushy peas". */
  said?: string[];
  drink?: { productId: string; portion?: string; name: string };
}

/** Adds to the conversation's basket. `table` is the one the menu on screen is for, so a tap always lands at the
 * pub and table the user can see, even when only the chat had set them. */
export async function add(pub: number, table: number | null, product: Product, portion: Portion, extras: Extras = {}) {
  const with_ = [portion.name, ...(extras.said ?? [])].join(", ");
  const drink = extras.drink ? ` with ${extras.drink.name}` : "";
  const ok = await change(
    Q.ADD,
    {
      pub,
      table,
      product: product.id,
      portion: portion.name,
      options: extras.options?.length ? extras.options : null,
      drink: extras.drink ? { productId: extras.drink.productId, portion: extras.drink.portion ?? null } : null,
    },
    () => `added 1 × ${product.name} (${with_})${drink}.`,
  );
  if (ok) toast(`${product.shortName} added${drink}`);
  return ok;
}

export async function setQuantity(lineId: string, name: string, quantity: number) {
  await change(Q.SET, { line: lineId, q: Math.max(0, quantity) }, () =>
    quantity <= 0 ? `removed ${name}.` : `changed ${name} to ${quantity}.`,
  );
}

export async function setTable(table: number, pub: number | null) {
  const ok = await change(Q.SET_TABLE, { table, pub }, () => `set their table to ${table}.`);
  if (ok) toast(`Table ${table}`);
}

export async function clear() {
  await change(Q.CLEAR, {}, () => "emptied the basket.");
}

/** Prices the basket at the till. Changes nothing at the pub. */
export async function quote(): Promise<Quote | null> {
  set({ busy: true });
  try {
    const { quote } = await gql<{ quote: { success: boolean; error: string | null; quote: Quote | null } }>(Q.MAKE_QUOTE);
    if (!quote.success || !quote.quote) {
      toast(quote.error ?? "The till didn’t price it.", "bad");
      return null;
    }
    void tellModel(
      `In the Wetherspoon's app, the user asked the till for a quote: ${quote.quote.summary} (quote ${quote.quote.id}). ` +
        `Nothing is paid yet: they can tap Pay in the app, or say yes in the chat.`,
      { quote: quote.quote },
    );
    go({ screen: "quote", quoteId: quote.quote.id });
    return quote.quote;
  } catch (e) {
    toast(String((e as Error).message ?? e), "bad");
    return null;
  } finally {
    set({ busy: false });
  }
}

/** Pays for a quote on the user's tap of the Pay button, which shows the total and table: that tap is their yes.
 * PREVIEW then CONFIRM with its token, as the model would. A repeat of a recent order to the same table comes back
 * as a question, which goes to the chat rather than being answered here. */
export async function payNow(q: Quote): Promise<PayLike | null> {
  set({ busy: true });
  const before = state.receipt;
  // A payment that didn't start leaves the card what it was, unless its quote has since been seen paying.
  const undo = () => {
    const seen = state.quoteStatus;
    if (state.receipt === q.id && !(seen?.id === q.id && seen.status !== "NOT_STARTED")) {
      set({ receipt: before });
      decide();
    }
  };
  try {
    const { pay: preview } = await gql<{ pay: PayLike }>(Q.PAY_PREVIEW, { id: q.id });
    if (!preview.success || !preview.confirmationToken) {
      toast(preview.error ?? "Couldn’t start paying.", "bad");
      return preview;
    }
    // The tap makes this card the round's receipt, even if a newer card lands before the payment answers, and tells
    // the server at once, so it isn't handed the next round meanwhile.
    set({ receipt: q.id });
    checkIn();
    const { pay } = await gql<{ pay: PayLike }>(Q.PAY_CONFIRM, { id: q.id, token: preview.confirmationToken });
    if (pay.question) {
      undo();
      void say(`About quote ${q.id}: ${pay.question}`);
    } else if (!pay.success) {
      undo();
      toast(pay.error ?? "The payment didn’t start.", "bad");
    } else if (pay.paymentPage && (pay.status === "PENDING" || pay.status === "PREPARING") && !pay.card) {
      void openLink(pay.paymentPage);
    }
    void tellModel(
      `In the Wetherspoon's app, the user tapped Pay for quote ${q.id} (${q.summary}). ` +
        (pay.question
          ? `It was held as a repeat of a recent order: ${pay.question}`
          : `Payment status: ${pay.status ?? "unknown"}. Follow it with order(quoteId:) if they ask; don't pay it again.`),
      { pay },
    );
    return pay;
  } catch (e) {
    undo();
    toast(String((e as Error).message ?? e), "bad");
    return null;
  } finally {
    set({ busy: false });
  }
}

/** The quote this card shows, the way its card has it now. */
export function noteQuote(id: string, status: OrderStatus) {
  const was = state.quoteStatus;
  if (was?.id === id && was.status === status) return;
  // The latest round paid from this card is the one it's the receipt of.
  set({ quoteStatus: { id, status }, ...(status !== "NOT_STARTED" ? { receipt: id } : {}) });
  decide();
}

/** The quote the card is about, if it shows one. */
function cardQuote(view: View | null): string | null {
  return view && (view.screen === "quote" || view.screen === "order") ? view.quoteId : null;
}

/** The quote whose newest card decides this one's fate: its receipt's, or else the one it shows. */
function watched(): string | null {
  return state.receipt ?? cardQuote(state.view);
}

/** Folds this card away for good: nothing to show, or a newer card has taken over. The host is asked to remove it,
 * and where it won't, the card is drawn at no height. */
export function fold() {
  if (state.gone) return;
  void checkOut();
  set({ gone: true, view: null, toast: null });
  void app.requestTeardown().catch(() => {});
}

/** Hosts give each of the model's calls a frame of its own. A card on screen checks in, and the server hands it
 * the model's next result, which it shows in place (the pub list becomes the menu, then the basket, the quote, the
 * order) while that call's own frame draws nothing. Without one on screen, the call's own card shows it, and an
 * older one folds away, unless it's the receipt of a round no newer card is about. Run whenever any of that
 * changes, and before a result is first drawn, so a card that's already been overtaken never shows. */
export function decide() {
  const { seq, adopted, gone, latest, quoteStatus, receipt } = state;
  // A card from another lifetime (a restart, a fresh start) shows nothing newer than whatever's come since.
  const current = sameEpoch();
  const mine = current ? (adopted ?? seq) : 0;
  // Not yet heard whether a newer card is up (a result replayed as the chat loads): hold rather than flash.
  if (!gone && seq != null && !latest) {
    if (!state.held) set({ held: true });
    return;
  }
  if (gone || seq == null || mine == null || !latest || latest.shown <= mine || (current && latest.by === seq)) {
    if (state.held) set({ held: false });
    return;
  }
  const quote = watched();
  if (quote) {
    // What's newest about this quote isn't known until asked: hold till then.
    if (latest.quote !== quote) {
      if (!state.held) set({ held: true });
      void lookNow();
      return;
    }
    // A receipt stays until a newer card is about its own round.
    if (receipt) {
      if (latest.shownFor > mine) return fold();
      if (state.held) set({ held: false });
      return;
    }
    // Is it a receipt? Not known until the quote has loaded: hold till then. (A quote that won't load counts as
    // unpaid, so it folds.)
    if (quoteStatus?.id !== quote) {
      if (!state.held) set({ held: true });
      return;
    }
  }
  fold();
}

type Heard = Basket & { shownFor: number; shownView: { view: View | null; ui: Hints | null } | null };

/** Whether this card's numbers are from the ordering as it is now. */
function sameEpoch(): boolean {
  return state.epoch != null && state.latest?.epoch === state.epoch;
}

function heard(basket: Heard, quote: string) {
  set({ latest: { shown: basket.shown, by: basket.shownBy, shownFor: basket.shownFor, quote, epoch: basket.epoch } });
  const { seq, adopted, gone } = state;
  const next = basket.shownView?.view;
  // The model's newest result was handed to this card: show it here.
  if (!gone && seq != null && sameEpoch() && basket.shownBy === seq && basket.shown > (adopted ?? seq) && next) {
    const hints = basket.shownView?.ui ?? {};
    const { view: current, history } = state;
    set({
      view: next,
      hints,
      compact: compactByDefault(next, hints),
      history: current ? [...history, current].slice(-8) : history,
      adopted: basket.shown,
    });
  }
  decide();
}

let lookNow: () => Promise<void> = async () => {};

/** Tells the server this card is on screen and taking the model's next result (a receipt, only about its round). */
export function checkIn() {
  const { seq, epoch, gone, receipt } = state;
  if (seq == null || !epoch || gone || !onScreen || !sameEpoch()) return;
  gql(Q.CHECK, { card: seq, of: epoch, only: receipt }).catch(() => {});
}

/** Tells the server this card takes nothing more: it has left the screen, folded or is being torn down. */
export function checkOut(): Promise<void> {
  const { seq, epoch, gone } = state;
  if (seq == null || !epoch || gone) return Promise.resolve();
  return gql(Q.CHECK, { card: seq, of: epoch, away: true }).then(
    () => {},
    () => {},
  );
}

/** Whether a real part of this app is in the viewport: a sliver at the edge doesn't count, since a result handed
 * to it would go unseen. Many may be in a long conversation; only the ones in view keep watching, so they don't
 * hold the host's connections to the server open, and only they take the model's results. */
let onScreen = true;
const seen = new IntersectionObserver(
  (entries) => {
    const was = onScreen;
    onScreen = entries.some(
      (e) => e.isIntersecting && e.intersectionRect.height >= Math.min(150, e.boundingClientRect.height * 0.5),
    );
    if (was && !onScreen) void checkOut();
  },
  { threshold: [0, 0.1, 0.25, 0.5, 0.75, 1] },
);
seen.observe(document.documentElement);

/** Keeps the basket current while the app is on screen, whoever changes it, and notices when a newer card takes
 * over. Off screen it only looks in now and then, so a card scrolled away has folded by the time it's back. */
export async function watchBasket(signal: AbortSignal) {
  let checked = 0;
  const look = async () => {
    checked = Date.now();
    const q = watched() ?? "";
    const { basket } = await gql<{ basket: Heard }>(Q.BASKET, { q });
    newBasket(basket);
    heard(basket, q);
  };
  lookNow = () => look().catch(() => {});
  try {
    await look();
  } catch {
    // Couldn't ask: show the card rather than hold it hidden. The loop asks again.
    if (!state.latest) {
      set({ latest: { shown: state.seq ?? 0, by: state.seq ?? 0, shownFor: 0, quote: "", epoch: state.epoch } });
      decide();
    }
  }
  let failures = 0;
  while (!signal.aborted && !state.gone) {
    if (document.hidden || !onScreen) {
      if (!document.hidden && Date.now() - checked > 30_000) await look().catch(() => {});
      await new Promise((r) => setTimeout(r, 1500));
      continue;
    }
    const asked = Date.now();
    const had = state.basket?.version ?? 0;
    const shown = state.latest?.shown ?? state.seq ?? 0;
    const q = watched() ?? "";
    // On screen, this card takes the model's next result; a receipt, only one about its own round.
    const card = sameEpoch() ? state.seq : null;
    const of = card != null ? state.epoch : null;
    const only = state.receipt;
    try {
      const { basket } = await gql<{ basket: Heard }>(Q.BASKET_WAIT, { v: had, shown, q, card, of, only });
      checked = Date.now();
      // Left the screen while it waited: its check-in and the check-out may have crossed, so check out again.
      if (card != null && !onScreen) void checkOut();
      heard(basket, q);
      // A version behind ours means the server started afresh (a new release, a lost session): take its word.
      if (basket.version < had) set({ basket });
      else newBasket(basket);
      failures = 0;
      // Answered at once without a change: don't spin.
      if (basket.version === had && basket.shown === shown && Date.now() - asked < 1000) await new Promise((r) => setTimeout(r, 3000));
    } catch {
      failures++;
      await new Promise((r) => setTimeout(r, Math.min(30_000, 1000 * 2 ** failures)));
    }
  }
}
