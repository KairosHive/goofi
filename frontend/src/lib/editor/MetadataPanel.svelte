<script lang="ts">
	import type { NodeInstanceInfo } from '#lib/api/control.ts';
	import { bindViewer, dropRate, latestHead } from '#lib/api/frames.ts';
	import type { FrameHead } from '#lib/api/dataProtocol.ts';
	import { metaEntries, formatMetaValue, formatMetaInline } from './metaFormat';
	import MetadataField from './MetadataField.svelte';
	import { nodeStatsRows } from './nodeStats';
	import { Select, EmptyState } from '#lib/ui/index.ts';

	type Props = {
		node: NodeInstanceInfo;
	};
	const { node }: Props = $props();

	const slots = $derived(Object.keys(node.output_slots ?? {}));
	let picked = $state<string | null>(null);
	/** The slot shown: the one picked while the node has it, else the node's first. */
	const internalSlot = $derived(picked !== null && slots.includes(picked) ? picked : (slots[0] ?? null));
	let lastFrame = $state.raw<FrameHead | null>(null);
	/** This panel's identity in the slot's viewer registry; it binds with a null spec, so it
	 *  constrains nothing a real viewer asked for. */
	const token = $props.id();

	// The binding keeps the stream served and asks for no frame here: the interval reads its head.
	$effect(() => {
		const slot = internalSlot;
		if (!slot) return;
		return bindViewer(node.uid, slot, token, null, null);
	});

	// Format once per polled frame, not per render. An array says its shape and dtype in its
	// body, not its meta: shown first, in the node's own terms rather than the viewer hop's.
	const fields = $derived.by(() => {
		const array = lastFrame?.array;
		const own: [string, unknown][] = array ? [['shape', array.shape], ['dtype', array.dtype]] : [];
		return [...own, ...metaEntries(lastFrame?.meta)].map(([key, value]) => ({
			key,
			body: formatMetaValue(value),
			inline: formatMetaInline(value)
		}));
	});

	// Polled, not derived: a rate must keep falling when frames stop, and the panel re-renders at
	// the poll rate rather than the data rate.
	let drops = $state<number | null>(null);
	$effect(() => {
		const uid = node.uid;
		const slot = internalSlot;
		drops = null;
		lastFrame = null;
		if (!slot) return;
		const id = setInterval(() => {
			drops = dropRate(uid, slot);
			lastFrame = latestHead(uid, slot);
		}, 250);
		return () => clearInterval(id);
	});

	const statsRows = $derived(nodeStatsRows(node.stats, drops));
</script>

<section class="panel">
	<header>
		<span>Metadata</span>
		{#if slots.length > 0}
			<Select
				class="slot-select"
				value={internalSlot ?? ''}
				onChange={(v) => (picked = v)}
				options={slots}
				labels={node.slot_labels}
			/>
		{/if}
	</header>

	{#if statsRows.length > 0}
		<dl class="stats" data-testid="node-stats">
			{#each statsRows as row (row.label)}
				<div class="stat">
					<dt>{row.label}</dt>
					<dd>{row.value}</dd>
				</div>
			{/each}
		</dl>
	{/if}

	{#if lastFrame}
		{#if fields.length === 0}
			<EmptyState>
				{#snippet hint()}No metadata{/snippet}
			</EmptyState>
		{:else}
			<div class="meta-tree">
				{#each fields as f (f.key)}
					<MetadataField name={f.key} body={f.body} inline={f.inline} />
				{/each}
			</div>
		{/if}
	{:else}
		<EmptyState>
			{#snippet hint()}Waiting for data…{/snippet}
		</EmptyState>
	{/if}
</section>

<style>
	.panel {
		padding: var(--space-6);
		border-top: 1px solid var(--border);
	}
	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		font-weight: 600;
		margin-bottom: var(--space-5);
	}
	header :global(.slot-select) {
		flex: 0 0 auto;
	}
	.stats {
		margin: 0 0 var(--space-5);
		display: flex;
		flex-wrap: wrap;
		gap: var(--space-1) var(--space-7);
	}
	.stats .stat {
		display: flex;
		gap: var(--space-3);
		align-items: baseline;
		font-family: var(--font-mono);
	}
	.stats dt {
		font-size: var(--fs-micro);
		color: var(--text-dim);
	}
	.stats dd {
		margin: 0;
		font-size: var(--fs-small);
		color: var(--text);
		font-variant-numeric: tabular-nums;
	}
	.meta-tree {
		display: flex;
		flex-direction: column;
		gap: 1px;
	}
</style>
