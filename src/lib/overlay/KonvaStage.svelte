<script lang="ts">
  // Konva-driven capture and editing stage. One pointer pipeline drives:
  //   1. The frozen frame, the dim mask, the crosshair and the crop
  //      selection with its resize handles, live size label and pixel loupe.
  //   2. The annotation layers: every committed annotation plus the
  //      in-flight draft, previewed exactly as the export will paint them.
  //   3. The annotation-selection chrome: bounding boxes, handles and the
  //      Shift-drag marquee.
  //
  // Annotation geometry is crop-local physical pixels; layers convert to
  // CSS pixels at their boundary (ADR-0003).

  import { onMount } from "svelte";
  import Konva from "konva";
  import { convertFileSrc } from "@tauri-apps/api/core";
  import type { Annotation, AnnotationTool, PhysicalBounds, PhysicalPoint } from "$lib/ipc/types";
  import { stageToPhysicalPoint } from "./coordinates";
  import { annotationStore, type TransformHandle } from "$lib/annotation/store.svelte";
  import {
    ANNOTATION_FONT_FAMILY,
    COLOR_HEX,
    TEXT_FONT_PX,
    TEXT_HALO_PX,
    TEXT_LINE_HEIGHT,
    contrastInk,
    geometryBounds,
    hitsAnnotation,
    isSegmentGeometry,
    loadAnnotationFont,
    measureTextBox,
    textPadding,
  } from "$lib/annotation/shapes";
  import { annotationNode, type BlurSource } from "./annotationNodes";

  // Issue #63: the capture asset may be a local file path (bounded
  // transport) rather than an inline data URL. Local paths load via
  // the Tauri asset protocol; data URLs pass through unchanged.
  function resolveAssetUrl(url: string): string {
    if (url.startsWith("data:") || url.startsWith("asset:") || url.startsWith("http")) {
      return url;
    }
    return convertFileSrc(url);
  }

  interface Props {
    assetUrl: string;
    bounds: PhysicalBounds;
    stageWidth: number;
    stageHeight: number;
    onSelectionChange: (bounds: PhysicalBounds | null) => void;
    onSelectionComplete?: (bounds: PhysicalBounds, editRequested: boolean) => void;
    fixedSelection?: boolean;
    onCommit?: (target?: "shelf" | "clipboard") => void;
    onCancel?: () => void;
    onSaveAs?: () => void;
    /// Frame a region to record instead of editing a still. The stage then
    /// only creates, moves and resizes the area: annotation gestures and
    /// shortcuts are off, existing annotations are hidden (not discarded),
    /// and the frame is drawn in the recording colour.
    recordMode?: boolean;
  }

  let {
    assetUrl,
    bounds,
    stageWidth,
    stageHeight,
    onSelectionChange,
    onSelectionComplete,
    fixedSelection = false,
    onCommit,
    onCancel,
    onSaveAs,
    recordMode = false,
  }: Props = $props();

  /// The crop frame's colour: white for a still, red for a recording.
  const FRAME_STROKE = "white";
  const RECORD_FRAME_STROKE = "#ff4d5e";

  type CssRect = { x: number; y: number; width: number; height: number };
  type CssPoint = { x: number; y: number };
  type HandlePosition = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
  type Gesture =
    | "crop-create"
    | "crop-resize"
    | "crop-move"
    | "draft"
    | "annotation"
    | "marquee"
    | null;

  let container: HTMLDivElement;
  let loupeCanvas = $state<HTMLCanvasElement | null>(null);
  let imageState = $state<"loading" | "ready" | "error">("loading");
  let stage: Konva.Stage | null = null;
  let imageLayer: Konva.Layer | null = null;
  let imageNode: Konva.Image | null = null;
  let sourceImage: HTMLImageElement | null = null;
  let overlayLayer: Konva.Layer | null = null;
  // Crop selection.
  let dimMaskTop: Konva.Rect | null = null;
  let dimMaskBottom: Konva.Rect | null = null;
  let dimMaskLeft: Konva.Rect | null = null;
  let dimMaskRight: Konva.Rect | null = null;
  let crosshairH: Konva.Line | null = null;
  let crosshairV: Konva.Line | null = null;
  let cropSelectionRect: Konva.Rect | null = null;
  let cropSelectionBorder: Konva.Rect | null = null;
  let cropHandles: Konva.Rect[] = [];
  // Annotation layers. Highlights live on their own multiply-blended
  // layer beneath the others, matching the export's paint order.
  let highlightLayer: Konva.Layer | null = null;
  let annotationLayer: Konva.Layer | null = null;
  let annotationSelectionLayer: Konva.Layer | null = null;
  let marqueeRect: Konva.Rect | null = null;

  let gesture = $state<Gesture>(null);
  let startPoint: CssPoint | null = null;
  let startRect: CssRect | null = null;
  let activeCropHandle: HandlePosition | null = null;
  let marqueeStart: PhysicalPoint | null = null;
  /// An annotation under the pointer when a draw gesture began. A click
  /// (no drag) selects it; a drag draws over it.
  let pendingSelectId: number | null = null;
  let pointerPos = $state<CssPoint | null>(null);
  let lastSelection = $state<PhysicalBounds | null>(null);
  /// The crop as currently drawn (CSS pixels), including mid-drag.
  let liveCrop = $state<CssRect | null>(null);
  let cursor = $state("crosshair");
  let fontLoaded = $state(false);
  /// Hex colour under the pointer, when the frozen image is readable.
  let loupeHex = $state<string | null>(null);
  let pixelReadsBlocked = false;

  // Inline text editing. `id === null` edits the store's text draft;
  // otherwise an existing annotation is being re-edited.
  let textEdit = $state<{ id: number | null; origin: PhysicalPoint } | null>(null);
  let textValue = $state("");
  // IME composition flag: Enter / Escape belong to the IME while true.
  let isComposing = $state(false);

  const CROP_HANDLE_SIZE = 10;
  const ANNOTATION_HANDLE_SIZE = 9;
  const MIN_SELECTION_DIM = 4;
  const HIT_SLOP_CSS = 6;
  const LOUPE_CSS = 132;
  const LOUPE_SAMPLES = 11;

  const TOOL_KEYS: Record<string, AnnotationTool> = {
    v: "select",
    a: "arrow",
    l: "line",
    r: "rectangle",
    o: "ellipse",
    h: "highlight",
    p: "freehand",
    n: "numbered_badge",
    t: "text",
    b: "blur",
  };

  function clampPositive(value: number) {
    return Math.max(0, Math.round(value));
  }

  function scaleX(): number {
    return stageWidth / bounds.size.width;
  }

  function scaleY(): number {
    return stageHeight / bounds.size.height;
  }

  function cssToPhysicalRect(rect: CssRect): PhysicalBounds {
    return {
      origin: {
        x: bounds.origin.x + Math.round(rect.x / scaleX()),
        y: bounds.origin.y + Math.round(rect.y / scaleY()),
      },
      size: {
        width: Math.round(rect.width / scaleX()),
        height: Math.round(rect.height / scaleY()),
      },
    };
  }

  function emitPhysicalSelection(rect: CssRect | null) {
    const physical = rect ? cssToPhysicalRect(rect) : null;
    if (
      !physical ||
      physical.size.width < MIN_SELECTION_DIM ||
      physical.size.height < MIN_SELECTION_DIM
    ) {
      lastSelection = null;
      onSelectionChange(null);
      return;
    }
    lastSelection = physical;
    onSelectionChange(physical);
  }

  /// Convert a CSS-pixel pointer position inside the stage to a
  /// physical-pixel position inside the active crop. Returns `null`
  /// when the pointer is outside the crop rectangle.
  function pointerToCropLocal(pos: CssPoint, crop: CssRect): PhysicalPoint | null {
    if (!insideRect(pos, crop)) return null;
    return clampedCropLocal(pos, crop);
  }

  /// Like `pointerToCropLocal`, but clamps an outside pointer to the crop
  /// edge so a drag that leaves the crop keeps tracking.
  function clampedCropLocal(pos: CssPoint, crop: CssRect): PhysicalPoint {
    const x = Math.min(Math.max(pos.x, crop.x), crop.x + crop.width);
    const y = Math.min(Math.max(pos.y, crop.y), crop.y + crop.height);
    const local = stageToPhysicalPoint({ x: x - crop.x, y: y - crop.y }, bounds.size, {
      width: stageWidth,
      height: stageHeight,
    });
    return { x: clampPositive(local.x), y: clampPositive(local.y) };
  }

  function insideRect(pos: CssPoint, rect: CssRect): boolean {
    return (
      pos.x >= rect.x &&
      pos.x <= rect.x + rect.width &&
      pos.y >= rect.y &&
      pos.y <= rect.y + rect.height
    );
  }

  function cropCssRect(): CssRect | null {
    if (!lastSelection) return null;
    return {
      x: (lastSelection.origin.x - bounds.origin.x) * scaleX(),
      y: (lastSelection.origin.y - bounds.origin.y) * scaleY(),
      width: lastSelection.size.width * scaleX(),
      height: lastSelection.size.height * scaleY(),
    };
  }

  function updateDimMask(rect: CssRect | null) {
    if (!dimMaskTop || !dimMaskBottom || !dimMaskLeft || !dimMaskRight || !stage) {
      return;
    }
    if (!rect) {
      dimMaskTop.visible(false);
      dimMaskBottom.visible(false);
      dimMaskLeft.visible(false);
      dimMaskRight.visible(false);
      return;
    }
    const w = stage.width();
    const h = stage.height();
    const right = rect.x + rect.width;
    const bottom = rect.y + rect.height;
    dimMaskTop.position({ x: 0, y: 0 });
    dimMaskTop.size({ width: w, height: clampPositive(rect.y) });
    dimMaskTop.visible(true);

    dimMaskBottom.position({ x: 0, y: bottom });
    dimMaskBottom.size({
      width: w,
      height: clampPositive(h - bottom),
    });
    dimMaskBottom.visible(true);

    dimMaskLeft.position({ x: 0, y: rect.y });
    dimMaskLeft.size({
      width: clampPositive(rect.x),
      height: clampPositive(rect.height),
    });
    dimMaskLeft.visible(true);

    dimMaskRight.position({ x: right, y: rect.y });
    dimMaskRight.size({
      width: clampPositive(w - right),
      height: clampPositive(rect.height),
    });
    dimMaskRight.visible(true);
  }

  function positionCropHandles(
    rect: { x: number; y: number; width: number; height: number } | null,
  ) {
    if (cropHandles.length !== 8 || !rect || fixedSelection) {
      for (const handle of cropHandles) handle.visible(false);
      return;
    }
    const positions: Array<{ x: number; y: number }> = [
      { x: rect.x - CROP_HANDLE_SIZE / 2, y: rect.y - CROP_HANDLE_SIZE / 2 },
      { x: rect.x + rect.width / 2 - CROP_HANDLE_SIZE / 2, y: rect.y - CROP_HANDLE_SIZE / 2 },
      { x: rect.x + rect.width - CROP_HANDLE_SIZE / 2, y: rect.y - CROP_HANDLE_SIZE / 2 },
      {
        x: rect.x + rect.width - CROP_HANDLE_SIZE / 2,
        y: rect.y + rect.height / 2 - CROP_HANDLE_SIZE / 2,
      },
      {
        x: rect.x + rect.width - CROP_HANDLE_SIZE / 2,
        y: rect.y + rect.height - CROP_HANDLE_SIZE / 2,
      },
      {
        x: rect.x + rect.width / 2 - CROP_HANDLE_SIZE / 2,
        y: rect.y + rect.height - CROP_HANDLE_SIZE / 2,
      },
      { x: rect.x - CROP_HANDLE_SIZE / 2, y: rect.y + rect.height - CROP_HANDLE_SIZE / 2 },
      { x: rect.x - CROP_HANDLE_SIZE / 2, y: rect.y + rect.height / 2 - CROP_HANDLE_SIZE / 2 },
    ];
    positions.forEach((pos, index) => {
      const handle = cropHandles[index];
      handle.position(pos);
      handle.size({ width: CROP_HANDLE_SIZE, height: CROP_HANDLE_SIZE });
      handle.visible(true);
    });
  }

  function cropHandleHit(
    pos: { x: number; y: number },
    rect: { x: number; y: number; width: number; height: number },
  ): HandlePosition | null {
    const positions: Array<[HandlePosition, number, number]> = [
      ["nw", rect.x, rect.y],
      ["n", rect.x + rect.width / 2, rect.y],
      ["ne", rect.x + rect.width, rect.y],
      ["e", rect.x + rect.width, rect.y + rect.height / 2],
      ["se", rect.x + rect.width, rect.y + rect.height],
      ["s", rect.x + rect.width / 2, rect.y + rect.height],
      ["sw", rect.x, rect.y + rect.height],
      ["w", rect.x, rect.y + rect.height / 2],
    ];
    const tolerance = CROP_HANDLE_SIZE;
    for (const [name, hx, hy] of positions) {
      if (Math.abs(pos.x - hx) <= tolerance && Math.abs(pos.y - hy) <= tolerance) {
        return name;
      }
    }
    return null;
  }

  function applyCropHandleDrag(
    startRect: { x: number; y: number; width: number; height: number },
    handle: HandlePosition,
    pos: { x: number; y: number },
  ) {
    let x = startRect.x;
    let y = startRect.y;
    let width = startRect.width;
    let height = startRect.height;
    switch (handle) {
      case "nw":
        width = startRect.width + (startRect.x - pos.x);
        height = startRect.height + (startRect.y - pos.y);
        x = pos.x;
        y = pos.y;
        break;
      case "n":
        height = startRect.height + (startRect.y - pos.y);
        y = pos.y;
        break;
      case "ne":
        width = pos.x - startRect.x;
        height = startRect.height + (startRect.y - pos.y);
        y = pos.y;
        break;
      case "e":
        width = pos.x - startRect.x;
        break;
      case "se":
        width = pos.x - startRect.x;
        height = pos.y - startRect.y;
        break;
      case "s":
        height = pos.y - startRect.y;
        break;
      case "sw":
        width = startRect.width + (startRect.x - pos.x);
        height = pos.y - startRect.y;
        x = pos.x;
        break;
      case "w":
        width = startRect.width + (startRect.x - pos.x);
        x = pos.x;
        break;
    }
    width = Math.max(4, width);
    height = Math.max(4, height);
    if (x < 0) {
      width += x;
      x = 0;
    }
    if (y < 0) {
      height += y;
      y = 0;
    }
    return { x, y, width, height };
  }

  function cropSelectionGeometry(): { x: number; y: number; width: number; height: number } | null {
    if (!cropSelectionRect) return null;
    const rect = {
      x: cropSelectionRect.x(),
      y: cropSelectionRect.y(),
      width: cropSelectionRect.width(),
      height: cropSelectionRect.height(),
    };
    return rect.width > 0 && rect.height > 0 ? rect : null;
  }

  function redrawCropOverlay(rect: CssRect | null) {
    liveCrop = rect && rect.width > 0 && rect.height > 0 ? rect : null;
    if (!cropSelectionRect || !cropSelectionBorder || !stage) return;
    if (!rect) {
      cropSelectionRect.size({ width: 0, height: 0 });
      cropSelectionRect.visible(false);
      cropSelectionBorder.visible(false);
      updateDimMask(null);
      positionCropHandles(null);
      return;
    }
    cropSelectionRect.position({ x: rect.x, y: rect.y });
    cropSelectionRect.size({ width: rect.width, height: rect.height });
    cropSelectionRect.visible(!fixedSelection);
    cropSelectionBorder.position({ x: rect.x, y: rect.y });
    cropSelectionBorder.size({ width: rect.width, height: rect.height });
    cropSelectionBorder.visible(!fixedSelection);
    updateDimMask(rect);
    positionCropHandles(gesture === "crop-create" ? null : rect);
  }

  function updateCrosshair() {
    // The crosshair guides the first drag; once a crop exists it would
    // only clutter the annotation work.
    const show = !fixedSelection && !!pointerPos && (!lastSelection || gesture === "crop-create");
    if (!show || !crosshairH || !crosshairV || !stage || !pointerPos) {
      crosshairH?.visible(false);
      crosshairV?.visible(false);
      return;
    }
    crosshairH.points([0, pointerPos.y, stage.width(), pointerPos.y]);
    crosshairV.points([pointerPos.x, 0, pointerPos.x, stage.height()]);
    crosshairH.visible(true);
    crosshairV.visible(true);
  }

  // ---- Pixel loupe --------------------------------------------------

  let loupeVisible = $derived(
    !fixedSelection &&
      imageState === "ready" &&
      pointerPos !== null &&
      (lastSelection === null || gesture === "crop-create" || gesture === "crop-resize"),
  );

  /// Physical desktop coordinate under the pointer.
  let pointerPhysical = $derived(
    pointerPos
      ? {
          x: bounds.origin.x + Math.floor(pointerPos.x / scaleX()),
          y: bounds.origin.y + Math.floor(pointerPos.y / scaleY()),
        }
      : null,
  );

  let loupePosition = $derived.by(() => {
    if (!pointerPos) return { left: 0, top: 0 };
    const gap = 22;
    const height = LOUPE_CSS + 30;
    const left =
      pointerPos.x + gap + LOUPE_CSS > stageWidth
        ? pointerPos.x - gap - LOUPE_CSS
        : pointerPos.x + gap;
    const top =
      pointerPos.y + gap + height > stageHeight ? pointerPos.y - gap - height : pointerPos.y + gap;
    return { left: Math.max(4, left), top: Math.max(4, top) };
  });

  function drawLoupe() {
    if (!loupeVisible || !loupeCanvas || !sourceImage || !pointerPos) return;
    let context: CanvasRenderingContext2D | null = null;
    try {
      context = loupeCanvas.getContext("2d");
    } catch {
      context = null;
    }
    if (!context) return;
    const imageScaleX = sourceImage.naturalWidth / stageWidth;
    const imageScaleY = sourceImage.naturalHeight / stageHeight;
    const centreX = Math.floor(pointerPos.x * imageScaleX);
    const centreY = Math.floor(pointerPos.y * imageScaleY);
    const half = Math.floor(LOUPE_SAMPLES / 2);
    const size = loupeCanvas.width;
    const cell = size / LOUPE_SAMPLES;
    context.imageSmoothingEnabled = false;
    context.fillStyle = "#0e1016";
    context.fillRect(0, 0, size, size);
    context.drawImage(
      sourceImage,
      centreX - half,
      centreY - half,
      LOUPE_SAMPLES,
      LOUPE_SAMPLES,
      0,
      0,
      size,
      size,
    );
    // Outline the exact pixel under the pointer.
    context.strokeStyle = "rgba(0, 0, 0, 0.85)";
    context.lineWidth = 3;
    context.strokeRect(half * cell, half * cell, cell, cell);
    context.strokeStyle = "#ffffff";
    context.lineWidth = 1.5;
    context.strokeRect(half * cell, half * cell, cell, cell);
    if (pixelReadsBlocked) return;
    try {
      // Sample from the middle of the centre cell we just drew.
      const data = context.getImageData(
        Math.floor(half * cell + cell / 2),
        Math.floor(half * cell + cell / 2),
        1,
        1,
      ).data;
      loupeHex =
        "#" + [data[0], data[1], data[2]].map((v) => v.toString(16).padStart(2, "0")).join("");
    } catch {
      // The frozen frame came from another origin without CORS, so the
      // canvas cannot be read. The magnifier still works; skip the hex.
      pixelReadsBlocked = true;
      loupeHex = null;
    }
  }

  // ---- Annotation rendering ----------------------------------------

  function blurSource(): BlurSource | null {
    if (!sourceImage || !lastSelection || imageState !== "ready") return null;
    const imageScaleX = sourceImage.naturalWidth / bounds.size.width;
    const imageScaleY = sourceImage.naturalHeight / bounds.size.height;
    return {
      image: sourceImage,
      cropX: (lastSelection.origin.x - bounds.origin.x) * imageScaleX,
      cropY: (lastSelection.origin.y - bounds.origin.y) * imageScaleY,
      scaleX: imageScaleX,
      scaleY: imageScaleY,
    };
  }

  /// Find the topmost annotation under a CSS pointer position.
  function annotationHitTest(pos: CssPoint): Annotation | null {
    const crop = cropCssRect();
    if (!crop) return null;
    const local = pointerToCropLocal(pos, crop);
    if (!local) return null;
    const tolerance = HIT_SLOP_CSS / scaleX();
    const sorted = [...annotationStore.annotations].sort((a, b) => b.zOrder - a.zOrder);
    for (const ann of sorted) {
      if (hitsAnnotation(ann, local, tolerance)) return ann;
    }
    return null;
  }

  /// Whether the pointer is inside the bounding box of a selected
  /// annotation, which grabs the selection for a move.
  function insideSelectedBounds(pos: CssPoint): boolean {
    const crop = cropCssRect();
    if (!crop) return false;
    const local = pointerToCropLocal(pos, crop);
    if (!local) return false;
    for (const ann of annotationStore.annotations) {
      if (!annotationStore.isSelected(ann.id)) continue;
      const b = geometryBounds(ann.geometry);
      if (
        local.x >= b.origin.x &&
        local.x <= b.origin.x + b.size.width &&
        local.y >= b.origin.y &&
        local.y <= b.origin.y + b.size.height
      ) {
        return true;
      }
    }
    return false;
  }

  function placeLayer(layer: Konva.Layer | null, crop: CssRect | null) {
    if (!layer) return;
    layer.position(crop ? { x: crop.x, y: crop.y } : { x: 0, y: 0 });
    // Annotation geometry is stored in physical framebuffer pixels while
    // Konva draws in stage CSS pixels. Convert at the layer boundary.
    layer.scale({ x: scaleX(), y: scaleY() });
  }

  function rerenderAnnotations() {
    if (!annotationLayer) return;
    annotationLayer.destroyChildren();
    highlightLayer?.destroyChildren();
    const crop = cropCssRect();
    placeLayer(annotationLayer, crop);
    placeLayer(highlightLayer, crop);
    const source = blurSource();
    const editingId = textEdit?.id ?? null;
    const ordered = [...annotationStore.annotations].sort(
      (a, b) => a.zOrder - b.zOrder || a.id - b.id,
    );
    const draft = annotationStore.draft;
    const all = draft ? [...ordered, draft] : ordered;
    for (const annotation of all) {
      // The annotation being re-edited is shown by the text editor.
      if (annotation.id === editingId) continue;
      const node = annotationNode(annotation, annotation === draft, source);
      const target =
        annotation.geometry.kind === "highlight"
          ? (highlightLayer ?? annotationLayer)
          : annotationLayer;
      target.add(node);
    }
    highlightLayer?.draw();
    annotationLayer.draw();
  }

  // Svelte action: focus the bound element on mount so the keyboard
  // lands in the text editor immediately.
  function focusOnMount(node: HTMLTextAreaElement) {
    node.focus();
    // Re-editing continues the existing text rather than replacing it.
    // The double-click that opened the field would otherwise leave the
    // browser's word selection on it, so the first key replaced the text.
    const caretToEnd = () => node.setSelectionRange(node.value.length, node.value.length);
    caretToEnd();
    requestAnimationFrame(caretToEnd);
    return {};
  }

  // ---- Annotation selection chrome ---------------------------------

  function rerenderSelection() {
    if (!annotationSelectionLayer) return;
    annotationSelectionLayer.destroyChildren();
    // `destroyChildren()` also destroys the marquee node. Recreate it on
    // every redraw or later Shift-marquee gestures become inert.
    marqueeRect = new Konva.Rect({
      x: 0,
      y: 0,
      width: 0,
      height: 0,
      stroke: "#7f83ff",
      strokeWidth: 1,
      dash: [3, 3],
      fill: "rgba(94, 98, 245, 0.12)",
      visible: false,
      listening: false,
    });
    annotationSelectionLayer.add(marqueeRect);
    const crop = cropCssRect();
    if (!crop) {
      annotationSelectionLayer.draw();
      return;
    }
    const sx = scaleX();
    const sy = scaleY();
    placeLayer(annotationSelectionLayer, crop);
    for (const ann of annotationStore.annotations) {
      if (!annotationStore.isSelected(ann.id) || ann.id === textEdit?.id) continue;
      const rect = geometryBounds(ann.geometry);
      if (!isSegmentGeometry(ann.geometry)) {
        // A bounding box around a segment is noise; its two endpoint
        // handles already show what is selected.
        const grow = 3 / sx;
        annotationSelectionLayer.add(
          new Konva.Rect({
            x: rect.origin.x - grow,
            y: rect.origin.y - grow,
            width: rect.size.width + grow * 2,
            height: rect.size.height + grow * 2,
            stroke: "#7f83ff",
            strokeWidth: 1.25 / sx,
            dash: [4 / sx, 3 / sx],
            listening: false,
          }),
        );
      }
      for (const handle of annotationStore.handlesFor(ann)) {
        if (handle === "move") continue;
        const at = annotationHandlePosition(ann.id, handle, rect);
        if (!at) continue;
        const sizeX = ANNOTATION_HANDLE_SIZE / sx;
        const sizeY = ANNOTATION_HANDLE_SIZE / sy;
        annotationSelectionLayer.add(
          new Konva.Rect({
            x: at.x - sizeX / 2,
            y: at.y - sizeY / 2,
            width: sizeX,
            height: sizeY,
            // Endpoint handles are round, box handles square.
            cornerRadius: isSegmentGeometry(ann.geometry) ? sizeX / 2 : 1.5 / sx,
            fill: "white",
            stroke: "#5b5ef6",
            strokeWidth: 1.5 / sx,
            listening: false,
          }),
        );
      }
    }
    annotationSelectionLayer.draw();
  }

  /// Compute the physical-pixel position of an annotation handle
  /// (excluding tail/tip, which are looked up directly from the
  /// geometry). Returns `null` for handles that don't apply to the
  /// bounding rect (e.g. `tail` geometry).
  function annotationHandlePosition(
    id: number,
    handle: TransformHandle,
    rect: { origin: { x: number; y: number }; size: { width: number; height: number } },
  ): { x: number; y: number } | null {
    const ann = annotationStore.annotations.find((a) => a.id === id);
    if (!ann) return null;
    const g = ann.geometry;
    if (g.kind === "arrow") {
      if (handle === "tail") return g.tail;
      if (handle === "tip") return g.tip;
      return null;
    }
    const { x, y, width: w, height: h } = { ...rect.origin, ...rect.size };
    switch (handle) {
      case "nw":
        return { x, y };
      case "n":
        return { x: x + w / 2, y };
      case "ne":
        return { x: x + w, y };
      case "e":
        return { x: x + w, y: y + h / 2 };
      case "se":
        return { x: x + w, y: y + h };
      case "s":
        return { x: x + w / 2, y: y + h };
      case "sw":
        return { x, y: y + h };
      case "w":
        return { x, y: y + h / 2 };
    }
    return null;
  }

  /// Hit-test the handles of the selected annotations.
  function annotationHandleHitTest(pos: CssPoint): {
    id: number;
    handle: TransformHandle;
  } | null {
    const crop = cropCssRect();
    if (!crop) return null;
    const local = pointerToCropLocal(pos, crop);
    if (!local) return null;
    const toleranceX = ANNOTATION_HANDLE_SIZE / scaleX();
    const toleranceY = ANNOTATION_HANDLE_SIZE / scaleY();
    for (const ann of annotationStore.annotations) {
      if (!annotationStore.isSelected(ann.id)) continue;
      const rect = geometryBounds(ann.geometry);
      for (const handle of annotationStore.handlesFor(ann)) {
        if (handle === "move") continue;
        const at = annotationHandlePosition(ann.id, handle, rect);
        if (!at) continue;
        if (Math.abs(at.x - local.x) <= toleranceX && Math.abs(at.y - local.y) <= toleranceY) {
          return { id: ann.id, handle };
        }
      }
    }
    return null;
  }

  // ---- Text editing --------------------------------------------------

  function beginTextDraft(local: PhysicalPoint) {
    const stroke = annotationStore.stroke;
    const pad = textPadding(stroke);
    const lineHeight = TEXT_FONT_PX[stroke] * TEXT_LINE_HEIGHT;
    // Put the first line's vertical centre where the user clicked.
    const origin = { x: local.x - pad, y: Math.round(local.y - pad - lineHeight / 2) };
    annotationStore.beginDraft("text", origin);
    textValue = "";
    textEdit = { id: null, origin };
  }

  function beginTextEdit(annotation: Annotation) {
    if (annotation.geometry.kind !== "text") return;
    annotationStore.selectOnly(annotation.id);
    textValue = annotation.geometry.text;
    textEdit = { id: annotation.id, origin: { ...annotation.geometry.origin } };
    rerenderAnnotations();
    rerenderSelection();
  }

  function commitTextEdit() {
    const edit = textEdit;
    if (!edit) return;
    textEdit = null;
    const text = textValue.replace(/\s+$/u, "");
    if (edit.id === null) {
      const stroke = annotationStore.draft?.stroke ?? annotationStore.stroke;
      annotationStore.commitText(text, measureTextBox(text, stroke));
    } else {
      const ann = annotationStore.annotations.find((a) => a.id === edit.id);
      if (ann) annotationStore.updateText(edit.id, text, measureTextBox(text, ann.stroke));
    }
    textValue = "";
    rerenderAnnotations();
    rerenderSelection();
  }

  function cancelTextEdit() {
    const edit = textEdit;
    if (!edit) return;
    textEdit = null;
    textValue = "";
    if (edit.id === null) annotationStore.cancelDraft();
    rerenderAnnotations();
    rerenderSelection();
  }

  /// Style of the annotation being typed: the draft's, or the edited one's.
  let textEditStyle = $derived.by(() => {
    if (!textEdit) return null;
    const ann =
      textEdit.id === null
        ? annotationStore.draft
        : (annotationStore.annotations.find((a) => a.id === textEdit!.id) ?? null);
    if (!ann) return null;
    const crop = cropCssRect();
    if (!crop) return null;
    const pad = textPadding(ann.stroke);
    const fontPx = TEXT_FONT_PX[ann.stroke] * scaleY();
    const color = COLOR_HEX[ann.color];
    // Re-measure as the user types so the field grows with the text.
    void fontLoaded;
    const box = measureTextBox(textValue || " ", ann.stroke);
    return {
      left: crop.x + (textEdit.origin.x + pad) * scaleX(),
      top: crop.y + (textEdit.origin.y + pad) * scaleY(),
      width: (box.width - pad * 2) * scaleX() + fontPx,
      height: (box.height - pad * 2) * scaleY(),
      fontPx,
      color,
      outline: contrastInk(color),
      outlinePx: TEXT_HALO_PX[ann.stroke] * 2 * scaleY(),
    };
  });

  /// Keep every text annotation's stored box in step with what its text
  /// measures at the current font and size preset.
  function syncTextSizes() {
    for (const ann of annotationStore.annotations) {
      if (ann.geometry.kind !== "text") continue;
      annotationStore.setMeasuredTextSize(ann.id, measureTextBox(ann.geometry.text, ann.stroke));
    }
  }

  // ---- Crop gestures -------------------------------------------------

  function startCropCreate(pos: CssPoint) {
    startPoint = pos;
    activeCropHandle = null;
    gesture = "crop-create";
    cropSelectionRect?.position(pos);
    cropSelectionRect?.size({ width: 0, height: 0 });
    cropSelectionRect?.visible(true);
    redrawCropOverlay({ x: pos.x, y: pos.y, width: 0, height: 0 });
  }

  function clampCropToStage(rect: CssRect): CssRect {
    return {
      ...rect,
      x: Math.min(Math.max(0, rect.x), Math.max(0, stageWidth - rect.width)),
      y: Math.min(Math.max(0, rect.y), Math.max(0, stageHeight - rect.height)),
    };
  }

  /// Move or resize the crop from the keyboard, in physical pixels.
  function nudgeCrop(dx: number, dy: number, resize: boolean) {
    if (!lastSelection || fixedSelection) return;
    const maxX = bounds.origin.x + bounds.size.width;
    const maxY = bounds.origin.y + bounds.size.height;
    let { x, y } = lastSelection.origin;
    let { width, height } = lastSelection.size;
    if (resize) {
      width = Math.min(Math.max(MIN_SELECTION_DIM, width + dx), maxX - x);
      height = Math.min(Math.max(MIN_SELECTION_DIM, height + dy), maxY - y);
    } else {
      x = Math.min(Math.max(bounds.origin.x, x + dx), maxX - width);
      y = Math.min(Math.max(bounds.origin.y, y + dy), maxY - height);
    }
    lastSelection = { origin: { x, y }, size: { width, height } };
    onSelectionChange(lastSelection);
    redrawCropOverlay(cropCssRect());
    overlayLayer?.draw();
  }

  // ---- Pointer / keyboard handlers ---------------------------------

  /// One step of "back out": the innermost in-flight thing is cancelled
  /// first, and only an idle stage asks the owner to close. Shared by
  /// Escape and right-click.
  function backOut() {
    if (textEdit) {
      cancelTextEdit();
      return;
    }
    if (annotationStore.transform) {
      gesture = null;
      annotationStore.cancelTransform();
      rerenderAnnotations();
      rerenderSelection();
      return;
    }
    if (annotationStore.draft) {
      gesture = null;
      annotationStore.cancelDraft();
      rerenderAnnotations();
      return;
    }
    if (gesture === "crop-create") {
      gesture = null;
      startPoint = null;
      redrawCropOverlay(cropCssRect());
      overlayLayer?.draw();
      return;
    }
    // Annotations are hidden while framing a recording, so clearing their
    // selection there would be an Escape with no visible effect.
    if (annotationStore.selection.size > 0 && !recordMode) {
      annotationStore.clearSelection();
      rerenderSelection();
      return;
    }
    // The crop lives in this component, not in the Rust orchestrator.
    // Clear it locally first; only a further step with no crop asks the
    // backend to cancel and hide the capture session.
    if (lastSelection && !fixedSelection) {
      annotationStore.clearForRecrop();
      redrawCropOverlay(null);
      emitPhysicalSelection(null);
      rerenderSelection();
      overlayLayer?.draw();
      return;
    }
    onCancel?.();
  }

  function handleKeyDown(event: KeyboardEvent) {
    // Text editing owns its keys. Let the textarea handler process them
    // instead of allowing the window-level shortcuts to fire too.
    if (
      event.target instanceof HTMLTextAreaElement ||
      event.target instanceof HTMLInputElement ||
      (event.target instanceof HTMLElement && event.target.isContentEditable)
    )
      return;
    const key = event.key.toLowerCase();
    const mod = event.ctrlKey || event.metaKey;
    if (recordMode) {
      handleRecordKeyDown(event, mod);
      return;
    }
    if (mod) {
      if (key === "z" && !event.shiftKey) {
        event.preventDefault();
        annotationStore.undo();
        return;
      }
      if ((key === "z" && event.shiftKey) || key === "y") {
        event.preventDefault();
        annotationStore.redo();
        return;
      }
      if (key === "s") {
        event.preventDefault();
        onSaveAs?.();
        return;
      }
      if (key === "a") {
        event.preventDefault();
        annotationStore.selectAll();
        return;
      }
      if (key === "d") {
        event.preventDefault();
        annotationStore.duplicateSelection();
        return;
      }
      // Ctrl+[ / Ctrl+] lower / raise; with Shift, send to back / bring
      // to front.
      if (key === "[" || key === "{") {
        event.preventDefault();
        if (event.shiftKey) annotationStore.sendToBackSelection();
        else annotationStore.lowerSelection();
        return;
      }
      if (key === "]" || key === "}") {
        event.preventDefault();
        if (event.shiftKey) annotationStore.bringToFrontSelection();
        else annotationStore.raiseSelection();
        return;
      }
      // Ctrl+C is the fast clipboard-only path and must not leave a
      // shelf card behind.
      if (key === "c" && lastSelection) {
        event.preventDefault();
        onCommit?.("clipboard");
      }
      return;
    }
    if (event.altKey && !event.key.startsWith("Arrow")) return;
    if (event.key.startsWith("Arrow")) {
      const step = event.shiftKey ? 10 : 1;
      const dx = event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0;
      const dy = event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0;
      if (annotationStore.selection.size > 0) {
        event.preventDefault();
        annotationStore.nudgeSelection(dx, dy);
      } else if (lastSelection && !fixedSelection) {
        // Arrows move the capture area; Alt+arrows resize it.
        event.preventDefault();
        nudgeCrop(dx, dy, event.altKey);
      }
      return;
    }
    const tool = TOOL_KEYS[key];
    if (tool && !event.shiftKey) {
      event.preventDefault();
      annotationStore.setTool(tool);
      return;
    }
    if (event.key === "Delete" || event.key === "Backspace") {
      if (annotationStore.selection.size > 0) {
        event.preventDefault();
        annotationStore.deleteSelection();
      }
      return;
    }
    // Enter publishes the normal shelf + clipboard result.
    if (event.key === "Enter" && lastSelection && !(event.target instanceof HTMLButtonElement)) {
      event.preventDefault();
      onCommit?.("shelf");
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      backOut();
    }
  }

  /// Keys while framing a recording: arrows adjust the area, Enter starts
  /// the recording, Escape backs out. Annotation and export shortcuts do
  /// not apply to a video.
  function handleRecordKeyDown(event: KeyboardEvent, mod: boolean) {
    if (mod) return;
    if (event.key.startsWith("Arrow")) {
      if (lastSelection && !fixedSelection) {
        event.preventDefault();
        const step = event.shiftKey ? 10 : 1;
        const dx = event.key === "ArrowLeft" ? -step : event.key === "ArrowRight" ? step : 0;
        const dy = event.key === "ArrowUp" ? -step : event.key === "ArrowDown" ? step : 0;
        nudgeCrop(dx, dy, event.altKey);
      }
      return;
    }
    if (event.altKey) return;
    if (event.key === "Enter" && lastSelection && !(event.target instanceof HTMLButtonElement)) {
      event.preventDefault();
      onCommit?.("shelf");
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      backOut();
    }
  }

  const HANDLE_CURSORS: Record<HandlePosition, string> = {
    nw: "nwse-resize",
    se: "nwse-resize",
    ne: "nesw-resize",
    sw: "nesw-resize",
    n: "ns-resize",
    s: "ns-resize",
    e: "ew-resize",
    w: "ew-resize",
  };

  /// Pick the cursor that tells the user what a press here would do.
  function cursorFor(pos: CssPoint): string {
    const crop = cropSelectionGeometry();
    if (!crop) return "crosshair";
    if (!fixedSelection) {
      const handle = cropHandleHit(pos, crop);
      if (handle) return HANDLE_CURSORS[handle];
    }
    if (!insideRect(pos, crop)) {
      return fixedSelection || annotationStore.annotations.length > 0 ? "default" : "crosshair";
    }
    if (recordMode) return fixedSelection ? "default" : "grab";
    const tool = annotationStore.tool;
    if (tool === "select") {
      const handle = annotationHandleHitTest(pos);
      if (handle) {
        return handle.handle in HANDLE_CURSORS
          ? HANDLE_CURSORS[handle.handle as HandlePosition]
          : "pointer";
      }
      if (annotationHitTest(pos) || insideSelectedBounds(pos)) return "move";
      return fixedSelection ? "default" : "grab";
    }
    return tool === "text" ? "text" : "crosshair";
  }

  function onPointerDown(shiftKey: boolean) {
    const pos = stage?.getPointerPosition();
    if (!pos) return;
    if (textEdit) {
      // A press outside the editor finishes typing; it does not also
      // start another shape.
      commitTextEdit();
      return;
    }
    const crop = cropSelectionGeometry();
    if (!crop) {
      if (!fixedSelection) startCropCreate(pos);
      return;
    }
    // Crop handles win over everything else so all eight stay draggable.
    if (!fixedSelection) {
      const hit = cropHandleHit(pos, crop);
      if (hit) {
        activeCropHandle = hit;
        gesture = "crop-resize";
        startPoint = pos;
        return;
      }
    }
    const local = pointerToCropLocal(pos, crop);
    if (!local) {
      // Outside the crop: start over, unless that would silently detach
      // existing annotations from the pixels they point at.
      if (!fixedSelection && annotationStore.annotations.length === 0) startCropCreate(pos);
      return;
    }
    if (recordMode) {
      // A recording has no annotations to edit: any press inside the
      // area moves it.
      if (!fixedSelection) {
        gesture = "crop-move";
        startPoint = pos;
        startRect = crop;
      }
      return;
    }
    const tool = annotationStore.tool;
    if (tool === "select") {
      const handleHit = annotationHandleHitTest(pos);
      if (handleHit) {
        annotationStore.beginTransform(handleHit.id, handleHit.handle, local);
        gesture = "annotation";
        return;
      }
      const hit = annotationHitTest(pos);
      if (hit && shiftKey) {
        annotationStore.selectToggle(hit.id);
        return;
      }
      if (hit && !annotationStore.isSelected(hit.id)) {
        annotationStore.selectOnly(hit.id);
      }
      if (hit || insideSelectedBounds(pos)) {
        // Press-and-drag moves the selection in one gesture.
        annotationStore.beginTranslateSelection(local);
        gesture = "annotation";
        return;
      }
      if (shiftKey) {
        marqueeStart = local;
        marqueeRect?.position(local);
        marqueeRect?.size({ width: 0, height: 0 });
        marqueeRect?.visible(true);
        gesture = "marquee";
        return;
      }
      annotationStore.clearSelection();
      if (!fixedSelection) {
        // Dragging empty space repositions the capture area.
        gesture = "crop-move";
        startPoint = pos;
        startRect = crop;
      }
      return;
    }
    const hit = annotationHitTest(pos);
    if (tool === "text") {
      if (hit?.geometry.kind === "text") beginTextEdit(hit);
      else beginTextDraft(local);
      return;
    }
    if (tool === "numbered_badge" && hit?.geometry.kind === "numbered_badge") {
      annotationStore.selectOnly(hit.id);
      return;
    }
    pendingSelectId = hit?.id ?? null;
    annotationStore.beginDraft(tool, local);
    gesture = "draft";
  }

  function onPointerMove(shiftKey: boolean) {
    const pos = stage?.getPointerPosition();
    if (!pos) return;
    pointerPos = pos;
    updateCrosshair();
    if (gesture === null) cursor = cursorFor(pos);
    const crop = cropCssRect();
    if (gesture === "draft") {
      if (crop) annotationStore.updateDraft(clampedCropLocal(pos, crop), shiftKey);
      rerenderAnnotations();
    } else if (gesture === "annotation") {
      if (!crop) return;
      const local = clampedCropLocal(pos, crop);
      if (annotationStore.transform?.kind === "transform") {
        annotationStore.updateTransform(local);
      } else if (annotationStore.transform?.kind === "translate") {
        annotationStore.updateTranslateSelection(local);
      }
      rerenderAnnotations();
      rerenderSelection();
    } else if (gesture === "marquee" && marqueeStart && marqueeRect && crop) {
      const local = clampedCropLocal(pos, crop);
      marqueeRect.position({
        x: Math.min(marqueeStart.x, local.x),
        y: Math.min(marqueeStart.y, local.y),
      });
      marqueeRect.size({
        width: Math.abs(local.x - marqueeStart.x),
        height: Math.abs(local.y - marqueeStart.y),
      });
      annotationSelectionLayer?.draw();
    } else if (gesture === "crop-resize" && activeCropHandle) {
      const existing = cropSelectionGeometry();
      if (existing) redrawCropOverlay(applyCropHandleDrag(existing, activeCropHandle, pos));
    } else if (gesture === "crop-create" && startPoint) {
      redrawCropOverlay({
        x: Math.min(startPoint.x, pos.x),
        y: Math.min(startPoint.y, pos.y),
        width: Math.abs(pos.x - startPoint.x),
        height: Math.abs(pos.y - startPoint.y),
      });
    } else if (gesture === "crop-move" && startPoint && startRect) {
      cursor = "grabbing";
      redrawCropOverlay(
        clampCropToStage({
          ...startRect,
          x: startRect.x + pos.x - startPoint.x,
          y: startRect.y + pos.y - startPoint.y,
        }),
      );
      // Annotations are crop-local, so they travel with the crop.
      const moved = cropSelectionGeometry();
      placeLayer(annotationLayer, moved);
      placeLayer(highlightLayer, moved);
      placeLayer(annotationSelectionLayer, moved);
      annotationLayer?.draw();
      highlightLayer?.draw();
      annotationSelectionLayer?.draw();
    }
    overlayLayer?.draw();
    drawLoupe();
  }

  function onPointerUp(editModifier: boolean) {
    const finished = gesture;
    if (finished === null) return;
    gesture = null;
    if (finished === "draft") {
      const draft = annotationStore.draft;
      const before = annotationStore.annotations.length;
      annotationStore.commitDraft();
      // A click with a drawing tool on an existing annotation selects it
      // rather than leaving a stray dot.
      if (draft && annotationStore.annotations.length === before && pendingSelectId !== null) {
        annotationStore.selectOnly(pendingSelectId);
      }
      pendingSelectId = null;
      rerenderAnnotations();
      rerenderSelection();
      return;
    }
    if (finished === "annotation") {
      if (annotationStore.transform?.kind === "transform") annotationStore.endTransform();
      else if (annotationStore.transform?.kind === "translate") {
        annotationStore.endTranslateSelection();
      }
      rerenderAnnotations();
      rerenderSelection();
      return;
    }
    if (finished === "marquee") {
      if (marqueeRect) {
        const rect = {
          origin: { x: clampPositive(marqueeRect.x()), y: clampPositive(marqueeRect.y()) },
          size: {
            width: clampPositive(marqueeRect.width()),
            height: clampPositive(marqueeRect.height()),
          },
        };
        marqueeRect.visible(false);
        if (rect.size.width >= MIN_SELECTION_DIM && rect.size.height >= MIN_SELECTION_DIM) {
          annotationStore.selectMarquee(rect, "add");
        }
      }
      marqueeStart = null;
      rerenderSelection();
      return;
    }
    // Crop gestures.
    activeCropHandle = null;
    startPoint = null;
    startRect = null;
    const rect = cropSelectionGeometry();
    if (!rect || rect.width < MIN_SELECTION_DIM || rect.height < MIN_SELECTION_DIM) {
      // A stray click must not discard an existing selection.
      const previous = finished === "crop-create" ? null : cropCssRect();
      redrawCropOverlay(previous);
      if (!previous) emitPhysicalSelection(null);
      overlayLayer?.draw();
      return;
    }
    redrawCropOverlay(rect);
    emitPhysicalSelection(rect);
    overlayLayer?.draw();
    if (finished === "crop-create" && lastSelection) {
      onSelectionComplete?.(lastSelection, editModifier);
    }
  }

  onMount(() => {
    stage = new Konva.Stage({
      container,
      width: stageWidth,
      height: stageHeight,
    });

    imageLayer = new Konva.Layer();
    highlightLayer = new Konva.Layer({ listening: false });
    overlayLayer = new Konva.Layer();
    annotationLayer = new Konva.Layer({ listening: false });
    annotationSelectionLayer = new Konva.Layer({ listening: false });
    stage.add(imageLayer);
    stage.add(highlightLayer);
    stage.add(overlayLayer);
    stage.add(annotationLayer);
    stage.add(annotationSelectionLayer);
    // Multiply the highlight layer into the frozen frame so the preview
    // matches the exported marker.
    const highlightCanvas = highlightLayer.getNativeCanvasElement?.();
    if (highlightCanvas) highlightCanvas.style.mixBlendMode = "multiply";

    const img = new Image();
    img.onload = () => {
      sourceImage = img;
      imageState = "ready";
      imageNode = new Konva.Image({
        image: img,
        x: 0,
        y: 0,
        width: stageWidth,
        height: stageHeight,
      });
      imageLayer?.add(imageNode);
      imageLayer?.draw();
    };
    img.onerror = () => {
      imageState = "error";
    };
    try {
      img.src = resolveAssetUrl(assetUrl);
    } catch {
      imageState = "error";
    }

    const dimAttrs = {
      fill: "rgba(0, 0, 0, 0.5)",
      listening: false,
      visible: false,
    };
    dimMaskTop = new Konva.Rect({ ...dimAttrs, x: 0, y: 0, width: stageWidth, height: 0 });
    dimMaskBottom = new Konva.Rect({ ...dimAttrs, x: 0, y: 0, width: stageWidth, height: 0 });
    dimMaskLeft = new Konva.Rect({ ...dimAttrs, x: 0, y: 0, width: 0, height: stageHeight });
    dimMaskRight = new Konva.Rect({ ...dimAttrs, x: 0, y: 0, width: 0, height: stageHeight });
    overlayLayer.add(dimMaskTop);
    overlayLayer.add(dimMaskBottom);
    overlayLayer.add(dimMaskLeft);
    overlayLayer.add(dimMaskRight);

    const crosshairAttrs = {
      stroke: "rgba(255, 255, 255, 0.55)",
      strokeWidth: 1,
      listening: false,
      visible: false,
      dash: [4, 4],
    };
    crosshairH = new Konva.Line({ ...crosshairAttrs, points: [0, 0, 0, 0] });
    crosshairV = new Konva.Line({ ...crosshairAttrs, points: [0, 0, 0, 0] });
    overlayLayer.add(crosshairH);
    overlayLayer.add(crosshairV);

    // The crop outline is a dark hairline under a white one so it reads
    // on any background without tinting the captured pixels.
    cropSelectionRect = new Konva.Rect({
      x: 0,
      y: 0,
      width: 0,
      height: 0,
      stroke: "rgba(0, 0, 0, 0.55)",
      strokeWidth: 3,
      listening: false,
      visible: false,
    });
    cropSelectionBorder = new Konva.Rect({
      x: 0,
      y: 0,
      width: 0,
      height: 0,
      stroke: recordMode ? RECORD_FRAME_STROKE : FRAME_STROKE,
      strokeWidth: 1,
      listening: false,
      visible: false,
    });
    overlayLayer.add(cropSelectionRect);
    overlayLayer.add(cropSelectionBorder);

    cropHandles = Array.from({ length: 8 }, () => {
      const handle = new Konva.Rect({
        x: 0,
        y: 0,
        width: CROP_HANDLE_SIZE,
        height: CROP_HANDLE_SIZE,
        cornerRadius: 2,
        fill: "white",
        stroke: "rgba(0, 0, 0, 0.6)",
        strokeWidth: 1,
        visible: false,
        listening: false,
      });
      overlayLayer!.add(handle);
      return handle;
    });

    stage.on("mousedown", (event) => {
      // Only the primary button draws; right-click backs out.
      if ((event.evt.button ?? 0) !== 0) return;
      onPointerDown(!!event.evt.shiftKey);
      // The press that opens the text field must not also move focus
      // back to the page, or the field would close before a key lands.
      if (textEdit) event.evt.preventDefault?.();
    });
    stage.on("mousemove", (event) => onPointerMove(!!event.evt.shiftKey));
    stage.on("mouseup", (event) => onPointerUp(!!(event.evt.ctrlKey || event.evt.metaKey)));
    stage.on("dblclick", () => {
      const pos = stage?.getPointerPosition();
      if (!pos || textEdit || recordMode) return;
      const hit = annotationHitTest(pos);
      if (hit?.geometry.kind === "text") beginTextEdit(hit);
    });
    stage.on("mouseleave", () => {
      pointerPos = null;
      updateCrosshair();
      overlayLayer?.draw();
    });

    // A release outside the canvas (editor window) must still end the
    // gesture, or the next move would keep dragging with no button held.
    const onWindowMouseUp = (event: MouseEvent) => onPointerUp(event.ctrlKey || event.metaKey);
    const onContextMenu = (event: MouseEvent) => {
      event.preventDefault();
      backOut();
    };
    window.addEventListener("mouseup", onWindowMouseUp);
    window.addEventListener("keydown", handleKeyDown);
    container.addEventListener("contextmenu", onContextMenu);
    void loadAnnotationFont().then((loaded) => {
      fontLoaded = loaded;
    });
    return () => {
      img.onload = null;
      img.onerror = null;
      window.removeEventListener("mouseup", onWindowMouseUp);
      window.removeEventListener("keydown", handleKeyDown);
      container.removeEventListener("contextmenu", onContextMenu);
      stage?.destroy();
    };
  });

  // Refresh the annotation + selection chrome whenever the store, the
  // crop, the viewport, the image or the font changes.
  $effect(() => {
    if (fixedSelection && stage && !lastSelection) {
      lastSelection = bounds;
      onSelectionChange(bounds);
      redrawCropOverlay(cropCssRect());
    }
    void annotationStore.tool;
    void annotationStore.color;
    void annotationStore.stroke;
    void annotationStore.annotations;
    void annotationStore.draft;
    void annotationStore.selection;
    void annotationStore.selection.size;
    void lastSelection;
    void imageState;
    void textEdit;
    const width = stageWidth;
    const height = stageHeight;
    if (fontLoaded) syncTextSizes();
    if (stage) {
      imageNode?.size({ width, height });
      stage.size({ width, height });
      imageLayer?.batchDraw();
      const crop = cropCssRect();
      if (crop && gesture === null) redrawCropOverlay(crop);
    }
    rerenderAnnotations();
    rerenderSelection();
  });

  // Switching between a still and a recording restyles the frame and
  // hides the still's annotations without touching the store, so
  // switching back restores them exactly.
  $effect(() => {
    const record = recordMode;
    cropSelectionBorder?.stroke(record ? RECORD_FRAME_STROKE : FRAME_STROKE);
    cropSelectionBorder?.strokeWidth(record ? 2 : 1);
    annotationLayer?.visible(!record);
    highlightLayer?.visible(!record);
    annotationSelectionLayer?.visible(!record);
    // Re-apply once the layers exist and the image has loaded.
    void imageState;
    stage?.batchDraw();
  });

  $effect(() => {
    void pointerPos;
    void loupeCanvas;
    if (loupeVisible) drawLoupe();
  });
