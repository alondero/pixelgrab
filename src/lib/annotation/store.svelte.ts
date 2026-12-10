import type {
  Annotation,
  AnnotationColor,
  AnnotationGeometry,
  AnnotationStroke,
  AnnotationTool,
  PhysicalPoint,
  PhysicalSize,
  RevisionMetadata,
} from "$lib/ipc/types";
import {
  BADGE_RADIUS_BY_STROKE,
  constrainToOctant,
  constrainToSquare,
  geometryBounds,
  isBoxGeometry,
  isSegmentGeometry,
  translateGeometry,
  type PhysicalRect,
} from "./shapes";

export type { PhysicalRect } from "./shapes";

export const BADGE_RADIUS_PX = 18;

export const DEFAULT_BLUR_RADIUS = 12;

const FREEHAND_MIN_STEP = 2;

const MIN_BOX_DIMENSION = 4;

export type TransformHandle =
  | "nw"
  | "n"
  | "ne"
  | "e"
  | "se"
  | "s"
  | "sw"
  | "w"
  | "tail"
  | "tip"
  | "left"
  | "right"
  | "move";

export type SelectionColorState = AnnotationColor | "mixed" | null;
export type SelectionStrokeState = AnnotationStroke | "mixed" | null;

interface Snapshot {
  annotations: Annotation[];
  selectedIds: number[];
}

interface TransformState {
  kind: "transform" | "translate";
  snapshot: Snapshot;
  ids: number[];
  handle?: TransformHandle;
  startCursor: PhysicalPoint;
  initialGeometry: AnnotationGeometry | null;
  initialGeometryMap: Map<number, AnnotationGeometry> | null;
}

interface AnnotationStore {
  tool: AnnotationTool;
  color: AnnotationColor;
  stroke: AnnotationStroke;
  annotations: Annotation[];
  draft: Annotation | null;
  draftAnchor: PhysicalPoint | null;
  highlightColor: AnnotationColor;
  shapeColor: AnnotationColor | null;
  nextId: number;
  badgeCounter: number;
  selection: Set<number>;
  history: {
    past: Snapshot[];
    future: Snapshot[];
  };
  transform: TransformState | null;
}

function defaultState(): AnnotationStore {
  return {
    tool: "arrow",
    color: "red",
    stroke: "medium",
    annotations: [],
    draft: null,
    draftAnchor: null,
    highlightColor: "yellow",
    shapeColor: null,
    nextId: 1,
    badgeCounter: 1,
    selection: new Set<number>(),
    history: { past: [], future: [] },
    transform: null,
  };
}

function snapshotOf(state: AnnotationStore): Snapshot {
  return {
    annotations: $state.snapshot(state.annotations) as Annotation[],
    selectedIds: Array.from(state.selection),
  };
}

