import { mount } from "svelte";
import { listen } from "@tauri-apps/api/event";
import type { PinViewModel } from "./lib/pin/types";
import { getPin } from "./lib/pin/commands";
import PinWindow from "./lib/pin/PinWindow.svelte";

const target = document.getElementById("pin");
if (!target) {
  throw new Error("pin root element not found");
}

const pinId = new URLSearchParams(window.location.search).get("id");
if (!pinId) {
  throw new Error("pin window opened without an ?id= parameter");
}

const response = await getPin(pinId);
if (response.status !== "ok") {
  const message =
    response.status === "err"
      ? `Pin could not be restored (${response.error.kind})`
      : "Pin unavailable";
  document.body.textContent = message;
  throw new Error(message);
}

let latestView = $state<PinViewModel>(response.data);

mount(PinWindow, {
  target,
  props: {
    get view() {
      return latestView;
    },
  },
});

listen<PinViewModel>("pixelgrab://pin-viewmodel", (event) => {
  if (event.payload.id === pinId) {
    latestView = event.payload;
  }
});
