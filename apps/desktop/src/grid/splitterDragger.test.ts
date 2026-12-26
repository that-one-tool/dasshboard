/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { SplitterDragger } from "./splitterDragger";
import { presetToModel, type GridModel } from "../gridModel";
import type { TerminalPane } from "../terminal/pane";

const BODY_CLASS = "grid-dragging-col";

describe("SplitterDragger", () => {
  let log: string[];
  let frames: Map<number, FrameRequestCallback>;
  let model: GridModel;
  let applied: GridModel[];
  let dragger: SplitterDragger;

  beforeEach(() => {
    document.body.className = "";
    log = [];
    applied = [];
    model = presetToModel("1x2");
    stubAnimationFrames();
    dragger = makeDragger([fakePane("a"), fakePane("b")]);
  });

  afterEach(() => {
    dragger.dispose();
    vi.unstubAllGlobals();
  });

  function stubAnimationFrames(): void {
    frames = new Map();
    let lastId = 0;
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => {
      frames.set(++lastId, callback);
      return lastId;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number) => {
      log.push(`cancel ${bodyState()}`);
      frames.delete(id);
    });
  }

  const bodyState = (): string => (document.body.classList.contains(BODY_CLASS) ? "dragging" : "idle");

  function fakePane(name: string): TerminalPane {
    const pane = {
      setResizeThrottled: (on: boolean) => log.push(`throttle ${name} ${on} ${bodyState()}`),
      fit: () => log.push(`fit ${name}`),
      syncSize: () => log.push(`size ${name}`),
    };
    return pane as unknown as TerminalPane;
  }

  function makeDragger(panes: TerminalPane[]): SplitterDragger {
    const container = document.createElement("div");
    container.getBoundingClientRect = () => ({ left: 0, top: 0, width: 100, height: 100 }) as DOMRect;
    return new SplitterDragger({
      container: () => container,
      model: () => model,
      panes: () => panes,
      applyModel: (next) => {
        model = next;
        applied.push(next);
      },
      onEnd: () => log.push("end"),
    });
  }

  const grab = (): void => dragger.start(new MouseEvent("mousedown", { clientX: 50 }), "col", 0);

  const move = (clientX: number): void => {
    window.dispatchEvent(new MouseEvent("mousemove", { clientX }));
  };

  const release = (): void => {
    window.dispatchEvent(new MouseEvent("mouseup"));
  };

  const runFrames = (): void => {
    const due = [...frames.values()];
    frames.clear();
    for (const callback of due) callback(0);
  };

  it("lays out and fits once per frame, at the latest pointer position", () => {
    grab();
    move(55);
    move(60);
    move(70);
    log = [];
    runFrames();
    expect(applied).toHaveLength(1);
    expect(applied[0]!.colSizes[0]).toBeCloseTo(0.7);
    expect(log).toEqual(["fit a", "fit b"]);
  });

  it("ends a drag in order: listeners, frame, body class, throttle, sizes, change", () => {
    grab();
    move(60);
    log = [];
    release();
    expect(log).toEqual([
      "cancel dragging",
      "throttle a false idle",
      "throttle b false idle",
      "size a",
      "size b",
      "end",
    ]);
    move(70);
    release();
    expect(frames.size).toBe(0);
    expect(log).toHaveLength(6);
  });

  it("runs no further layout once disposed with a frame waiting", () => {
    grab();
    move(60);
    dragger.dispose();
    runFrames();
    move(70);
    runFrames();
    expect(applied).toEqual([]);
    expect(bodyState()).toBe("idle");
  });

  it("leaves another grid's body class when disposed without a drag", () => {
    document.body.classList.add(BODY_CLASS);
    dragger.dispose();
    expect(bodyState()).toBe("dragging");
  });
});
