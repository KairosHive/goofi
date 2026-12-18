<!-- One transition's settings, open inside its state's transition list or, selected, as a column
     of the score's settings: the buttons that fire it by hand and delete it, the condition that
     takes it on its own, and how long the move takes; each attribute eases by its own curve. -->
<script lang="ts">
	import type { MachineView } from '$lib/crdt/graphDoc';
	import { type MenuItem } from 'panelty';
	import ParamField from '$lib/inspector/ParamField.svelte';
	import type { MachineOp } from '$lib/stores/graph.svelte';
	import { watchVariables } from '$lib/stores/variableValues.svelte';
	import ExprEditor from '$lib/inspector/expr/ExprEditor.svelte';
	import { Button, Field, Icon, under, ContextMenu } from '$lib/ui';
	import { numberDescriptor } from './attributes';
	import { machineOp, stateOf } from './model';

	/** `titled`: the form stands alone, so its head names the states it joins. */
	let { name, m, id, titled = false }: { name: string; m: MachineView; id: string; titled?: boolean } = $props();

	const t = $derived(m.transitions[id]);
	const playheads = $derived(Object.keys(m.playheads));
	watchVariables(() => playheads.map((p) => `${m.playheads[p].name}.state`));

	const call = (op: MachineOp, patch: Record<string, unknown>): void => void machineOp(name, op, { id, ...patch });
	const edit = (patch: Record<string, unknown>): void => call('machine transition edit', patch);
	// ---- firing by hand: the playheads resting in `from` (anywhere, for `*`); one goes at once, several ask.
	const candidates = $derived(playheads.filter((p) => t && (t.from === '*' || stateOf(m, p) === t.from)));
	let picker = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
	function fire(e: MouseEvent): void {
		const go = (p: string): void => void machineOp(name, 'machine fire', { playhead: p, transition: id }, 'Fire');
		if (candidates.length === 1) return go(candidates[0]);
		picker = { ...under(e), items: candidates.map((p) => ({ label: m.playheads[p].name, icon: 'circle-dot', action: () => go(p) })) };
	}
</script>

<ContextMenu bind:menu={picker} />

{#if t}
	<div class="form" data-testid="machine-transition" data-transition={id}>
		<div class="head">
			{#if titled}
				<span class="title" data-testid="transition-title">{t.from === '*' ? 'any' : m.states[t.from]?.name} → {m.states[t.to]?.name}</span>
			{/if}
			<span class="id">{id}</span>
			<Button variant="ghost" size="sm" disabled={candidates.length === 0}
				title={candidates.length === 0 ? 'No playhead is in its from state' : candidates.length === 1 ? `Fire it for ${m.playheads[candidates[0]].name}` : 'Fire it for one of the playheads there'}
				data-testid="transition-fire" onclick={fire}><Icon name="play" />fire</Button>
			<Button variant="danger" size="sm" title="Delete the transition" data-testid="transition-remove" onclick={() => call('machine transition remove', {})}>delete</Button>
		</div>
		<Field label="condition" doc="Taken the instant this turns true, for each playhead resting here; empty, the decision and the fire button alone take it">
			<ExprEditor machine={name} label="condition" value={t.condition ?? ''} testid="transition-condition" onCommit={(condition) => edit({ condition })} />
		</Field>
		<ParamField paramName="duration" descriptor={numberDescriptor(t.duration, 0, 10, 0)} viewKey={`${name}/${id}/duration`}
			data-testid="transition-duration" onCommit={(v) => edit({ duration: Math.max(0, Number(v)) })} />
	</div>
{/if}

<style>
	.form {
		display: flex;
		flex-direction: column;
		gap: var(--space-3);
		min-width: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: var(--space-2);
	}
	.title {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: var(--font-mono);
		font-weight: 600;
	}
	.id {
		flex: 1 1 auto;
		color: var(--text-muted);
		font-family: var(--font-mono);
		font-size: var(--fs-small);
	}
</style>
