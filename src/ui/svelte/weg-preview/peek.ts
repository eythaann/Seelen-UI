/** How long the cursor must rest on a thumbnail before its window is peeked (native taskbar ~400ms). */
export const PEEK_DWELL_MS = 400;

export interface PeekTimers {
  set(cb: () => void, ms: number): unknown;
  clear(handle: unknown): void;
}

const defaultTimers: PeekTimers = {
  set: (cb, ms) => setTimeout(cb, ms),
  clear: (handle) => clearTimeout(handle as ReturnType<typeof setTimeout>),
};

/**
 * Decides when a thumbnail's window is peeked: after a dwell on the first thumbnail, then instantly
 * while moving between thumbnails. `peek(null)` ends the peek.
 */
export class PeekController {
  #active: string | null = null;
  #hovered: string | null = null;
  #timer: unknown = null;

  constructor(
    private readonly onPeek: (id: string | null) => void,
    private readonly timers: PeekTimers = defaultTimers,
  ) {}

  get active(): string | null {
    return this.#active;
  }

  enter(id: string): void {
    this.#cancel();
    this.#hovered = id;
    if (this.#active !== null) {
      this.#show(id);
      return;
    }
    this.#timer = this.timers.set(() => {
      this.#timer = null;
      this.#show(id);
    }, PEEK_DWELL_MS);
  }

  leave(id: string): void {
    if (this.#hovered !== id) return;
    this.#hovered = null;
    this.#cancel();
    if (this.#active === null) return;
    // deferred so moving straight onto another thumbnail switches without restoring the desktop
    this.#timer = this.timers.set(() => {
      this.#timer = null;
      this.end();
    }, 0);
  }

  end(): void {
    this.#cancel();
    this.#hovered = null;
    if (this.#active === null) return;
    this.#active = null;
    this.onPeek(null);
  }

  #show(id: string): void {
    if (this.#active === id) return;
    this.#active = id;
    this.onPeek(id);
  }

  #cancel(): void {
    if (this.#timer !== null) {
      this.timers.clear(this.#timer);
      this.#timer = null;
    }
  }
}
