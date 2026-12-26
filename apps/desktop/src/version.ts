/**
 * Pure formatting logic for the version banner.
 *
 * Kept separate from `main.ts`'s DOM/IPC wiring so it's unit-testable
 * without a Tauri runtime or a document.
 */
export function formatPingMessage(version: string): string {
	const trimmed = version.trim();

	if (trimmed.length === 0) {
		return "Backend did not report a version";
	}

	return `v${trimmed}`;
}
