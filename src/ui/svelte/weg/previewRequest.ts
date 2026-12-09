/**
 * Coordinates async preview trigger requests with synchronous dismissals so a
 * dismiss cancels both pre-IPC awaits (e.g. reading dock position) and any
 * `TriggerWidget` IPC still in flight on the backend.
 */
export class PreviewRequestTracker {
  private generation = 0;
  private readonly inFlightTriggers = new Set<Promise<unknown>>();

  constructor(private readonly sendDismiss: () => Promise<unknown>) {}

  /** Starts a new trigger attempt and returns its generation token. */
  beginTrigger(): number {
    return ++this.generation;
  }

  /** Returns whether `token` is still the latest request (not dismissed or superseded). */
  isCurrent(token: number): boolean {
    return token === this.generation;
  }

  /** Tracks an already-dispatched trigger IPC promise while it is in flight. */
  async trackTrigger<T>(trigger: Promise<T>): Promise<T> {
    this.inFlightTriggers.add(trigger);
    try {
      return await trigger;
    } finally {
      this.inFlightTriggers.delete(trigger);
    }
  }

  /**
   * Cancels any unfinished trigger attempt and sends a dismiss to the backend.
   * If trigger IPCs are already in flight, sends a follow-up dismiss once they
   * settle (unless a newer trigger started in the meantime) to guard against
   * backend IPC reordering.
   */
  dismiss(): void {
    const token = ++this.generation;
    const pending = [...this.inFlightTriggers];
    void this.sendDismiss().catch(() => {});
    if (pending.length > 0) {
      void Promise.allSettled(pending).then(() => {
        if (token === this.generation) {
          void this.sendDismiss().catch(() => {});
        }
      });
    }
  }
}
