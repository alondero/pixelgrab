import { mount } from "svelte";
import RecordingHud from "./lib/recorder/RecordingHud.svelte";

const target = document.getElementById("recorder");
if (!target) {
  throw new Error("recorder root element not found");
}

mount(RecordingHud, { target });
