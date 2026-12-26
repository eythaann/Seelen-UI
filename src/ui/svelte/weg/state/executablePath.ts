/**
 * Helpers to compare executable paths the way the dock matches running windows to items.
 *
 * Windows reports the image path of a running process with junctions and symlinks resolved
 * (`QueryFullProcessImageNameW`), but a dock item keeps the path that was pinned, which can be an
 * alias of the running executable:
 *
 * - a directory junction, like Scoop's `<app>\current` -> `<app>\<version>`
 * - a previous versioned directory, like `<app>\2.43.0` after the app updated to `<app>\2.43.1`
 *
 * Those paths point to the same application, so its windows must stay grouped under the same item.
 */

/** Directory name used by Scoop (and others) to point to the active version of an app. */
const JUNCTION_ALIAS = "current";

/** Matches directory names that hold a version, e.g. `2.43.1`, `v1.2.0`, `app-1.0.9`. */
const VERSION_SEGMENT = /^(?:[a-z0-9]+[-_.])*v?\d+(?:\.\d+)+(?:[-+_.]?[a-z0-9]+)*$/i;

type PathMatch = "exact" | "versioned" | "junction";

function toSegments(path: string | null | undefined): string[] {
  if (!path) {
    return [];
  }
  let value = path.trim().replaceAll("/", "\\").toLowerCase();
  if (value.startsWith("\\\\?\\")) {
    value = value.slice(4);
  }
  return value.split("\\").filter((segment) => segment.length > 0);
}

function isVersionSegment(segment: string): boolean {
  return VERSION_SEGMENT.test(segment);
}

function matchExecutablePaths(
  a: string | null | undefined,
  b: string | null | undefined,
): PathMatch | null {
  const left = toSegments(a);
  const right = toSegments(b);
  if (left.length === 0 || left.length !== right.length) {
    return null;
  }

  // the executable file name must always match exactly, version rules only apply to directories
  const last = left.length - 1;
  if (left[last] !== right[last]) {
    return null;
  }

  let result: PathMatch = "exact";
  for (let i = 0; i < last; i++) {
    const l = left[i]!;
    const r = right[i]!;
    if (l === r) {
      continue;
    }
    if (isVersionSegment(l) && isVersionSegment(r)) {
      result = "versioned";
      continue;
    }
    if (
      (l === JUNCTION_ALIAS && isVersionSegment(r)) ||
      (r === JUNCTION_ALIAS && isVersionSegment(l))
    ) {
      result = "junction";
      continue;
    }
    return null;
  }
  return result;
}

/** Whether both paths point to the same executable, even through a junction or another version. */
export function isSameExecutablePath(
  a: string | null | undefined,
  b: string | null | undefined,
): boolean {
  return matchExecutablePaths(a, b) !== null;
}

/**
 * Whether `storedPath` is an older versioned copy of the executable now running at `runningPath`.
 *
 * Junction aliases (like `current`) are excluded on purpose: they resolve to the active version by
 * themselves, so the stored path should be kept instead of being pinned to the current version.
 */
export function isOutdatedExecutablePath(
  storedPath: string | null | undefined,
  runningPath: string | null | undefined,
): boolean {
  return matchExecutablePaths(storedPath, runningPath) === "versioned";
}
