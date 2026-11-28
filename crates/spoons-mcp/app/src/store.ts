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
  /** This card's place among the cards the model's results have put up, when it is one. */
  seq: number | null;
  /** A newer card has taken over from this one, which shows nothing more. */
  gone: boolean;
  /** The quote this card shows once paying has started: a receipt, kept when later cards are about other rounds. */
  settled: string | null;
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
  gone: false,
  settled: null,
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

/** Moves to a screen the user chose, remembering where they were. */
export function go(view: View) {
  const { view: current, history } = state;
  set({ view, history: current ? [...history, current].slice(-8) : history, compact: false });
}

export function back() {
  const history = [...state.history];
  const previous = history.pop();
  if (previous) set({ view: previous, history });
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

export function settle(quoteId: string) {
  if (state.settled !== quoteId) set({ settled: quoteId });
}

/** Folds this card away for good: nothing to show, or a newer card has taken over. The host is asked to remove it,
 * and where it won't, the card is drawn at no height. */
export function fold() {
  if (state.gone) return;
  set({ gone: true, view: null, toast: null });
  void app.requestTeardown().catch(() => {});
}

/** Each of the model's results that shows something puts up a card of its own, so a round that takes a few calls
 * (add, quote, pay, follow the order) would leave a stack of them. The newest one stands; an older one folds away,
 * unless it's the receipt of a round that newer card isn't about. */
function superseded(basket: Basket) {
  const { seq, settled, gone } = state;
  if (gone || seq == null || basket.shown <= seq) return;
  if (settled && basket.shownQuote !== settled) return;
  fold();
}

/** Whether this app is in the viewport. Many may be in a long conversation; only the ones in view keep watching,
 * so they don't hold the host's connections to the server open. */
let onScreen = true;
const seen = new IntersectionObserver((entries) => {
  onScreen = entries.some((e) => e.isIntersecting);
});
seen.observe(document.documentElement);

/** Keeps the basket current while the app is on screen, whoever changes it, and notices when a newer card takes
 * over. Off screen it only looks in now and then, so a card scrolled away has folded by the time it's back. */
export async function watchBasket(signal: AbortSignal) {
  let checked = 0;
  const look = async () => {
    checked = Date.now();
    const { basket } = await gql<{ basket: Basket }>(Q.BASKET);
    newBasket(basket);
    superseded(basket);
  };
  try {
    await look();
  } catch {
    /* the loop tries again */
  }
  let failures = 0;
  while (!signal.aborted && !state.gone) {
    if (document.hidden || !onScreen) {
      if (!document.hidden && Date.now() - checked > 10_000) await look().catch(() => {});
      await new Promise((r) => setTimeout(r, 1500));
      continue;
    }
    const asked = Date.now();
    const had = state.basket?.version ?? 0;
    const shown = state.basket?.shown ?? state.seq ?? 0;
    try {
      const { basket } = await gql<{ basket: Basket }>(Q.BASKET_WAIT, { v: had, shown });
      checked = Date.now();
      superseded(basket);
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
