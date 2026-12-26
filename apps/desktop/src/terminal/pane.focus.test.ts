/**
 * @vitest-environment happy-dom
 *
 * What a pane does on its own when its session comes and goes: it may not take
 * the keyboard, another device or a paste the user did not mean it to have.
 */

import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";

const h = vi.hoisted(() => ({
  port: null as unknown,
  accept: (_ok: boolean): void => {},
}));

vi.mock("./connection/sessionsPort", () => ({
  get ipcSessionsPort() {
    return h.port;
  },
}));

vi.mock("../ipc", () => ({
  logToBackend: vi.fn(),
  warnThrottled: vi.fn(),
  listDevices: vi.fn(async () => [
    { id: "dev-1", name: "A", kind: "ssh", host: "h", port: 22, username: "u", autoReconnect: true },
  ]),
  onRecordingFailed: vi.fn(async () => () => {}),
}));

vi.mock("../ui/confirm", () => ({
  confirm: () => new Promise<boolean>((resolve) => (h.accept = resolve)),
}));

import { TerminalPane, type TerminalPaneOptions } from "./pane";
import { Grid } from "../grid";
import { FakeSessions } from "./connection/fakeSessionsPort.testing";
import { DeviceCatalog } from "../devices/deviceCatalog";
import { ipcDevicesPort } from "../devices/devicesPort";

/** `FakeSessions` keeps one status listener; a grid has one per pane. */
class SharedSessions extends FakeSessions {
  private readonly handlers: Array<Parameters<FakeSessions["onSessionStatus"]>[0]> = [];

  override async onSessionStatus(handler: Parameters<FakeSessions["onSessionStatus"]>[0]): Promise<() => void> {
    this.handlers.push(handler);
    return () => {};
  }

  override status(...[sessionId, status]: Parameters<FakeSessions["status"]>): void {
    for (const handler of this.handlers) handler({ sessionId, status });
  }
}

let backend: SharedSessions;
let catalog: DeviceCatalog;

beforeEach(async () => {
  vi.useFakeTimers();
  document.body.innerHTML = '<input id="elsewhere" /><div id="root"></div>';
  backend = new SharedSessions();
  h.port = backend;
  catalog = new DeviceCatalog(ipcDevicesPort);
  await catalog.refresh();
});

afterEach(() => vi.useRealTimers());

const root = (): HTMLElement => document.querySelector<HTMLElement>("#root")!;
const find = <E extends HTMLElement>(selector: string): E => root().querySelector<E>(selector)!;
const settle = async (): Promise<unknown> => vi.advanceTimersByTimeAsync(0);
const focusElsewhere = (): void => document.querySelector<HTMLElement>("#elsewhere")!.focus();
const blurAll = (): void => (document.activeElement as HTMLElement).blur();

function hasTerminalFocus(within: Element = root()): boolean {
  return within.querySelector(".pane-terminal")!.contains(document.activeElement);
}

/** The pending connect returns and the backend reports it connected. */
async function accept(index = backend.connects.length - 1): Promise<void> {
  const pending = backend.connects[index]!;
  pending.resolve();
  await settle();
  backend.status(pending.sessionId, "connected");
  await settle();
}

async function makePane(options: Partial<TerminalPaneOptions> = {}): Promise<TerminalPane> {
  const pane = new TerminalPane(root(), { catalog, ...options });
  await pane.init();
  pane.assignDevice("dev-1");
  return pane;
}

async function connectedPane(options: Partial<TerminalPaneOptions> = {}): Promise<TerminalPane> {
  const pane = await makePane(options);
  find(".pane-connect").focus();
  find(".pane-connect").click();
  await accept();
  return pane;
}

/** The session drops and the automatic reconnect's attempt starts. */
async function dropAndRetry(sessionId = "s1"): Promise<void> {
  backend.status(sessionId, "disconnected");
  await vi.advanceTimersByTimeAsync(2000);
}

describe("focus when a pane becomes connected", () => {
  it("a manual connect ends in the terminal, with the size synced", async () => {
    await connectedPane({ isFocusedPane: () => false });

    expect(hasTerminalFocus()).toBe(true);
    expect(backend.resized.at(-1)?.[0]).toBe("s1");
  });

  it("an input elsewhere keeps focus through an automatic reconnect", async () => {
    await connectedPane();
    focusElsewhere();

    await dropAndRetry();
    await accept();

    expect(document.activeElement?.id).toBe("elsewhere");
    expect(backend.resized.at(-1)?.[0]).toBe("s2");
  });

  it("an open dialog keeps focus, even from the focused pane", async () => {
    await connectedPane();
    document.body.insertAdjacentHTML("beforeend", '<div class="dialog"></div>');
    blurAll();

    await dropAndRetry();
    await accept();

    expect(document.activeElement).toBe(document.body);
    expect(backend.resized.at(-1)?.[0]).toBe("s2");
  });

  it("focus inside the pane goes to its terminal", async () => {
    await connectedPane({ isFocusedPane: () => false });
    await dropAndRetry();
    find(".overlay-cancel").focus();

    await accept();

    expect(hasTerminalFocus()).toBe(true);
  });

  it("with nothing focused, only the grid's focused pane takes it", async () => {
    const grid = new Grid(root(), { catalog });
    await grid.init();
    const sizes = { rows: 1, cols: 2, rowSizes: [1], colSizes: [1, 1] };
    void grid.applySnapshot({ grid: sizes, panes: ["dev-1", "dev-1"] });
    await settle();
    const [first, second] = [...root().querySelectorAll(".grid-cell")];

    await accept(1);
    expect(document.activeElement).toBe(document.body);
    await accept(0);

    expect(hasTerminalFocus(first)).toBe(true);
    expect(hasTerminalFocus(second)).toBe(false);
    expect(backend.resized.map(([sessionId]) => sessionId).sort()).toEqual(["s1", "s2"]);
    grid.dispose();
  });
});

describe("device dropdown during a reconnect", () => {
  it("stays disabled through the wait, and the retry connects the same device", async () => {
    await connectedPane();
    backend.status("s1", "disconnected");

    expect(find<HTMLSelectElement>(".pane-device-select").disabled).toBe(true);
    await vi.advanceTimersByTimeAsync(2000);
    expect(backend.last().deviceId).toBe("dev-1");
  });
});

describe("a multi-line paste across a reconnect", () => {
  it("is not run in the new session", async () => {
    const pane = await connectedPane();
    const data = new DataTransfer();
    data.setData("text/plain", "rm a\nrm b\n");
    find(".pane-terminal").dispatchEvent(new ClipboardEvent("paste", { cancelable: true, clipboardData: data }));
    await dropAndRetry();
    await accept();

    h.accept(true);
    await settle();

    expect(backend.written.filter(([, sent]) => sent.includes("rm a"))).toEqual([]);
    pane.dispose();
  });
});