</script>

<div
  class="stage-container"
  bind:this={container}
  data-testid="konva-stage"
  data-image-state={imageState}
  data-has-selection={lastSelection ? "true" : "false"}
  data-active-tool={annotationStore.tool}
  data-draft={annotationStore.draft ? "true" : "false"}
  data-annotation-selection={annotationStore.selection.size}
  style:width="{stageWidth}px"
  style:height="{stageHeight}px"
  style:cursor
></div>

{#if imageState !== "ready"}
  <div class="image-status">
    {#if imageState === "error"}
      <p role="alert">Could not load the screenshot. Close it and try capturing again.</p>
      <button type="button" onclick={() => onCancel?.()}>Close screenshot</button>
    {:else}
      <p role="status">Loading screenshot…</p>
    {/if}
  </div>
{/if}

{#if liveCrop && !fixedSelection}
  {@const physical = cssToPhysicalRect(liveCrop)}
  <div
    class="size-label"
    data-testid="selection-size"
    style:left="{liveCrop.x}px"
    style:top="{liveCrop.y >= 30 ? liveCrop.y - 28 : liveCrop.y + 6}px"
    class:inside={liveCrop.y < 30}
  >
    {physical.size.width} × {physical.size.height}
  </div>
{/if}

{#if loupeVisible && pointerPhysical}
  <div
    class="loupe"
    data-testid="loupe"
    aria-hidden="true"
    style:left="{loupePosition.left}px"
    style:top="{loupePosition.top}px"
    style:width="{LOUPE_CSS}px"
  >
    <canvas
      bind:this={loupeCanvas}
      width={LOUPE_CSS * 2}
      height={LOUPE_CSS * 2}
      style:width="{LOUPE_CSS}px"
      style:height="{LOUPE_CSS}px"
    ></canvas>
    <div class="loupe-readout">
      <span>{pointerPhysical.x}, {pointerPhysical.y}</span>
      {#if loupeHex}
        <span class="loupe-hex">
          <span class="loupe-swatch" style:background={loupeHex}></span>{loupeHex}
        </span>
      {/if}
    </div>
  </div>
{/if}

{#if textEdit && textEditStyle}
  <textarea
    class="text-editor"
    data-testid="text-editor"
    aria-label="Annotation text"
    spellcheck="false"
    use:focusOnMount
    bind:value={textValue}
    style:left="{textEditStyle.left}px"
    style:top="{textEditStyle.top}px"
    style:width="{Math.max(textEditStyle.width, 24)}px"
    style:height="{textEditStyle.height}px"
    style:font-size="{textEditStyle.fontPx}px"
    style:font-family={`"${ANNOTATION_FONT_FAMILY}", Arial, sans-serif`}
    style:line-height={TEXT_LINE_HEIGHT}
    style:color={textEditStyle.color}
    style:-webkit-text-stroke="{textEditStyle.outlinePx}px {textEditStyle.outline}"
    onkeydown={(event) => {
      if (event.key === "Enter" && !event.shiftKey && !isComposing) {
        event.preventDefault();
        commitTextEdit();
      } else if (event.key === "Escape" && !isComposing) {
        event.preventDefault();
        event.stopPropagation();
        cancelTextEdit();
      }
    }}
    onblur={() => commitTextEdit()}
    oncompositionstart={() => {
      isComposing = true;
    }}
    oncompositionend={() => {
      isComposing = false;
    }}
  ></textarea>
{/if}

<style>
  .image-status {
    position: absolute;
    inset: 0;
    z-index: 15;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    background: #12141a;
    color: #e6e9f2;
    padding: 24px;
    text-align: center;
  }
  .image-status button {
    font: inherit;
    padding: 8px 14px;
    border-radius: 7px;
    border: 1px solid rgba(255, 255, 255, 0.22);
    background: rgba(255, 255, 255, 0.08);
    color: #ffffff;
    cursor: pointer;
  }
  .image-status button:focus-visible {
    outline: 2px solid #7fb3ff;
    outline-offset: 2px;
  }
  .stage-container {
    position: relative;
    width: 100%;
    height: 100%;
  }
  .size-label {
    position: absolute;
    z-index: 12;
    padding: 3px 8px;
    border-radius: 6px;
    background: rgba(18, 20, 26, 0.88);
    border: 1px solid rgba(255, 255, 255, 0.14);
    color: #f3f5fb;
    font:
      600 12px/1.4 "Segoe UI",
      system-ui,
      sans-serif;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    pointer-events: none;
  }
  .size-label.inside {
    margin-left: 6px;
  }
  .loupe {
    position: absolute;
    z-index: 14;
    overflow: hidden;
    border-radius: 10px;
    border: 1px solid rgba(255, 255, 255, 0.28);
    background: #0e1016;
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.5);
    pointer-events: none;
  }
  .loupe canvas {
    display: block;
    image-rendering: pixelated;
  }
  .loupe-readout {
    display: flex;
    justify-content: space-between;
    gap: 6px;
    padding: 4px 7px 5px;
    color: #e6e9f2;
    font:
      600 11px/1.4 "Cascadia Mono",
      Consolas,
      ui-monospace,
      monospace;
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .loupe-hex {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    text-transform: uppercase;
  }
  .loupe-swatch {
    width: 9px;
    height: 9px;
    border-radius: 2px;
    border: 1px solid rgba(255, 255, 255, 0.5);
  }
  .text-editor {
    position: absolute;
    z-index: 10;
    margin: 0;
    padding: 0;
    border: none;
    outline: 1px dashed rgba(255, 255, 255, 0.75);
    outline-offset: 4px;
    border-radius: 2px;
    background: transparent;
    font-weight: 700;
    paint-order: stroke fill;
    caret-color: #ffffff;
    white-space: pre;
    overflow: hidden;
    resize: none;
    box-sizing: content-box;
    pointer-events: auto;
  }
</style>
