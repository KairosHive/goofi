<script lang="ts">
	// A panel that is the host's machine — its agents, its log, its recordings — mounted on the
	// host's door alone. A guest sees that it is there, and nothing of it.
	import type { Component } from 'svelte';
	import type { PanelProps } from 'panelty';
	import { door } from '$lib/stores/door.svelte';

	let { inner, what, panelId, state, setState }: PanelProps & { inner: Component<PanelProps>; what: string } = $props();
	const Inner = $derived(inner);
</script>

{#if door.guest}
	<div class="host-only" data-testid="host-only-panel">The host's {what} stays on the host's machine.</div>
{:else}
	<Inner {panelId} {state} {setState} />
{/if}

<style>
	.host-only {
		display: grid;
		place-items: center;
		height: 100%;
		padding: var(--space-5);
		color: var(--text-muted);
		font-size: var(--fs-small);
		text-align: center;
	}
</style>
