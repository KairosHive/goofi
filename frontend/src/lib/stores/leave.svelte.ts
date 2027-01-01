/** The one question before an act that replaces the open patch: a load, an upload, a recovery.
 * It is asked only when the open patch holds unsaved work, and one asker waits at a time. */
import { lazy } from '#lib/lazy.ts';
import { graph } from '#lib/stores/graph.svelte.ts';

export class LeaveStore {
	private g = graph();
	private resolve: ((go: boolean) => void) | null = null;
	asking = $state(false);

	/** True when the open patch may be replaced: it has no unsaved work, or the user said so. */
	confirm(): Promise<boolean> {
		if (!this.g.unsavedChanges) return Promise.resolve(true);
		this.settle(false);
		return new Promise((resolve) => {
			this.resolve = resolve;
			this.asking = true;
		});
	}

	/** Answer the open question, if any. */
	settle(go: boolean): void {
		const resolve = this.resolve;
		this.resolve = null;
		this.asking = false;
		resolve?.(go);
	}
}

export const leave = lazy(() => new LeaveStore());
