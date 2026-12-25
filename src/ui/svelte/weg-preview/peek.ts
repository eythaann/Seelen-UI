/** How long the cursor must rest on a thumbnail before its window is peeked (native taskbar ~400ms). */
export const PEEK_DWELL_MS = 400;
/** Time to cross the gap between thumbnails without the desktop coming back in between. */
export const PEEK_LEAVE_MS = 300;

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
    /** Checked before peeking, e.g. false while the popup is hiding. */
    private readonly canPeek: () => boolean = () => true,
  ) {}

  get active(): string | null {
    return this.#active;
  }

  enter(id: string): void {
    this.#cancel();
    if (!this.canPeek()) return;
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
    // deferred so moving onto another thumbnail switches without restoring the desktop
    this.#timer = this.timers.set(() => {
      this.#timer = null;
      this.end();
    }, PEEK_LEAVE_MS);
  }

  end(): void {
    this.#cancel();
    this.#hovered = null;
    if (this.#active === null) return;
    this.#active = null;
    this.onPeek(null);
  }

  #show(id: string): void {
    // sent even for the active id: the backend ends a peek on its own when the cursor leaves the popup
    if (!this.canPeek()) return;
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

/**
 * Runs `fn` for one call at a time, in call order. Peek commands run concurrently on the backend, so
 * without this an "end" sent right after a "peek" could be applied first and leave the peek on.
 */
export function inOrder<T>(
  fn: (arg: T) => Promise<unknown>,
  onError: (error: unknown) => void = console.error,
): (arg: T) => void {
  let queue: Promise<unknown> = Promise.resolve();
  return (arg) => {
    queue = queue.then(() => fn(arg)).catch(onError);
  };
}
