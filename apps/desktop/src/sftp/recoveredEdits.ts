/**
 * Says, on the launch after a quit, where the edits that never reached their
 * server are kept. Remote paths come from servers, so each is flattened to one
 * line: a name can't fake another entry.
 */

import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { dismissRecoveredEdits, recoveredEdits, type AppError, type RecoveredEdits } from "../ipc";
import { t, tp } from "../i18n";
import { confirm } from "../ui/confirm";
import { getErrorMessage } from "../ui/errorMessage";

const MAX_LISTED_FILES = 8;

export async function showRecoveredEdits(options: { onError: (error: AppError) => void }): Promise<void> {
  try {
    await tellRecoveredEdits();
  } catch (error) {
    options.onError({ code: "Io", message: getErrorMessage(error) });
  }
}

/** A folder that can't be shown throws before the dismiss, so the next launch
 * says it again. */
async function tellRecoveredEdits(): Promise<void> {
  const recovered = await recoveredEdits();
  if (!recovered) return;
  if (await askToShowFolder(recovered)) await revealItemInDir(recovered.folder);
  await dismissRecoveredEdits();
}

function askToShowFolder(recovered: RecoveredEdits): Promise<boolean> {
  return confirm(recoveredMessage(recovered), {
    title: t("sftp.recovered.title"),
    confirmLabel: t("sftp.recovered.show"),
    cancelLabel: t("common.close"),
    keepLineBreaks: true,
  });
}

function recoveredMessage({ folder, files }: RecoveredEdits): string {
  const lines = files.slice(0, MAX_LISTED_FILES).map((file) => `• ${flattenToLine(file.remotePath)}`);
  const unlisted = files.length - MAX_LISTED_FILES;
  if (unlisted > 0) lines.push(tp("sftp.recovered.more", unlisted));
  return [t("sftp.recovered.lead", { folder }), ...lines].join("\n");
}

function flattenToLine(remotePath: string): string {
  return remotePath.replace(/\s+/g, " ").replace(/\p{Cc}/gu, "");
}