function createAnnotationStore() {
  const inner: AnnotationStore = $state(defaultState());

  function pushHistory() {
    inner.history.past.push(snapshotOf(inner));
    inner.history.future = [];
    if (inner.history.past.length > 256) {
      inner.history.past.splice(0, inner.history.past.length - 256);
    }
  }

  function nextId(): number {
    const id = inner.nextId;
    inner.nextId += 1;
    return id;
  }

  function promoteDraft() {
    if (!inner.draft) return;
    if (!inner.annotations.includes(inner.draft)) {
      inner.annotations.push(inner.draft);
    }
    inner.draft = null;
    inner.draftAnchor = null;
  }

  function isDraftDegenerate(): boolean {
    const draft = inner.draft;
    if (!draft) return true;
    const g = draft.geometry;
    if (isSegmentGeometry(g)) {
      return Math.hypot(g.tip.x - g.tail.x, g.tip.y - g.tail.y) < 4;
    }
    if (g.kind === "text") {
      return g.text.trim().length === 0;
    }
    if (isBoxGeometry(g)) {
      return g.size.width < 4 || g.size.height < 4;
    }
    if (g.kind === "freehand") {
      const bounds = geometryBounds(g);
      return g.points.length < 2 || (bounds.size.width < 3 && bounds.size.height < 3);
    }
    return false;
  }

  function dropHistoryIfUnchanged() {
    const t = inner.transform;
    if (!t) return;
    const before = JSON.stringify(t.snapshot.annotations);
    const after = JSON.stringify($state.snapshot(inner.annotations));
    if (before === after) inner.history.past.pop();
  }

  function findById(id: number): Annotation | undefined {
    return inner.annotations.find((a) => a.id === id);
  }

  function annotationBounds(annotation: Annotation): PhysicalRect {
    return geometryBounds(annotation.geometry);
  }

  function rectIntersects(a: PhysicalRect, b: PhysicalRect): boolean {
    return !(
      a.origin.x + a.size.width < b.origin.x ||
      b.origin.x + b.size.width < a.origin.x ||
      a.origin.y + a.size.height < b.origin.y ||
      b.origin.y + b.size.height < a.origin.y
    );
  }

  function selectedAnnotations(): Annotation[] {
    const ids = inner.selection;
    const out: Annotation[] = [];
    for (const ann of inner.annotations) {
      if (ids.has(ann.id)) out.push(ann);
    }
    return out;
  }

  function clampPoint(p: PhysicalPoint): PhysicalPoint {
    return { x: Math.round(p.x), y: Math.round(p.y) };
  }

  function restoreSnapshot(snap: Snapshot) {
    inner.annotations = snap.annotations;
    inner.selection.clear();
    for (const id of snap.selectedIds) {
      inner.selection.add(id);
    }
  }

  return {
    get tool() {
      return inner.tool;
    },
    get color() {
      return inner.color;
    },
    get stroke() {
      return inner.stroke;
    },
    get annotations() {
      return inner.annotations;
    },
    get draft() {
      return inner.draft;
    },
    get badgeCounter() {
      return inner.badgeCounter;
    },
    get selection() {
      return inner.selection;
    },
    get canUndo() {
      return inner.history.past.length > 0;
    },
    get canRedo() {
      return inner.history.future.length > 0;
    },
    get transform() {
      return inner.transform;
    },

    setTool(tool: AnnotationTool) {
      if (inner.tool === tool) return;
      const leavingHighlight = inner.tool === "highlight";
      inner.tool = tool;
      if (tool !== "select") {
        inner.selection.clear();
      }
      if (leavingHighlight) {
        inner.highlightColor = inner.color;
        if (inner.shapeColor) inner.color = inner.shapeColor;
        inner.shapeColor = null;
      }
      if (tool === "highlight") {
        inner.shapeColor = inner.color;
        inner.color = inner.highlightColor === "white" ? "yellow" : inner.highlightColor;
      }
    },
    setColor(color: AnnotationColor) {
      inner.color = color;
    },
    setStroke(stroke: AnnotationStroke) {
      inner.stroke = stroke;
    },

    beginDraft(kind: AnnotationGeometry["kind"], point: { x: number; y: number }) {
      const id = nextId();
      let geometry: AnnotationGeometry;
      switch (kind) {
        case "arrow":
        case "line":
          geometry = { kind, tail: point, tip: point };
          break;
        case "rectangle":
        case "ellipse":
        case "highlight":
          geometry = { kind, origin: point, size: { width: 0, height: 0 } };
          break;
        case "freehand":
          geometry = { kind: "freehand", points: [point] };
          break;
        case "numbered_badge":
          geometry = {
            kind: "numbered_badge",
            center: point,
            radius: BADGE_RADIUS_BY_STROKE[inner.stroke],
          };
          break;
        case "text":
          geometry = {
            kind: "text",
            origin: point,
            size: { width: 0, height: 0 },
            text: "",
          };
          break;
        case "blur":
          geometry = {
            kind: "blur",
            origin: point,
            size: { width: 0, height: 0 },
            radius: DEFAULT_BLUR_RADIUS,
          };
          break;
      }
      const annotation: Annotation = {
        id,
        geometry,
        color: inner.color,
        stroke: inner.stroke,
        zOrder: inner.annotations.length + 1,
        ...(kind === "numbered_badge" ? { number: inner.badgeCounter } : {}),
      };
      inner.draft = annotation;
      inner.draftAnchor = { ...point };
      if (kind === "numbered_badge") {
        inner.badgeCounter += 1;
      }
    },

    updateDraft(point: { x: number; y: number }, constrain = false) {
      const draft = inner.draft;
      const anchor = inner.draftAnchor;
      if (!draft || !anchor) return;
      const g = draft.geometry;
      if (isSegmentGeometry(g)) {
        g.tip = constrain ? constrainToOctant(anchor, point) : point;
      } else if (g.kind === "text") {
        g.origin = point;
        inner.draftAnchor = { ...point };
      } else if (isBoxGeometry(g)) {
        const corner =
          constrain && g.kind !== "highlight" ? constrainToSquare(anchor, point) : point;
        g.origin = { x: Math.min(anchor.x, corner.x), y: Math.min(anchor.y, corner.y) };
        g.size = {
          width: Math.abs(corner.x - anchor.x),
          height: Math.abs(corner.y - anchor.y),
        };
      } else if (g.kind === "freehand") {
        const last = g.points[g.points.length - 1];
        if (Math.hypot(point.x - last.x, point.y - last.y) >= FREEHAND_MIN_STEP) {
          g.points.push({ x: point.x, y: point.y });
        }
      } else {
        g.center = point;
      }
    },

    commitText(text: string, size?: PhysicalSize): void {
      const draft = inner.draft;
      if (!draft || draft.geometry.kind !== "text") return;
      draft.geometry.text = text;
      if (size) draft.geometry.size = size;
      if (isDraftDegenerate()) {
        inner.draft = null;
        inner.draftAnchor = null;
        return;
      }
      pushHistory();
      promoteDraft();
    },

    updateText(id: number, text: string, size: PhysicalSize): void {
      const ann = findById(id);
      if (!ann || ann.geometry.kind !== "text") return;
      if (ann.geometry.text === text) return;
      pushHistory();
      if (text.trim().length === 0) {
        inner.annotations = inner.annotations.filter((a) => a.id !== id);
        inner.selection.delete(id);
        return;
      }
      ann.geometry = { ...ann.geometry, text, size };
    },

    setMeasuredTextSize(id: number, size: PhysicalSize): void {
      const ann = findById(id);
      if (!ann || ann.geometry.kind !== "text") return;
      if (ann.geometry.size.width === size.width && ann.geometry.size.height === size.height) {
        return;
      }
      ann.geometry = { ...ann.geometry, size };
    },

    commitDraft(): void {
      const draft = inner.draft;
      if (!draft) return;
      if (isDraftDegenerate()) {
        inner.draft = null;
        inner.draftAnchor = null;
        return;
      }
      pushHistory();
      promoteDraft();
    },

    cancelDraft() {
      inner.draft = null;
      inner.draftAnchor = null;
    },

    selectOnly(id: number | null) {
      if (id === null) {
        inner.selection.clear();
        return;
      }
      inner.tool = "select";
      inner.selection.clear();
      inner.selection.add(id);
    },
    selectAdd(id: number) {
      inner.selection.add(id);
    },
    selectRemove(id: number) {
      inner.selection.delete(id);
    },
    selectToggle(id: number) {
      if (inner.selection.has(id)) {
        inner.selection.delete(id);
      } else {
        inner.selection.add(id);
      }
    },
    selectMarquee(rect: PhysicalRect, mode: "replace" | "add") {
      if (mode === "replace") {
        inner.selection.clear();
      }
      for (const ann of inner.annotations) {
        if (rectIntersects(annotationBounds(ann), rect)) {
          inner.selection.add(ann.id);
        }
      }
    },
    selectAll() {
      if (inner.annotations.length === 0) return;
      inner.tool = "select";
      for (const ann of inner.annotations) {
        inner.selection.add(ann.id);
      }
    },
    clearSelection() {
      inner.selection.clear();
    },
    isSelected(id: number): boolean {
      return inner.selection.has(id);
    },
    selectionBounds(): PhysicalRect | null {
      const anns = selectedAnnotations();
      if (anns.length === 0) return null;
      let minX = Infinity;
      let minY = Infinity;
      let maxX = -Infinity;
      let maxY = -Infinity;
      for (const ann of anns) {
        const b = annotationBounds(ann);
        minX = Math.min(minX, b.origin.x);
        minY = Math.min(minY, b.origin.y);
        maxX = Math.max(maxX, b.origin.x + b.size.width);
        maxY = Math.max(maxY, b.origin.y + b.size.height);
      }
      return {
        origin: { x: minX, y: minY },
        size: { width: Math.max(0, maxX - minX), height: Math.max(0, maxY - minY) },
      };
    },
    selectionColor(): SelectionColorState {
      const anns = selectedAnnotations();
      if (anns.length === 0) return null;
      const first = anns[0].color;
      for (const ann of anns) {
        if (ann.color !== first) return "mixed";
      }
      return first;
    },
    selectionStroke(): SelectionStrokeState {
      const anns = selectedAnnotations();
      if (anns.length === 0) return null;
      const first = anns[0].stroke;
      for (const ann of anns) {
        if (ann.stroke !== first) return "mixed";
      }
      return first;
    },

    handlesFor(annotation: Annotation): TransformHandle[] {
      const g = annotation.geometry;
      switch (g.kind) {
        case "arrow":
        case "line":
          return ["move", "tail", "tip"];
        case "rectangle":
        case "ellipse":
        case "highlight":
        case "blur":
          return ["move", "nw", "n", "ne", "e", "se", "s", "sw", "w"];
        case "text":
        case "numbered_badge":
        case "freehand":
          return ["move"];
      }
    },

    beginTransform(id: number, handle: TransformHandle, cursor: PhysicalPoint) {
      const ann = findById(id);
      if (!ann) return;
      if (inner.transform) return;
      pushHistory();
      inner.transform = {
        kind: "transform",
        snapshot: snapshotOf(inner),
        ids: [id],
        handle,
        startCursor: clampPoint(cursor),
        initialGeometry: $state.snapshot(ann.geometry) as AnnotationGeometry,
        initialGeometryMap: null,
      };
    },
    updateTransform(cursor: PhysicalPoint) {
      const t = inner.transform;
      if (!t || t.kind !== "transform" || t.ids.length === 0) return;
      const id = t.ids[0];
      const ann = findById(id);
      if (!ann || !t.initialGeometry) return;
      const c = clampPoint(cursor);
      const dx = c.x - t.startCursor.x;
      const dy = c.y - t.startCursor.y;
      const g = t.initialGeometry;
      const handle = t.handle;
      if (handle === "move") {
        ann.geometry = translateGeometry(g, dx, dy);
        return;
      }
      if (isSegmentGeometry(g)) {
        if (handle === "tail") ann.geometry = { ...g, tail: c };
        else if (handle === "tip") ann.geometry = { ...g, tip: c };
        return;
      }
      if (isBoxGeometry(g) && g.kind !== "text" && handle) {
        const origin = { ...g.origin };
        const size = { ...g.size };
        apply8Handle(origin, size, handle, c);
        ann.geometry = {
          ...g,
          origin,
          size: {
            width: Math.max(MIN_BOX_DIMENSION, size.width),
            height: Math.max(MIN_BOX_DIMENSION, size.height),
          },
        };
      }
    },
    endTransform() {
      dropHistoryIfUnchanged();
      inner.transform = null;
    },
    cancelTransform() {
      const t = inner.transform;
      if (!t) return;
      inner.history.past.pop();
      restoreSnapshot(t.snapshot);
      inner.transform = null;
    },

    beginTranslateSelection(cursor: PhysicalPoint) {
      if (inner.transform) return;
      if (inner.selection.size === 0) return;
      const map = new Map<number, AnnotationGeometry>();
      for (const id of inner.selection) {
        const ann = findById(id);
        if (ann) {
          map.set(id, $state.snapshot(ann.geometry) as AnnotationGeometry);
        }
      }
      if (map.size === 0) return;
      pushHistory();
      inner.transform = {
        kind: "translate",
        snapshot: snapshotOf(inner),
        ids: Array.from(map.keys()),
        startCursor: clampPoint(cursor),
        initialGeometry: null,
        initialGeometryMap: map,
      };
    },
    updateTranslateSelection(cursor: PhysicalPoint) {
      const t = inner.transform;
      if (!t || t.kind !== "translate" || !t.initialGeometryMap) return;
      const c = clampPoint(cursor);
      const dx = c.x - t.startCursor.x;
      const dy = c.y - t.startCursor.y;
      for (const id of t.ids) {
        const ann = findById(id);
        if (!ann) continue;
        const g = t.initialGeometryMap.get(id);
        if (!g) continue;
        ann.geometry = translateGeometry(g, dx, dy);
      }
    },
    endTranslateSelection() {
      dropHistoryIfUnchanged();
      inner.transform = null;
    },

    applyColorToSelection(color: AnnotationColor) {
      const anns = selectedAnnotations();
      if (anns.length === 0) {
        inner.color = color;
        return;
      }
      if (anns.every((ann) => ann.color === color)) return;
      pushHistory();
      for (const ann of anns) {
        ann.color = color;
      }
    },
    applyStrokeToSelection(stroke: AnnotationStroke) {
      const anns = selectedAnnotations();
      if (anns.length === 0) {
        inner.stroke = stroke;
        return;
      }
      if (anns.every((ann) => ann.stroke === stroke)) return;
      pushHistory();
      for (const ann of anns) {
        ann.stroke = stroke;
        if (ann.geometry.kind === "numbered_badge") {
          ann.geometry = { ...ann.geometry, radius: BADGE_RADIUS_BY_STROKE[stroke] };
        }
      }
    },

    nudgeSelection(dx: number, dy: number) {
      const anns = selectedAnnotations();
      if (anns.length === 0) return;
      pushHistory();
      for (const ann of anns) {
        ann.geometry = translateGeometry(
          $state.snapshot(ann.geometry) as AnnotationGeometry,
          dx,
          dy,
        );
      }
    },

    duplicateSelection() {
      const anns = selectedAnnotations();
      if (anns.length === 0) return;
      pushHistory();
      const copies: Annotation[] = [];
      for (const ann of anns) {
        const copy: Annotation = {
          id: nextId(),
          geometry: translateGeometry($state.snapshot(ann.geometry) as AnnotationGeometry, 16, 16),
          color: ann.color,
          stroke: ann.stroke,
          zOrder: inner.annotations.length + copies.length + 1,
        };
        if (ann.number !== undefined) {
          copy.number = inner.badgeCounter;
          inner.badgeCounter += 1;
        }
        copies.push(copy);
      }
      inner.annotations.push(...copies);
      inner.selection.clear();
      for (const copy of copies) inner.selection.add(copy.id);
    },

    deleteSelection() {
      if (inner.selection.size === 0) return;
      pushHistory();
      const ids = inner.selection;
      inner.annotations = inner.annotations.filter((a) => !ids.has(a.id));
      inner.selection.clear();
    },
    raiseSelection() {
      const anns = selectedAnnotations();
      if (anns.length === 0) return;
      pushHistory();
      for (const ann of anns) {
        ann.zOrder += 1;
      }
    },
    lowerSelection() {
      const anns = selectedAnnotations();
      if (anns.length === 0) return;
      pushHistory();
      for (const ann of anns) {
        ann.zOrder -= 1;
      }
    },
    bringToFrontSelection() {
      const anns = selectedAnnotations();
      if (anns.length === 0) return;
      pushHistory();
      const maxZ = inner.annotations.reduce((m, a) => Math.max(m, a.zOrder), 0);
      let cursor = maxZ + 1;
      for (const ann of anns) {
        ann.zOrder = cursor;
        cursor += 1;
      }
    },
    sendToBackSelection() {
      const anns = selectedAnnotations();
      if (anns.length === 0) return;
      pushHistory();
      const minZ = inner.annotations.reduce((m, a) => Math.min(m, a.zOrder), 0);
      let cursor = minZ - 1;
      for (const ann of anns) {
        ann.zOrder = cursor;
        cursor -= 1;
      }
    },

    undo(): boolean {
      const past = inner.history.past;
      if (past.length === 0) return false;
      const previous = past.pop()!;
      inner.history.future.push(snapshotOf(inner));
      restoreSnapshot(previous);
      inner.draft = null;
      return true;
    },

    redo(): boolean {
      const future = inner.history.future;
      if (future.length === 0) return false;
      const next = future.pop()!;
      inner.history.past.push(snapshotOf(inner));
      restoreSnapshot(next);
      inner.draft = null;
      inner.draftAnchor = null;
      return true;
    },

    reset(): void {
      inner.transform = null;
      Object.assign(inner, defaultState());
    },

    /** Restore a crop-local revision without sharing mutable objects with IPC. */
    loadScene(scene: RevisionMetadata): void {
      Object.assign(inner, defaultState());
      inner.annotations = structuredClone($state.snapshot(scene.annotations));
      inner.tool = scene.activeTool;
      inner.color = scene.activeColor;
      inner.stroke = scene.activeStroke;
      inner.badgeCounter = scene.badgeCounter;
      inner.nextId = Math.max(0, ...inner.annotations.map((a) => a.id)) + 1;
    },

    clearForRecrop(): void {
      inner.annotations = [];
      inner.draft = null;
      inner.draftAnchor = null;
      inner.selection.clear();
      inner.history = { past: [], future: [] };
      inner.transform = null;
      inner.badgeCounter = 1;
    },
  };
}

