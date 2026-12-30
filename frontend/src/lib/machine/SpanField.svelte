<!-- Seconds as one count, or as a range the machine's seed draws in: one param row, or one for
     each bound, and the switch between the two. An expression, where one drives the count, has
     no range. -->
<script lang="ts">
	import type { ComponentProps } from 'svelte';
	import type { Span } from '#lib/api/generated.ts';
	import ParamField from '#lib/inspector/ParamField.svelte';
	import { Segmented } from '#lib/ui/index.ts';
	import { numberDescriptor } from './attributes';
	import { boundsOf } from './span';

	let {
		label,
		value,
		vmin = 0,
		vmax = 10,
		fallback = 0,
		expression = '',
		machine,
		viewKey,
		testid,
		onPreview,
		onCommit,
		onSetSource
	}: {
		label: string;
		value: Span;
		/** The slider's low end; below 0 the count is off, -1 on the wire. */
		vmin?: number;
		vmax?: number;
		fallback?: number;
		expression?: string;
		machine?: string;
		viewKey: string;
		testid: string;
		onPreview?: (v: number) => void;
		onCommit: (v: Span) => void;
		onSetSource?: ComponentProps<typeof ParamField>['onSetSource'];
	} = $props();

	const ranged = $derived(typeof value !== 'number');
	const bounds = $derived(boundsOf(value));
	const count = (v: unknown): number => Math.max(0, Number(v));
	const RANGE = [{ id: 'range', label: '', icon: 'dices', name: 'range', title: 'Draw the seconds from a range, by the machine\'s seed, each time' }];
	const toggle = (): void => onCommit(ranged ? bounds[0] : { min: count(bounds[0]), max: count(bounds[1]) });
</script>

<div class="span">
	<div class="fields">
		{#if ranged}
			<ParamField paramName={`${label} min`} descriptor={numberDescriptor(bounds[0], 0, vmax, fallback)} viewKey={`${viewKey}/min`} data-testid={`${testid}-min`}
				onCommit={(v) => onCommit({ min: Math.min(count(v), bounds[1]), max: bounds[1] })} />
			<ParamField paramName={`${label} max`} descriptor={numberDescriptor(bounds[1], 0, vmax, fallback)} viewKey={`${viewKey}/max`} data-testid={`${testid}-max`}
				onCommit={(v) => onCommit({ min: bounds[0], max: Math.max(count(v), bounds[0]) })} />
		{:else}
			<ParamField paramName={label} descriptor={numberDescriptor(bounds[0], vmin, vmax, fallback, expression)} {machine} {viewKey} data-testid={testid}
				onPreview={onPreview && ((v) => onPreview(Number(v)))} onCommit={(v) => onCommit(Number(v) < 0 ? -1 : Number(v))} {onSetSource} />
		{/if}
	</div>
	{#if !expression}
		<Segmented value={ranged ? 'range' : null} segments={RANGE} onChange={toggle} aria-label={`${label} range`} data-testid={`${testid}-range`} />
	{/if}
</div>

<style>
	.span {
		display: flex;
		align-items: flex-start;
		gap: var(--space-2);
		min-width: 0;
	}
	.fields {
		flex: 1 1 auto;
		min-width: 0;
	}
</style>
