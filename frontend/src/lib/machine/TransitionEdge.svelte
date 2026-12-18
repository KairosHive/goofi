<!-- A transition on the machine canvas: a line from box to box, or a loop off the side when it
     re-enters its own state, with chevrons along it for the way it goes — one stroke, so hover and
     selection reach the whole of it, and the hover is the one its form shares. Two between one pair
     of boxes run side by side. A click on the
     line or on its label selects it; the label, its share or turn, sits halfway along and shows
     only while the transition or one of its boxes is selected. -->
<script lang="ts">
	import { BaseEdge, EdgeLabel, useStore, type EdgeProps } from '@xyflow/svelte';
	import { course, marked } from './geometry';
	import { machineHover } from './hover.svelte';
	import { cardBox } from './layout';

	let { id, source, target, selected, data }: EdgeProps = $props();
	const d = $derived(data as { machine: string; summary: string; offset: number; labelled: boolean; preview?: boolean; onPick: (e: MouseEvent) => void });
	const hover = machineHover();
	const lit = $derived(hover.litTransition(d.machine, id));

	const store = useStore();
	const geometry = $derived.by(() => {
		const a = cardBox(store.nodes, source);
		const b = cardBox(store.nodes, target);
		if (!a || !b) return null;
		const c = course(a, b, d.offset);
		return { d: marked(c), label: c.at(0.5) };
	});
</script>

{#if geometry}
	{#if d.preview}
		<BaseEdge {id} path={geometry.d} class="transition preview" interactionWidth={0} />
	{:else}
		<BaseEdge {id} path={geometry.d} class={lit ? 'transition lit' : 'transition'} interactionWidth={24} />
	{/if}
	{#if d.labelled}
		<EdgeLabel x={geometry.label.x} y={geometry.label.y} transparent>
			<button
				type="button"
				class="label nodrag nopan"
				class:picked={selected}
				class:lit
				data-testid={`transition-${id}`}
				title="Select the transition"
				onpointerenter={() => hover.overTransition(d.machine, id)}
				onpointerleave={() => hover.clear()}
				onclick={(e) => {
					// Stopped here: the label sits in the pane, and Flow would read the click as the pane's.
					e.stopPropagation();
					d.onPick(e);
				}}>{d.summary}</button
			>
		</EdgeLabel>
	{/if}
{/if}

<style>
	/* The stroke, with its hover and selection ink: Flow's own sheet, loaded after app.css, would
	   otherwise keep the selected line grey. */
	:global(.svelte-flow__edge-path.transition) {
		stroke-width: 2;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	/* A transition a chain in flight will add: not there yet, and nothing to press. */
	:global(.svelte-flow__edge-path.transition.preview) {
		stroke: var(--accent);
		stroke-dasharray: 6 6;
		pointer-events: none;
	}
	:global(.svelte-flow__edge-path.transition.lit) {
		stroke: var(--accent-muted);
	}
	:global(.svelte-flow__edge.selected .svelte-flow__edge-path.transition) {
		stroke: var(--accent);
	}
	.label {
		min-height: var(--hit);
		padding: var(--space-1) var(--space-3);
		background: var(--surface-2);
		border: 1px solid var(--border);
		border-radius: 999px;
		color: var(--text);
		font-family: var(--font-mono);
		font-size: var(--fs-body);
		white-space: nowrap;
		cursor: pointer;
		pointer-events: all;
	}
	.label.lit,
	.label.picked {
		border-color: var(--accent);
	}
</style>
