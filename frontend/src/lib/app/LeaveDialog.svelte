<!-- LeaveDialog — asked before another patch replaces one with unsaved work: save it first,
     discard it, or stay. A patch with no file yet has no Save answer: it needs a name, and the
     save dialog gives one. -->
<script lang="ts">
	import { graph } from '#lib/stores/graph.svelte.ts';
	import { leave } from '#lib/stores/leave.svelte.ts';
	import { notify } from '#lib/stores/notify.svelte.ts';
	import { patchName } from '#lib/api/patchFile.ts';
	import { Button, ConfirmDialog } from '#lib/ui/index.ts';

	const g = graph();
	const l = leave();
	let saving = $state(false);

	async function saveFirst(): Promise<void> {
		const path = g.savePath;
		if (!path) return;
		saving = true;
		try {
			await g.save(path);
			l.settle(true);
		} catch (e) {
			notify().failure('Save', e);
			l.settle(false);
		} finally {
			saving = false;
		}
	}
</script>

<ConfirmDialog
	open={l.asking}
	question="Discard unsaved changes?"
	detail={g.savePath
		? `${patchName(g.savePath)} has changes that are not saved. Another patch replaces it, and undo cannot bring them back.`
		: 'This patch is not saved. Another patch replaces it, and undo cannot bring it back. Cancel and save it to keep it.'}
	onClose={() => l.settle(false)}
	data-testid="leave-dialog"
>
	{#if g.savePath}
		<Button variant="primary" disabled={saving} data-testid="leave-save" onclick={saveFirst}>Save and open</Button>
	{/if}
	<Button variant="danger" disabled={saving} data-testid="leave-discard" onclick={() => l.settle(true)}>Discard and open</Button>
	<Button variant="ghost" disabled={saving} onclick={() => l.settle(false)}>Cancel</Button>
</ConfirmDialog>
