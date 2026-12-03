<!-- Picker — a value drawn across its row as one button, the `face`, which opens its editor, the
     `panel`, in a popover. ColorPicker, EnvelopePicker and CurvePicker are each this. -->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import Popover from './Popover.svelte';
	import { claimFieldControlId } from './field';

	let {
		kind,
		face,
		panel,
		disabled = false,
		title,
		'aria-label': label,
		popover,
		class: klass = '',
		...rest
	}: {
		/** What is picked, in one word: it names the button's class and the popover. */
		kind: string;
		face: Snippet;
		panel: Snippet;
		disabled?: boolean;
		title?: string | null;
		'aria-label'?: string | null;
		/** The popover's own style: its width tokens. */
		popover?: string;
		/** The wrapper's own attributes, as its picker was given them. */
		[attribute: string]: unknown;
	} = $props();

	const ownId = $props.id();
	const fieldId = claimFieldControlId(ownId);
	let open = $state(false);
	let button = $state<HTMLButtonElement | null>(null);
</script>

<div {...rest} class={`ui-pick ${klass}`.trim()}>
	<button id={fieldId} type="button" class={`ui-pick-face ui-${kind}-button`} bind:this={button} {disabled} {title} aria-label={label}
		aria-haspopup="dialog" aria-expanded={open} onclick={() => (open = !open)}>
		{@render face()}
	</button>
</div>

<Popover anchor={button} {open} onDismiss={() => (open = false)} role="dialog" aria-label={kind} style={popover}>
	{@render panel()}
</Popover>

<style>
	/* The face is the row's whole value: across the width, not a chip. */
	.ui-pick {
		display: flex;
		flex: 1 1 auto;
		min-width: 0;
	}
	.ui-pick-face {
		flex: 1 1 auto;
		min-width: var(--chrome-control-h);
		height: var(--chrome-control-h);
		padding: 0;
		border-radius: var(--radius-sm);
		border: 1px solid var(--border);
		background: var(--pick-bg, var(--surface-2));
		overflow: hidden;
		cursor: pointer;
	}
	.ui-pick-face:hover {
		border-color: var(--pick-hover, var(--border-strong));
	}
	.ui-pick-face:disabled {
		cursor: default;
		opacity: var(--disabled-opacity);
	}
</style>
