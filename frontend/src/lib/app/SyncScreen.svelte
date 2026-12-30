<!-- SyncScreen — what the page shows until its replica holds the manager's document: the progress
     a patch load shows, so a reload never draws a patch that is not the manager's. -->
<script lang="ts">
	import { graph } from '#lib/stores/graph.svelte.ts';
	import { consoleStore } from '#lib/stores/console.svelte.ts';
	import { Bar, Dialog, Progress } from '#lib/ui/index.ts';

	const g = graph();
	const cs = consoleStore();
	const since = cs.mark();
	const rows = $derived.by(() => {
		void cs.version;
		return cs.since(since);
	});
	const title = $derived(g.connected ? 'Loading patch…' : 'Connecting…');
</script>

<!-- Nothing dismisses it and nothing in it takes input, so the focus it holds draws no ring: it
     closes when the document lands. -->
<Dialog
	open
	onClose={() => {}}
	style="--dialog-pad: 0; --dialog-bg: var(--surface-1); --dialog-max-width: min(1100px, 94vw); width: 100%; outline: none"
	aria-label={title}
	data-testid="sync-screen"
>
	<div class="frame">
		<Bar style="--bar-pad-y: var(--space-2)">
			{#snippet start()}
				<span class="title">{title}</span>
			{/snippet}
		</Bar>
		<div class="body">
			<Progress {rows} />
		</div>
	</div>
</Dialog>

<style>
	.frame {
		display: flex;
		flex-direction: column;
		min-width: 0;
		font-size: var(--fs-small);
	}
	.title {
		font-weight: 600;
	}
	.body {
		display: flex;
		min-height: 0;
		height: min(42rem, 70dvh);
	}
</style>
