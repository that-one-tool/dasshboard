/** Export and import of the saved profiles through user-chosen JSON files. */

import { exportProfiles, importProfiles } from "../ipc";
import { pickJsonSavePath, pickJsonOpenPath } from "../ui/fileDialog";
import { getErrorMessage } from "../ui/errorMessage";
import { tp } from "../i18n";

export interface ProfileFileFeedback {
  onError(message: string): void;
  onSuccess(message: string): void;
}

/**
 * Exports every profile to a user-chosen JSON file (the backend writes it,
 * excluding the per-machine default). A cancelled save dialog is a no-op.
 */
export async function exportAllProfiles(feedback: ProfileFileFeedback): Promise<void> {
  try {
    const path = await pickJsonSavePath("dasshboard-profiles.json");
    if (path === null) return; // user cancelled the picker
    const count = await exportProfiles(path);
    feedback.onSuccess(tp("profiles.exported", count));
  } catch (err) {
    feedback.onError(getErrorMessage(err));
  }
}

/**
 * Imports profiles from a user-chosen JSON file (upsert by id, backend-side),
 * then reloads the list so the new entries appear. Cancel is a no-op.
 */
export async function importAllProfiles(
  feedback: ProfileFileFeedback,
  reload: () => Promise<void>,
): Promise<void> {
  try {
    const path = await pickJsonOpenPath();
    if (path === null) return; // user cancelled the picker
    const count = await importProfiles(path);
    feedback.onSuccess(tp("profiles.imported", count));
    await reload();
  } catch (err) {
    feedback.onError(getErrorMessage(err));
  }
}
