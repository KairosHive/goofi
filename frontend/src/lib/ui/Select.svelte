<!-- Select — a dumb dropdown: `value` in, `onChange` out. A native <select> commits on `change`,
     so it needs no `useLiveValue` latch. Options that are found by a scan take `RefreshSelect`. -->
<script lang="ts">
	import type { HTMLAttributes } from 'svelte/elements';
	import { claimFieldControlId } from './field';

	let {
		value,
		onChange,
		options,
		labels,
		disabled = false,
		density = 'comfortable',
		class: klass = '',
		'aria-label': name,
		...rest
	}: HTMLAttributes<HTMLDivElement> & {
		value: string;
		onChange: (v: string) => void;
		options: string[];
		/** Box density; `chrome` is the compact toolbar face. */
		density?: 'comfortable' | 'chrome';
		/** Display text per option; the committed value stays the raw option key. */
		labels?: Record<string, string>;
		/** Show the value and take no input — what a driven param's own control wears. */
		disabled?: boolean;
	} = $props();

	const ownId = $props.id();
	const fieldId = claimFieldControlId(ownId);
	// A stale-but-live value stays selectable; the truthy guard keeps a blank one out of the list.
	const items = $derived(!value || options.includes(value) ? options : [value, ...options]);
</script>

<div {...rest} class={`ui-select ${density === 'chrome' ? 'd-chrome ' : ''}${klass}`.trim()}>
	<!-- The accessible name is the control's, not its wrapper's: a second dropdown of one field has none else. -->
	<select
		id={fieldId}
		class="ui-select-input"
		aria-label={name}
		{value}
		{disabled}
		onchange={(e) => onChange((e.currentTarget as HTMLSelectElement).value)}
	>
		{#each items as opt (opt)}
			<option value={opt}>{labels?.[opt] ?? opt}</option>
		{/each}
	</select>
</div>

<style>
	.ui-select {
		display: flex;
		flex: 1 1 auto;
		min-width: 0;
	}
	.ui-select-input {
		flex: 1 1 auto;
		min-width: 0;
		color: var(--text);
	}
	.ui-select.d-chrome,
	.ui-select.d-chrome .ui-select-input {
		flex: 0 0 auto;
	}
	.ui-select.d-chrome .ui-select-input {
		appearance: none;
		font-size: var(--fs-small);
		/* The content box is pinned to the line height and the UA's <select> height floor released,
		   or the value text rides high in an over-tall control. */
		box-sizing: content-box;
		height: 1.5em;
		line-height: 1.5em;
		min-height: 0;
		text-align: center;
		text-align-last: center;
		color: var(--text-dim);
		background: color-mix(in srgb, var(--bg) 55%, transparent);
		border-radius: var(--radius-sm);
		padding: 0 var(--space-2);
		cursor: pointer;
	}
	/* Gated on a real hover: `:hover` still matches for a phone's synthetic pointer. */
	@media (hover: hover) {
		.ui-select.d-chrome .ui-select-input:hover {
			color: var(--text);
			border-color: var(--accent);
		}
	}
</style>
