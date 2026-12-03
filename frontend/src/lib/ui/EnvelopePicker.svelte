<!-- EnvelopePicker — a bar that draws an ADSR's shape and opens its panel (EnvelopePanel) in a
     popover, as a colour's swatch opens its picker. A turn previews through `onInput`; its release
     commits through `onChange`. -->
<script lang="ts">
	import type { ComponentProps } from 'svelte';
	import Picker from './Picker.svelte';
	import EnvelopePanel from './EnvelopePanel.svelte';
	import EnvelopeShape from './EnvelopeShape.svelte';
	import { ADSR_SHORT, readout, withStage } from './envelope';

	let { value, onChange, onInput, max = 10, hold = false, disabled = false, label, ...rest }: ComponentProps<typeof EnvelopePanel> = $props();
	const adsr = $derived(withStage(value, -1, 0));
	const title = $derived(ADSR_SHORT.map((s, i) => `${s} ${readout(i, adsr[i])}`).join('  '));
</script>

<Picker {...rest} kind="envelope" {disabled} {title} aria-label={label} popover="--popover-min-width: 16rem; --popover-max-width: 20rem">
	{#snippet face()}
		<span class="ui-envelope-shape"><EnvelopeShape value={adsr} h={20} /></span>
	{/snippet}
	{#snippet panel()}
		<EnvelopePanel {value} {onChange} {onInput} {max} {hold} {disabled} {label} />
	{/snippet}
</Picker>

<style>
	.ui-envelope-shape,
	.ui-envelope-shape :global(svg) {
		display: block;
		width: 100%;
		height: 100%;
	}
</style>
