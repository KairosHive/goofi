<!-- QuickPick — a short list to pick one option from, hung at a point or beneath an element and
     portalled to <body>: the output a dropped node is read by, a dropdown's options. Arrow keys walk
     it, Enter takes the lit row, Escape and a press outside let it go without a pick. -->
<script lang="ts" module>
	export interface PickOption {
		id: string;
		label: string;
		/** A muted note after the label: the option's kind, where it comes from. */
		hint?: string;
	}
</script>

<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import { onMount, tick, untrack } from 'svelte';
	import { Icon } from 'panelty';
	import Popover from './Popover.svelte';
	import { reveal, stepWrapped } from './listNav';

	let {
		at,
		options,
		selected,
		onPick,
		onClose,
		label,
		foot,
		...rest
	}: HTMLAttributes<HTMLDivElement> & {
		/** Where the list hangs: a point in client pixels, or the element it drops from. */
		at: HTMLElement | { x: number; y: number };
		options: PickOption[];
		/** The option held now: it wears the tick, and the list opens lit on it. */
		selected?: string;
		onPick: (id: string) => void;
		onClose: () => void;
		/** What is being picked, for the list's accessible name. */
		label: string;
		/** What the surface shows under its rows. */
		foot?: Snippet;
	} = $props();

	const id = $props.id();
	let listEl = $state<HTMLDivElement | null>(null);
	/** The lit option, by id: the light stays on its row when the options change under it. */
	let lit = $state(untrack(() => selected));
	const active = $derived(Math.max(0, options.findIndex((o) => o.id === lit)));
	const light = (row: number): void => {
		lit = options[row]?.id;
	};

	// After the tick: the surface is hidden until it is placed, and a hidden element takes no focus.
	onMount(() => {
		void tick().then(() => listEl?.focus());
	});

	function onKeydown(e: KeyboardEvent): void {
		const n = options.length;
		if (n === 0) return;
		switch (e.key) {
			case 'ArrowDown':
				light(stepWrapped(active, 1, n));
				break;
			case 'ArrowUp':
				light(stepWrapped(active, -1, n));
				break;
			case 'Home':
				light(0);
				break;
			case 'End':
				light(n - 1);
				break;
			case 'Enter':
			case ' ':
				onPick(options[active].id);
				break;
			default:
				return;
		}
		e.preventDefault();
		e.stopPropagation();
	}
</script>

<Popover {...rest} anchor={at} flip={at instanceof HTMLElement} open onDismiss={onClose} class="ui-quickpick">
	<div
		bind:this={listEl}
		class="list thin-scrollbar"
		role="listbox"
		tabindex="-1"
		aria-label={label}
		aria-activedescendant={`${id}-${active}`}
		onkeydown={onKeydown}
	>
		{#each options as o, i (o.id)}
			<button
				type="button"
				class="row"
				class:active={i === active}
				use:reveal={i === active}
				id={`${id}-${i}`}
				role="option"
				aria-selected={o.id === (selected ?? options[active].id)}
				tabindex="-1"
				onpointermove={() => (lit = o.id)}
				onclick={() => onPick(o.id)}
			>
				<span class="label">{o.label}</span>
				{#if o.hint}<span class="hint">{o.hint}</span>{/if}
				{#if o.id === selected}<span class="tick"><Icon name="check" /></span>{/if}
			</button>
		{/each}
	</div>
	{@render foot?.()}
</Popover>

<style>
	:global(.ui-quickpick) {
		--popover-min-width: 10rem;
		--popover-pad: 0;
	}
	/* 12px for the clamp's two margins, 2px for the border of the surface. */
	.list {
		max-height: var(--quickpick-max-height, calc(100dvh - 14px));
		overflow-y: auto;
		overscroll-behavior: contain;
		display: flex;
		flex-direction: column;
		gap: 1px;
		padding: var(--space-2);
		user-select: none;
		outline: none;
	}
	/* A list row, not a Button: full-bleed, left-aligned, lit by the keyboard as by the pointer. */
	.row {
		font: inherit;
		display: flex;
		align-items: baseline;
		gap: var(--space-3);
		width: 100%;
		padding: var(--space-3) var(--space-4);
		background: transparent;
		border: none;
		border-radius: var(--radius-sm);
		color: inherit;
		text-align: left;
		cursor: pointer;
	}
	.row.active {
		background: var(--accent-fill);
	}
	.label {
		font-family: var(--font-mono);
	}
	.hint,
	.tick {
		margin-left: auto;
		color: var(--text-muted);
	}
	.hint + .tick {
		margin-left: 0;
	}
	.tick {
		align-self: center;
		display: flex;
	}
	@media (hover: none) and (pointer: coarse) {
		.row {
			min-height: var(--hit);
		}
	}
</style>
