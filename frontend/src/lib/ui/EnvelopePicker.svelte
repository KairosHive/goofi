<!-- EnvelopePicker — a bar that draws an ADSR's shape and opens its panel (EnvelopePanel) in a
     popover, as a colour's swatch opens its picker. A turn previews through `onInput`; its release
     commits through `onChange`. -->
<script lang="ts">
	import type { ComponentProps } from 'svelte';
	import Popover from './Popover.svelte';
	import EnvelopePanel from './EnvelopePanel.svelte';
	import EnvelopeShape from './EnvelopeShape.svelte';
	import { ADSR_SHORT, readout, withStage } from './envelope';
	import { claimFieldControlId } from './field';

	let {
		value,
		onChange,
		onInput,
		max = 10,
		hold = false,
		disabled = false,
		label,
		class: klass = '',
		...rest
	}: ComponentProps<typeof EnvelopePanel> = $props();

	const ownId = $props.id();
	const fieldId = claimFieldControlId(ownId);
	const adsr = $derived(withStage(value, -1, 0));
	const title = $derived(ADSR_SHORT.map((s, i) => `${s} ${readout(i, adsr[i])}`).join('  '));

	let open = $state(false);
	let bar = $state<HTMLButtonElement | null>(null);
</script>

<div {...rest} class={`ui-envelope-pick ${klass}`.trim()}>
	<button id={fieldId} type="button" class="ui-envelope-bar" bind:this={bar} {disabled} aria-haspopup="dialog" aria-expanded={open} aria-label={label} {title}
		onclick={() => (open = !open)}>
		<EnvelopeShape value={adsr} h={20} />
	</button>
</div>

<Popover anchor={bar} {open} onDismiss={() => (open = false)} role="dialog" aria-label="envelope" style="--popover-min-width: 16rem; --popover-max-width: 20rem">
	<EnvelopePanel {value} {onChange} {onInput} {max} {hold} {disabled} {label} />
</Popover>

<style>
	/* The bar is the row's whole value: the shape across the width, as a colour's swatch is. */
	.ui-envelope-pick {
		display: flex;
		flex: 1 1 auto;
		min-width: 0;
	}
	.ui-envelope-bar {
		flex: 1 1 auto;
		min-width: var(--chrome-control-h);
		height: var(--chrome-control-h);
		padding: 0;
		border-radius: var(--radius-sm);
		border: 1px solid var(--border);
		background: var(--surface-2);
		overflow: hidden;
		cursor: pointer;
	}
	.ui-envelope-bar:hover {
		border-color: var(--border-strong);
	}
	.ui-envelope-bar:disabled {
		cursor: default;
		opacity: var(--disabled-opacity);
	}
	.ui-envelope-bar :global(svg) {
		display: block;
		width: 100%;
		height: 100%;
	}
</style>
