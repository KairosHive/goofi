<!-- Progress — an operation in flight: a wave beside what it has said so far, the newest line
     last. A `failure` halts the wave and ends the log. It fills the box it is put in. -->
<script lang="ts">
	import type { HTMLAttributes } from 'svelte/elements';
	import Wave from './Wave.svelte';

	let {
		rows,
		failure = null,
		class: klass = '',
		...rest
	}: HTMLAttributes<HTMLDivElement> & {
		rows: { uid: number; level: string; text: string }[];
		failure?: string | null;
	} = $props();

	let logEl = $state<HTMLElement | null>(null);
	$effect(() => {
		void rows.length;
		void failure;
		if (logEl) logEl.scrollTop = logEl.scrollHeight;
	});
</script>

<div {...rest} class={`ui-progress ${klass}`.trim()} aria-live="polite">
	<!-- Beside the log the wave travels down; above it, in a narrow box, across. -->
	<div class="run">
		<Wave class="wave" halted={failure !== null} />
		<ul class="log" bind:this={logEl}>
			{#each rows as row (row.uid)}
				<li class={row.level}>{row.text}</li>
			{/each}
			{#if failure !== null}
				<li class="error" data-testid="progress-failure">{failure}</li>
			{/if}
		</ul>
	</div>
</div>

<style>
	.ui-progress {
		flex: 1 1 auto;
		display: flex;
		min-width: 0;
		min-height: 0;
		container-type: inline-size;
	}
	.run {
		flex: 1 1 auto;
		display: flex;
		align-items: center;
		gap: var(--space-6);
		padding: var(--space-6);
		min-width: 0;
		min-height: 0;
	}
	.run :global(.wave) {
		--wave-flow: column;
		--wave-dx: 1;
		--wave-dy: 0;
	}
	.log {
		flex: 1 1 auto;
		align-self: stretch;
		min-height: 0;
		min-width: 0;
		margin: 0;
		padding: var(--space-3) var(--space-4);
		list-style: none;
		overflow-y: auto;
		font-family: var(--font-mono);
		color: var(--text-muted);
		background: var(--surface-2);
		border-radius: var(--radius-sm);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	.log li:last-child {
		color: var(--text);
	}
	.log .warning {
		color: var(--warning);
	}
	.log .error {
		color: var(--danger);
	}
	/* A box taller than it is wide stacks the two. */
	@container (max-width: 30rem) {
		.run {
			flex-direction: column;
		}
		.run :global(.wave) {
			--wave-flow: row;
			--wave-dx: 0;
			--wave-dy: 1;
		}
	}
</style>
