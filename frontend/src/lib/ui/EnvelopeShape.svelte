<!-- EnvelopeShape — an ADSR's outline: the area under it filled, the line over it. The svg takes
     the box its owner gives it, `h` high in its own units over a width of 100; `--envelope-stroke`
     sets the line's width and `--envelope-line-opacity` its opacity. -->
<script lang="ts">
	import type { SVGAttributes } from 'svelte/elements';
	import { envelopePath } from './envelope';

	let {
		value,
		h = 40,
		span,
		...rest
	}: SVGAttributes<SVGSVGElement> & {
		/** Attack, decay, sustain and release. */
		value: number[];
		h?: number;
		/** The seconds the box is, where the envelope plays in a span of its own. */
		span?: number;
	} = $props();

	const line = $derived(envelopePath(value, 100, h, span));
</script>

<svg {...rest} viewBox={`0 0 100 ${h}`} preserveAspectRatio="none" aria-hidden="true">
	<path class="ui-envelope-fill" d={`${line} Z`} />
	<path class="ui-envelope-line" d={line} vector-effect="non-scaling-stroke" />
</svg>

<style>
	.ui-envelope-fill {
		fill: var(--accent-fill);
	}
	.ui-envelope-line {
		fill: none;
		stroke: var(--accent);
		stroke-width: var(--envelope-stroke, 1.5);
		stroke-linejoin: round;
		opacity: var(--envelope-line-opacity, 1);
	}
</style>
