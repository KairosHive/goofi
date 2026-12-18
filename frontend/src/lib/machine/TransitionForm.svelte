<!-- One transition's settings, a column of the score's transition settings: the states it joins,
     the buttons that fire it by hand and delete it, the condition that takes it on its own, how
     long the move takes, and its share of its state's draw. Each attribute eases by its own
     curve. It is four rows on the grid the forms share. The pointer on it lights the transition. -->
<script lang="ts">
	import type { MachineView } from '$lib/crdt/graphDoc';
	import { type MenuItem } from 'panelty';
	import ParamField from '$lib/inspector/ParamField.svelte';
	import type { MachineOp } from '$lib/stores/graph.svelte';
	import { watchVariables } from '$lib/stores/variableValues.svelte';
	import ExprEditor from '$lib/inspector/expr/ExprEditor.svelte';
	import { Button, Field, Icon, under, ContextMenu } from '$lib/ui';
	import { numberDescriptor } from './attributes';
	import { machineHover } from './hover.svelte';
	import { machineOp, moveShare, outgoing, playheadVariable, shares, stateOf, summary } from './model';

	let { name, m, id }: { name: string; m: MachineView; id: string } = $props();

	const hover = machineHover();
	const t = $derived(m.transitions[id]);
	const playheads = $derived(Object.keys(m.playheads));
	watchVariables(() => playheads.map((p) => playheadVariable(m, m.playheads[p].name, 'state')));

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
	// ---- its share of the draw of the state it leaves, where that state draws: a `*` one has no one state.
	const from = $derived(t ? m.states[t.from] : undefined);
	const out = $derived(t && from ? outgoing(m, t.from) : []);
	const k = $derived(out.indexOf(id));
</script>

<ContextMenu bind:menu={picker} />

{#if t}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="form" class:lit={hover.litTransition(name, id)} data-testid="machine-transition" data-transition={id}
		onpointerenter={() => hover.overTransition(name, id)} onpointerleave={() => hover.clear()}>
		<div class="head">
			<span class="title" data-testid="transition-title">{t.from === '*' ? 'any' : from?.name} → {m.states[t.to]?.name}</span>
			<span class="id" title={`${id}: its part in its state's decision, and its duration`}>{summary(m, id)}</span>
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
		<!-- The row is there for every transition, empty where its state does not draw. -->
		<div class="row">
			{#if from?.mode === 'random' && k >= 0}
				<ParamField paramName="share" descriptor={numberDescriptor(shares(from, out)[k + 1], 0, 1)} viewKey={`${name}/${id}/share`} data-testid="transition-share"
					onPreview={(v) => moveShare(name, m, t.from, k + 1, Number(v), false)} onCommit={(v) => moveShare(name, m, t.from, k + 1, Number(v), true)} />
			{/if}
		</div>
	</div>
{/if}

<style>
	/* Four rows on the grid the forms share. */
	.form {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		grid-template-rows: subgrid;
		grid-row: span 4;
		align-content: start;
		min-width: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		min-height: var(--chrome-control-h);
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
		white-space: nowrap;
	}
	.row {
		min-width: 0;
	}
</style>
