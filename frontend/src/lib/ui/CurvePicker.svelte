<!-- CurvePicker — a button that shows an easing curve, as a glyph and by name, and opens its
     panel (CurvePanel) in a popover. A handle drag previews through `onInput`; its release commits
     through `onChange`. With `smooth`, the curve is a keyframe's: `smooth` is one of its presets,
     drawn as the shape given. -->
<script lang="ts">
	import type { ComponentProps } from 'svelte';
	import Picker from './Picker.svelte';
	import CurvePanel from './CurvePanel.svelte';
	import { curveName, curvePath } from './curve';

	let { value, onChange, onInput, smooth, disabled = false, ...rest }: ComponentProps<typeof CurvePanel> = $props();
	const W = 24;
	const H = 16;
</script>

<Picker {...rest} kind="curve" {disabled} title="How the attribute eases over a transition" popover="--popover-min-width: 14rem; --popover-max-width: 16rem">
	{#snippet face()}
		<span class="ui-curve-face">
			<svg class="ui-curve-glyph" viewBox={`-1 -1 ${W + 2} ${H + 2}`} aria-hidden="true">
				<path d={curvePath(value === 'smooth' && smooth ? smooth : value, W, H, 24)} vector-effect="non-scaling-stroke" />
			</svg>
			<span class="ui-curve-name">{curveName(value)}</span>
		</span>
	{/snippet}
	{#snippet panel()}
		<CurvePanel {value} {onChange} {onInput} {smooth} {disabled} />
	{/snippet}
</Picker>

<style>
	.ui-curve-face {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		height: 100%;
		padding: 0 var(--space-3);
		color: var(--text);
		font-family: var(--font-mono);
		font-size: var(--fs-small);
	}
	.ui-curve-glyph {
		flex: 0 0 auto;
		width: 1.5em;
		height: 1em;
		fill: none;
		stroke: var(--accent);
		stroke-width: 1.5;
	}
	.ui-curve-name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
