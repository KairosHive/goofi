<!-- RefreshSelect — a dropdown over options that are found, not declared: devices, streams, ports.
     To open it asks for a scan, so its list is the one there is now; the face wears the scan. -->
<script lang="ts">
	import type { HTMLButtonAttributes } from 'svelte/elements';
	import { Icon } from 'panelty';
	import QuickPick from './QuickPick.svelte';
	import { claimFieldControlId } from './field';

	let {
		value,
		onChange,
		options,
		labels,
		onRefresh,
		refreshing = false,
		class: klass = '',
		'aria-label': name,
		...rest
	}: Omit<HTMLButtonAttributes, 'value' | 'type' | 'onclick' | 'onkeydown'> & {
		value: string;
		onChange: (v: string) => void;
		/** The options found by the last scan. */
		options: string[];
		/** Display text per option; the committed value stays the raw option key. */
		labels?: Record<string, string>;
		/** Ask for a scan: `options` change when it lands. */
		onRefresh: () => void;
		/** A scan is in flight. */
		refreshing?: boolean;
	} = $props();

	const ownId = $props.id();
	const fieldId = claimFieldControlId(ownId);
	let face = $state<HTMLButtonElement | null>(null);
	let open = $state(false);
	const text = (option: string): string => labels?.[option] ?? option;
	// A value the scan no longer finds stays in the list; the truthy guard keeps a blank one out.
	const items = $derived((!value || options.includes(value) ? options : [value, ...options]).map((id) => ({ id, label: text(id) })));

	function show(): void {
		open = true;
		onRefresh();
	}
	function close(): void {
		open = false;
		face?.focus();
	}
	function pick(option: string): void {
		close();
		if (option !== value) onChange(option);
	}
</script>

<button
	{...rest}
	bind:this={face}
	id={fieldId}
	type="button"
	class={`ui-refresh-select ${klass}`.trim()}
	aria-label={name}
	aria-haspopup="listbox"
	aria-expanded={open}
	aria-busy={refreshing}
	onclick={show}
	onkeydown={(e) => {
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
		e.preventDefault();
		show();
	}}
>
	<span class="value">{text(value)}</span>
	{#if refreshing}
		<span class="spinner" aria-hidden="true"></span>
	{:else}
		<Icon name="chevron-down" />
	{/if}
</button>

{#if open && face}
	<QuickPick
		at={face}
		options={items}
		selected={value}
		label={name ?? 'Options'}
		onPick={pick}
		onClose={close}
		style={`--popover-min-width: ${face.offsetWidth}px; --quickpick-max-height: min(18rem, 60dvh)`}
	>
		{#snippet foot()}
			<div class="foot">
				{#if items.length === 0 && !refreshing}
					<span class="none">Nothing found</span>
				{/if}
				<!-- The press keeps the focus in the list, so the arrow keys go on after a scan. -->
				<button
					type="button"
					class="scan"
					aria-busy={refreshing}
					onmousedown={(e) => e.preventDefault()}
					onclick={() => {
						if (!refreshing) onRefresh();
					}}
				>
					{#if refreshing}
						<span class="spinner" aria-hidden="true"></span> Scanning…
					{:else}
						<Icon name="refresh-cw" /> Scan again
					{/if}
				</button>
			</div>
		{/snippet}
	</QuickPick>
{/if}

<style>
	/* The box a native <select> wears in `app.css`, to the pixel: the two share a form. */
	.ui-refresh-select {
		flex: 1 1 auto;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: var(--space-3);
		padding: var(--space-2) var(--space-4);
		line-height: normal;
		background: var(--surface-1);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		color: var(--text);
		text-align: left;
		transition: border-color var(--dur-fast) var(--ease);
	}
	.ui-refresh-select[aria-expanded='true'] {
		border-color: var(--border-strong);
	}
	@media (hover: hover) {
		.ui-refresh-select:hover:not(:disabled) {
			border-color: var(--border-strong);
		}
	}
	.ui-refresh-select:disabled {
		opacity: var(--disabled-opacity);
		cursor: not-allowed;
	}
	/* A <select> on a touch screen is 16px by the iOS rule in `app.css`; the face keeps step. */
	@media (hover: none) and (pointer: coarse) {
		.ui-refresh-select {
			font-size: 16px;
		}
	}
	/* Inset as a <select> insets its value; the space holds the line of a blank one. */
	.value {
		flex: 1 1 auto;
		min-width: 0;
		padding: 1px 0 1px var(--space-2);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: pre;
	}
	.value:empty::before {
		content: ' ';
	}
	.ui-refresh-select > :global(.ui-icon),
	.ui-refresh-select > .spinner {
		flex: none;
	}
	.foot {
		display: flex;
		flex-direction: column;
		padding: var(--space-2);
		border-top: 1px solid var(--border);
		color: var(--text-muted);
	}
	.none {
		padding: var(--space-3) var(--space-4);
	}
	/* A row of the list it ends, not a Button: full-bleed and left-aligned, as the options are. */
	.scan {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		padding: var(--space-3) var(--space-4);
		background: transparent;
		border: none;
		border-radius: var(--radius-sm);
		color: inherit;
		text-align: left;
	}
	.scan[aria-busy='true'] {
		cursor: default;
	}
	@media (hover: hover) {
		.scan:not([aria-busy='true']):hover {
			background: var(--accent-fill);
			color: var(--text);
		}
	}
	/* A bare ring, not the ⟳ icon: a circle rotates dead-centred where the glyph wobbles. */
	.spinner {
		width: 1em;
		height: 1em;
		border-radius: 50%;
		box-sizing: border-box;
		border: 1.5px solid var(--accent-muted);
		border-top-color: var(--accent);
		animation: ui-refresh-spin 0.8s linear infinite;
	}
	@keyframes ui-refresh-spin {
		to {
			transform: rotate(360deg);
		}
	}
</style>
