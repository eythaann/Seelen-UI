import { invoke, SeelenCommand, SeelenEvent, subscribe } from "@seelen-ui/lib";
import type { MediaPlayer } from "@seelen-ui/lib/types";
import { lazyRune } from "libs/ui/svelte/utils";

const sessions = lazyRune(async () => {
  try {
    return await invoke(SeelenCommand.GetMediaSessions);
  } catch (error) {
    console.error("Windows media sessions are unavailable", error);
    return [] as MediaPlayer[];
  }
});
await subscribe(SeelenEvent.MediaSessions, sessions.setByPayload);
await sessions.init();

class MediaState {
  get sessions(): MediaPlayer[] {
    return sessions.value;
  }
}

export const mediaState = new MediaState();
