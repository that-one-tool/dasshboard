/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("../ipc", () => ({ exportProfiles: vi.fn(), importProfiles: vi.fn() }));
vi.mock("../ui/fileDialog", () => ({ pickJsonSavePath: vi.fn(), pickJsonOpenPath: vi.fn() }));

import { exportProfiles, importProfiles } from "../ipc";
import { pickJsonSavePath, pickJsonOpenPath } from "../ui/fileDialog";
import { exportAllProfiles, importAllProfiles } from "./profileFiles";

const events: string[] = [];
const feedback = {
  onError: (message: string) => void events.push(`error: ${message}`),
  onSuccess: (message: string) => void events.push(`success: ${message}`),
};
const reload = async (): Promise<void> => void events.push("reload");

beforeEach(() => {
  events.length = 0;
  vi.resetAllMocks();
});

describe("exportAllProfiles", () => {
  it("does nothing when the picker is cancelled", async () => {
    vi.mocked(pickJsonSavePath).mockResolvedValue(null);
    await exportAllProfiles(feedback);
    expect(exportProfiles).not.toHaveBeenCalled();
    expect(events).toEqual([]);
  });

  it("reports how many profiles went to the chosen file", async () => {
    vi.mocked(pickJsonSavePath).mockResolvedValue("/tmp/out.json");
    vi.mocked(exportProfiles).mockResolvedValue(2);
    await exportAllProfiles(feedback);
    expect(exportProfiles).toHaveBeenCalledWith("/tmp/out.json");
    expect(events).toEqual([expect.stringMatching(/^success: .*2/)]);
  });

  it("reports a failure", async () => {
    vi.mocked(pickJsonSavePath).mockResolvedValue("/tmp/out.json");
    vi.mocked(exportProfiles).mockRejectedValue({ code: "Io", message: "disk full" });
    await exportAllProfiles(feedback);
    expect(events).toEqual(["error: disk full"]);
  });
});

describe("importAllProfiles", () => {
  it("does nothing when the picker is cancelled", async () => {
    vi.mocked(pickJsonOpenPath).mockResolvedValue(null);
    await importAllProfiles(feedback, reload);
    expect(importProfiles).not.toHaveBeenCalled();
    expect(events).toEqual([]);
  });

  it("reports success before it reloads", async () => {
    vi.mocked(pickJsonOpenPath).mockResolvedValue("/tmp/in.json");
    vi.mocked(importProfiles).mockResolvedValue(3);
    await importAllProfiles(feedback, reload);
    expect(events).toEqual([expect.stringMatching(/^success: .*3/), "reload"]);
  });

  it("reports a failure and reloads nothing", async () => {
    vi.mocked(pickJsonOpenPath).mockResolvedValue("/tmp/in.json");
    vi.mocked(importProfiles).mockRejectedValue({ code: "Io", message: "bad file" });
    await importAllProfiles(feedback, reload);
    expect(events).toEqual(["error: bad file"]);
  });
});
