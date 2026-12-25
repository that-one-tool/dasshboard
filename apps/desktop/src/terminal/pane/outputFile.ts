/** "Save output": writes a pane's text to a file the user picks. */

import { saveTextFile } from "../../ipc";
import { t } from "../../i18n";
import { getErrorMessage } from "../../ui/errorMessage";
import { pickTextSavePath } from "../../ui/fileDialog";
import { showToast } from "../../ui/toast";
import { outputFileName } from "../scrollbackText";

export interface OutputFileRequest {
  text: string;
  deviceName: string;
  onError?: (message: string) => void;
}

/** Writes `text` to a file the user picks; a cancelled dialog does nothing. */
export async function saveOutputFile(request: OutputFileRequest): Promise<void> {
  const path = await pickTextSavePath(outputFileName(request.deviceName, new Date()));
  if (path) await writeOutputFile(path, request);
}

async function writeOutputFile(path: string, { text, onError }: OutputFileRequest): Promise<void> {
  try {
    await saveTextFile(path, text);
    showToast(t("pane.saveOutput.saved", { path }), "success");
  } catch (err) {
    onError?.(getErrorMessage(err));
  }
}
