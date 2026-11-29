interface WindowIdentity {
  umid: string | null;
  process: { path: string | null };
}

export function executableName(path: string | null): string {
  return path?.replaceAll("\\", "/").split("/").pop()?.toLowerCase() ?? "";
}

/** Never pick the system default or match a window title: those may belong to another app. */
export function matchingSessions<T extends { umid: string }>(window: WindowIdentity, sessions: T[]): T[] {
  if (window.umid) {
    const exact = sessions.filter((session) => session.umid.toLowerCase() === window.umid!.toLowerCase());
    if (exact.length) return exact;
  }
  const exe = executableName(window.process.path);
  if (!exe.endsWith(".exe")) return [];
  return sessions.filter((session) => executableName(session.umid) === exe);
}

/** Retain an automatic choice while it still matches, regardless of session enumeration order. */
export function retainMatchingSession(current: string | null, matches: { umid: string }[]): string | null {
  return matches.some((session) => session.umid === current) ? current : matches[0]?.umid ?? null;
}

export const browsers = new Set(["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "vivaldi.exe", "opera.exe"]);
