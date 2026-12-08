import { equal } from "node:assert/strict";
import { type Mock, test, type TestContext } from "node:test";
import { setImmediate as settle } from "node:timers/promises";
import { HoverDismissal } from "./hover.ts";

const popup = { left: 100, top: 100, right: 200, bottom: 200 };
const anchor = { left: 0, top: 0, right: 80, bottom: 80 };
const inside = { x: 90, y: 90 };
const outside = { x: 500, y: 500 };

function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void } {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((finish) => {
    resolve = finish;
  });
  return { promise, resolve };
}

function setup(
  context: TestContext,
  position = (): Promise<typeof inside> => Promise.resolve(inside),
  ready = Promise.resolve(),
): {
  hover: HoverDismissal;
  hide: Mock<() => Promise<void>>;
  listeners: ((x: number, y: number) => void)[];
  unsubscribe: Mock<() => void>;
} {
  context.mock.timers.enable({ apis: ["setTimeout"] });
  const listeners: ((x: number, y: number) => void)[] = [];
  const unsubscribe = context.mock.fn<() => void>();
  const hide = context.mock.fn(() => Promise.resolve());
  const hover = new HoverDismissal(() => popup, hide, {
    subscribe: (listener): Promise<() => void> => {
      listeners.push(listener);
      return ready.then(() => unsubscribe);
    },
    position,
  });
  context.after(() => hover.stop());
  return { hover, hide, listeners, unsubscribe };
}

test("a stationary outside cursor starts a dismissal deadline when the listener is ready", async (context) => {
  const ready = deferred<void>();
  const position = context.mock.fn(() => Promise.resolve(outside));
  const { hover, hide, listeners } = setup(context, position, ready.promise);
  hover.start(anchor);
  await settle();
  equal(position.mock.callCount(), 0);

  ready.resolve();
  await settle();
  context.mock.timers.tick(100);
  listeners[0](outside.x, outside.y);
  context.mock.timers.tick(49);
  equal(hide.mock.callCount(), 0);
  context.mock.timers.tick(1);
  equal(hide.mock.callCount(), 1);
});

test("returning through the gap cancels the deadline, and leaving again rearms it", async (context) => {
  const { hover, hide, listeners } = setup(context);
  hover.start(anchor);
  await settle();
  const move = listeners[0];
  move(outside.x, outside.y);
  context.mock.timers.tick(100);
  move(inside.x, inside.y);
  context.mock.timers.tick(150);
  equal(hide.mock.callCount(), 0);
  move(outside.x, outside.y);
  context.mock.timers.tick(150);
  equal(hide.mock.callCount(), 1);
});

test("the latest pointer move takes precedence over a delayed initial position", async (context) => {
  const sample = deferred<typeof inside>();
  const { hover, hide, listeners } = setup(context, () => sample.promise);
  hover.start(anchor);
  await settle();
  listeners[0](outside.x, outside.y);
  sample.resolve(inside);
  await settle();
  context.mock.timers.tick(150);
  equal(hide.mock.callCount(), 1);
});

test("rearming ignores the old listener and position, and checks the new hover", async (context) => {
  const first = deferred<typeof inside>();
  const position = context.mock.fn(() => Promise.resolve(inside));
  position.mock.mockImplementationOnce(() => first.promise);
  const { hover, hide, listeners, unsubscribe } = setup(context, position);
  hover.start(anchor);
  await settle();
  hover.start(anchor);
  await settle();
  listeners[0](outside.x, outside.y);
  first.resolve(outside);
  await settle();
  context.mock.timers.tick(150);
  equal(hide.mock.callCount(), 0);
  equal(unsubscribe.mock.callCount(), 1);
  equal(position.mock.callCount(), 2);
});