export const annotationStore = createAnnotationStore();

/**
 * Parse a clamped 8-handle drag into a new origin + size. The
 * caller supplies the initial rect and the resolved handle + cursor
 * position; the function computes the new origin/size without
 * mutating the inputs. Used by `updateTransform` for both
 * rectangles and blur regions (the geometry is structurally
 * identical: an axis-aligned box with a fixed top-left origin).
 */
function apply8Handle(
  origin: PhysicalPoint,
  size: PhysicalSize,
  handle: TransformHandle,
  cursor: PhysicalPoint,
): void {
  const { x: x0, y: y0, width: w0, height: h0 } = { x: origin.x, y: origin.y, ...size };
  const x1 = x0 + w0;
  const y1 = y0 + h0;
  switch (handle) {
    case "nw":
      origin.x = Math.min(cursor.x, x1 - MIN_BOX_DIMENSION);
      origin.y = Math.min(cursor.y, y1 - MIN_BOX_DIMENSION);
      size.width = Math.max(MIN_BOX_DIMENSION, x1 - origin.x);
      size.height = Math.max(MIN_BOX_DIMENSION, y1 - origin.y);
      return;
    case "n":
      origin.y = Math.min(cursor.y, y1 - MIN_BOX_DIMENSION);
      size.height = Math.max(MIN_BOX_DIMENSION, y1 - origin.y);
      return;
    case "ne":
      origin.y = Math.min(cursor.y, y1 - MIN_BOX_DIMENSION);
      size.width = Math.max(MIN_BOX_DIMENSION, cursor.x - x0);
      size.height = Math.max(MIN_BOX_DIMENSION, y1 - origin.y);
      return;
    case "e":
      size.width = Math.max(MIN_BOX_DIMENSION, cursor.x - x0);
      return;
    case "se":
      size.width = Math.max(MIN_BOX_DIMENSION, cursor.x - x0);
      size.height = Math.max(MIN_BOX_DIMENSION, cursor.y - y0);
      return;
    case "s":
      size.height = Math.max(MIN_BOX_DIMENSION, cursor.y - y0);
      return;
    case "sw":
      origin.x = Math.min(cursor.x, x1 - MIN_BOX_DIMENSION);
      size.width = Math.max(MIN_BOX_DIMENSION, x1 - origin.x);
      size.height = Math.max(MIN_BOX_DIMENSION, cursor.y - y0);
      return;
    case "w":
      origin.x = Math.min(cursor.x, x1 - MIN_BOX_DIMENSION);
      size.width = Math.max(MIN_BOX_DIMENSION, x1 - origin.x);
      return;
    default:
      return;
  }
}
