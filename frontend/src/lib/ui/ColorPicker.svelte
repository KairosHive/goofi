<!-- ColorPicker — a swatch that opens the RGBA picker (ColorPanel) in a popover. A drag previews
     through `onInput`; its release commits through `onChange`. -->
<script lang="ts">
	import type { ComponentProps } from 'svelte';
	import Picker from './Picker.svelte';
	import ColorPanel from './ColorPanel.svelte';
	import { css, rgbaOf } from './color';

	let { value, onChange, onInput, disabled = false, ...rest }: ComponentProps<typeof ColorPanel> = $props();
	const rgba = $derived(rgbaOf(value));
</script>

<!-- A checkerboard under the ink, so the alpha shows on the swatch. -->
<Picker {...rest} kind="colour" {disabled} title={css(rgba)} style="--pick-bg: var(--check); --pick-hover: var(--border)" popover="--popover-min-width: 0; width: 14rem">
	{#snippet face()}
		<span class="ui-color-ink" style={`background: ${css(rgba)}`}></span>
	{/snippet}
	{#snippet panel()}
		<ColorPanel {value} {onChange} {onInput} {disabled} />
	{/snippet}
</Picker>

<style>
	.ui-color-ink {
		display: block;
		width: 100%;
		height: 100%;
	}
</style>
