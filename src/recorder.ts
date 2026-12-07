// Recording HUD entrypoint (issue #84). The window is created by the
// Rust core when a recording starts and closed when it stops. It polls
// the backend for the live recording state, so the elapsed time always
// matches the media timeline (paused time excluded).

import { mount } from "svelte";
import RecordingHud from "./lib/recorder/RecordingHud.svelte";

const target = document.getElementById("recorder");
if (!target) {
  throw new Error("recorder root element not found");
}

mount(RecordingHud, { target });
