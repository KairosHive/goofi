<!-- StatusDot — a flat filled circle whose `tone` colour-codes health; aria-hidden unless an
     `aria-label` is passed. `--status-dot-size` sets its diameter. -->
<script module lang="ts">
	import type { BadgeTone } from './Badge.svelte';
	export type StatusTone = Extract<BadgeTone, 'success' | 'warning' | 'danger'>;
</script>

<script lang="ts">
	import type { HTMLAttributes } from 'svelte/elements';

	let {
		tone,
		pulse = false,
		'aria-label': ariaLabel,
		class: klass = '',
		...rest
	}: HTMLAttributes<HTMLSpanElement> & {
		tone: StatusTone;
		/** Blink instead of resting: a state that is not merely bad but GONE. */
		pulse?: boolean;
	} = $props();
</script>

<span
	{...rest}
	aria-label={ariaLabel}
	aria-hidden={ariaLabel ? undefined : true}
	class={`ui-status-dot t-${tone}${pulse ? ' pulse' : ''} ${klass}`.trim()}
></span>

<style>
	.ui-status-dot {
		display: inline-block;
		background: var(--tone);
		flex-shrink: 0;
		width: var(--status-dot-size, 0.5rem);
		height: var(--status-dot-size, 0.5rem);
		border-radius: 50%;
		/* No box-shadow: this dot is a flat disc, never a beacon. */
	}
	.ui-status-dot.pulse {
		animation: status-blink 1.1s steps(1, end) infinite;
	}
	@keyframes status-blink {
		0%,
		50% {
			opacity: 1;
		}
		50.01%,
		100% {
			opacity: 0.2;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.ui-status-dot.pulse {
			animation: none;
			opacity: 0.6;
		}
	}
</style>
