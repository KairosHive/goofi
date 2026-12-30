<!-- The attribute values a state or a transition sets on a playhead that leaves: a param row per
     attribute set, each with its clear, and a menu that adds one of the others at its default. -->
<script lang="ts">
	import type { Literal } from '#lib/api/generated.ts';
	import type { MachineView } from '#lib/crdt/graphDoc.ts';
	import { type MenuItem } from 'panelty';
	import ParamField from '#lib/inspector/ParamField.svelte';
	import { ContextMenu, Icon, IconButton, under } from '#lib/ui/index.ts';
	import { descriptorFor, faceIcon, faceOf, literalOf } from './attributes';

	let { m, values, label, doc, viewKey, testid, onSet }: {
		m: MachineView;
		values: Record<string, Literal>;
		label: string;
		doc: string;
		viewKey: string;
		testid: string;
		/** Set attribute `attr` to `value`, or clear it with null. */
		onSet: (attr: string, value: Literal | null) => void;
	} = $props();

	const set = $derived(Object.keys(values).filter((a) => a in m.attributes));
	const free = $derived(Object.keys(m.attributes).filter((a) => !(a in values)));
	let picker = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
	function add(e: MouseEvent): void {
		picker = { ...under(e), items: free.map((a) => ({ label: m.attributes[a].name, icon: faceIcon(faceOf(m.attributes[a])), action: () => onSet(a, m.attributes[a].default as Literal) })) };
	}
</script>

<ContextMenu bind:menu={picker} />

<div class="values" data-testid={testid}>
	<div class="head">
		<span class="label" title={doc}>{label}</span>
		<IconButton variant="ghost" size="sm" label={`Add a value: ${label}`} title={free.length > 0 ? doc : 'Every attribute is set here'} disabled={free.length === 0}
			data-testid={`${testid}-add`} onclick={add}><Icon name="plus" /></IconButton>
	</div>
	{#each set as a (a)}
		<div class="value" data-attribute={m.attributes[a].name}>
			<ParamField paramName={m.attributes[a].name} descriptor={descriptorFor(m.attributes[a], values[a])} viewKey={`${viewKey}/${a}`} data-testid={`${testid}-value`}
				onCommit={(v) => onSet(a, literalOf(v))} />
			<IconButton variant="ghost" size="sm" label={`Clear ${m.attributes[a].name}`} title="Set it no more" data-testid={`${testid}-clear`} onclick={() => onSet(a, null)}><Icon name="x" /></IconButton>
		</div>
	{/each}
</div>

<style>
	.values {
		min-width: 0;
	}
	.head {
		display: flex;
		align-items: center;
		justify-content: space-between;
		min-height: var(--chrome-control-h);
	}
	.label {
		color: var(--text-muted);
	}
	.value {
		display: flex;
		align-items: flex-start;
		gap: var(--space-2);
		min-width: 0;
	}
	.value > :global(:first-child) {
		flex: 1 1 auto;
		min-width: 0;
	}
</style>
