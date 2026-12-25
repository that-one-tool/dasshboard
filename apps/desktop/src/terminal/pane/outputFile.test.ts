/**
 * @vitest-environment happy-dom
 */

import { describe, it, expect, vi, beforeEach } from "vitest";

vi.mock("../../ipc", () => ({ saveTextFile: vi.fn(async () => {}) }));

const pickTextSavePathMock = vi.hoisted(() => vi.fn(async (): Promise<string | null> => "/home/me/out.txt"));
vi.mock("../../ui/fileDialog", () => ({ pickTextSavePath: pickTextSavePathMock }));

const showToastMock = vi.hoisted(() => vi.fn());
vi.mock("../../ui/toast", () => ({ showToast: showToastMock }));

import { saveTextFile } from "../../ipc";
import { t } from "../../i18n";
import { saveOutputFile } from "./outputFile";

describe("saveOutputFile", () => {
  const onError = vi.fn<(message: string) => void>();
  const save = (): Promise<void> => saveOutputFile({ text: "hello\n", deviceName: "NAS", onError });

  beforeEach(() => {
    vi.clearAllMocks();
    pickTextSavePathMock.mockResolvedValue("/home/me/out.txt");
  });

  it("writes the text to the picked file and says so", async () => {
    await save();
    expect(pickTextSavePathMock).toHaveBeenCalledWith(expect.stringMatching(/^NAS-.*\.txt$/));
    expect(saveTextFile).toHaveBeenCalledWith("/home/me/out.txt", "hello\n");
    expect(showToastMock).toHaveBeenCalledWith(t("pane.saveOutput.saved", { path: "/home/me/out.txt" }), "success");
  });

  it("writes nothing when the dialog is cancelled", async () => {
    pickTextSavePathMock.mockResolvedValue(null);
    await save();
    expect(saveTextFile).not.toHaveBeenCalled();
    expect(showToastMock).not.toHaveBeenCalled();
  });

  it("reports a write that failed", async () => {
    vi.mocked(saveTextFile).mockRejectedValueOnce(new Error("disk full"));
    await save();
    expect(onError).toHaveBeenCalledWith("disk full");
    expect(showToastMock).not.toHaveBeenCalled();
  });
});
