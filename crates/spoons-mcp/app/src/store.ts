// The app's state, and the things a tap can do. Every action is GraphQL through the `spoons` tool, and every
// change the user makes is told to the model.

import { useEffect, useState } from "preact/hooks";
import { app, gql, openLink, say, tellModel } from "./bridge";
import * as Q from "./queries";
import type { Basket, Hints, OptionPick, PayLike, Portion, Product, Quote, View } from "./types";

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
  /** This card's number, from the `spoons_app` call that put it up. */
  seq: number | null;
  /** The newest thing this card shows: its own, or a later one it was handed. */
  adopted: number | null;
  /** The lifetime of the ordering this card's numbers are from. */
  epoch: string | null;
  /** The round (one order) this card shows. */
  round: string | null;
  /** A newer card for the round has taken over from this one, which shows nothing more. */
  gone: boolean;
  /** Drawn hidden until it's known whether a newer card has taken over (a card replayed as the chat loads). */
  held: boolean;
  /** As last heard: the newest thing shown, the card showing it, the newest in this card's round, and the
   * lifetime those numbers are from. */
  latest: { shown: number; by: number; shownIn: number; epoch: string | null } | null;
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
  round: null,
  gone: false,
  held: false,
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
  try {
    const { pay: preview } = await gql<{ pay: PayLike }>(Q.PAY_PREVIEW, { id: q.id });
    if (!preview.success || !preview.confirmationToken) {
      toast(preview.error ?? "Couldn’t start paying.", "bad");
      return preview;
    }
    const { pay } = await gql<{ pay: PayLike }>(Q.PAY_CONFIRM, { id: q.id, token: preview.confirmationToken });
    if (pay.question) {
      void say(`About quote ${q.id}: ${pay.question}`);
    } else if (!pay.success) {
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
    toast(String((e as Error).message ?? e), "bad");
    return null;
  } finally {
    set({ busy: false });
  }
}

/** Folds this card away for good: nothing to show, or a newer card has taken over. The host is asked to remove it,
 * and where it won't, the card is drawn at no height. */
export function fold() {
  if (state.gone) return;
  void checkOut();
  set({ gone: true, view: null, toast: null });
  void app.requestTeardown().catch(() => {});
}

/** A card is put up by `spoons_app` for one round (one order). While it's on screen it checks in, and what the
 * model does with `spoons` in that round is handed to it and shown in place. If a newer card for the round goes up
 * (this one had scrolled away), this one folds; cards of other rounds, the orders before, stay as they are. Run
 * whenever any of that changes, and before a result is first drawn, so a card already overtaken never shows. */
export function decide() {
  const { seq, adopted, gone, latest } = state;
  // Not yet heard whether a newer card is up (a result replayed as the chat loads): hold rather than flash.
  if (!gone && seq != null && !latest) {
    if (!state.held) set({ held: true });
    return;
  }
  if (state.held) set({ held: false });
  if (gone || seq == null || !latest || !sameEpoch()) return;
  if (latest.shownIn > (adopted ?? seq) && latest.by !== seq) fold();
}

/** Whether this card's numbers are from the ordering as it is now. */
function sameEpoch(): boolean {
  return state.epoch != null && state.latest?.epoch === state.epoch;
}

type Heard = Basket & {
  shownIn: number;
  shownByIn: number;
  shownViewIn: { view: View | null; ui: Hints | null } | null;
};

function heard(basket: Heard) {
  set({ latest: { shown: basket.shown, by: basket.shownByIn, shownIn: basket.shownIn, epoch: basket.epoch } });
  const { seq, adopted, gone } = state;
  const next = basket.shownViewIn?.view;
  // What the model just did in this round was handed to this card: show it here.
  if (!gone && seq != null && sameEpoch() && basket.shownByIn === seq && basket.shownIn > (adopted ?? seq) && next) {
    const hints = basket.shownViewIn?.ui ?? {};
    const { view: current, history } = state;
    set({
      view: next,
      hints,
      compact: compactByDefault(next, hints),
      history: current ? [...history, current].slice(-8) : history,
      adopted: basket.shownIn,
    });
  }
  decide();
}

/** Tells the server this card takes nothing more: it has left the screen, folded or is being torn down. */
export function checkOut(): Promise<void> {
  const { seq, epoch, gone } = state;
  if (seq == null || !epoch || gone) return Promise.resolve();
  return gql(Q.CHECK_OUT, { card: seq, of: epoch }).then(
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
    const { basket } = await gql<{ basket: Heard }>(Q.BASKET, { r: state.round ?? "" });
    newBasket(basket);
    heard(basket);
  };
  try {
    await look();
  } catch {
    // Couldn't ask: show the card rather than hold it hidden. The loop asks again.
    if (!state.latest) {
      set({ latest: { shown: state.seq ?? 0, by: state.seq ?? 0, shownIn: 0, epoch: state.epoch } });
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
    const r = state.round ?? "";
    // On screen, this card takes what the model does in its round.
    const card = sameEpoch() && state.round ? state.seq : null;
    const of = card != null ? state.epoch : null;
    try {
      const { basket } = await gql<{ basket: Heard }>(Q.BASKET_WAIT, { v: had, shown, r, card, of });
      checked = Date.now();
      // Left the screen while it waited: its check-in and the check-out may have crossed, so check out again.
      if (card != null && !onScreen) void checkOut();
      heard(basket);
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
