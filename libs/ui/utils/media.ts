interface WindowIdentity {
  umid: string | null;
  process: { path: string | null };
}

export function executableName(path: string | null): string {
  return path?.replaceAll("\\", "/").split("/").pop()?.toLowerCase() ?? "";
}

/**
 * Windows allows a single media session per app, so a window maps to at most one session.
 * Never pick the system default or match a window title: those may belong to another app.
 */
export function matchingSession<T extends { umid: string }>(window: WindowIdentity, sessions: T[]): T | undefined {
  if (window.umid) {
    const umid = window.umid.toLowerCase();
    const exact = sessions.find((session) => session.umid.toLowerCase() === umid);
    if (exact) return exact;
  }
  const exe = executableName(window.process.path);
  if (!exe.endsWith(".exe")) return undefined;
  return sessions.find((session) => executableName(session.umid) === exe);
}
