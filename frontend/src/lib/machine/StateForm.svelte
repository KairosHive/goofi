<!-- The settings of one state: its name, how it decides and how often, its share of its own
     draw, the wait, the order of its transitions out, and what it sets as a playhead leaves. It is
     seven rows, so the forms of a selection stand side by side on one grid and a setting reads
     across them. Its transitions have their own forms under these; the
     attributes are the score's rows, the playheads its list. The pointer on it lights the state. -->
<script lang="ts">
	import type { Decision } from '#lib/api/generated.ts';
	import type { MachineView } from '#lib/crdt/graphDoc.ts';
	import { isValidIdentifier } from '#lib/crdt/graphDoc.ts';
	import ParamField from '#lib/inspector/ParamField.svelte';
	import RenameField from '#lib/inspector/RenameField.svelte';
	import { graph, type MachineOp } from '#lib/stores/graph.svelte.ts';
	import { watchVariables } from '#lib/stores/variableValues.svelte.ts';
	import ExprEditor from '#lib/inspector/expr/ExprEditor.svelte';
	import { Badge, Button, Field, FieldGrid, Icon, IconButton, Segmented } from '#lib/ui/index.ts';
	import { numberDescriptor } from './attributes';
	import { machineHover } from './hover.svelte';
	import { DECISIONS, machineOp, moveShare, outgoing, playheadVariable, removeStates, shares, stateOf } from './model';
	import SpanField from './SpanField.svelte';
	import ValuesField from './ValuesField.svelte';

	let { name, m, id }: { name: string; m: MachineView; id: string } = $props();

	const g = graph();
	const hover = machineHover();
	const call = (op: MachineOp, payload: Record<string, unknown>): void => void machineOp(name, op, payload);
	const s = $derived(m.states[id]);

	const edit = (patch: Record<string, unknown>): void => call('machine state edit', { name: id, ...patch });
	const preview = (patch: Parameters<typeof g.previewState>[2]): void => g.previewState(name, id, patch);
	const SEGMENTS = DECISIONS.map((d) => ({ id: d.id, label: d.label, title: d.title, testid: `state-mode-${d.id}` }));
	const DECISION_HINT: Record<Decision, string> = {
		sequence: 'Each interval, the next transition out in its turn',
		random: 'Each interval, a draw by the shares of the transitions out; the wait is no move',
		expression: 'The index of the transition out to take, 0 first; a negative one waits'
	};
	const out = $derived(outgoing(m, id));
	/** Transition `k` of the order one place `by`: the whole order is written, so it reads as shown. */
	function move(k: number, by: number): void {
		const order = [...out];
		[order[k], order[k + by]] = [order[k + by], order[k]];
		edit({ order });
	}

	// ---- the playheads resting in the state now.
	const playheads = $derived(Object.keys(m.playheads));
	watchVariables(() => playheads.map((p) => playheadVariable(m, m.playheads[p].name, 'state')));
	const resting = $derived(playheads.filter((p) => stateOf(m, p) === id).map((p) => m.playheads[p].name));
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="state-form" class:lit={hover.litState(name, id)} data-testid="state-form" data-state={s?.name}
	onpointerenter={() => hover.overState(name, id)} onpointerleave={() => hover.clear()}>
	<div class="head">
		<span class="name"><RenameField value={s?.name ?? ''} valid={isValidIdentifier} label="State name" testid="state-name" onRename={(to) => call('machine state edit', { name: id, to })} /></span>
		<Badge tone={resting.length > 0 ? 'accent' : 'neutral'} title={resting.length > 0 ? `Resting here now: ${resting.join(', ')}` : 'No playhead rests here now'}>
			{resting.length > 0 ? `${resting.length} here` : 'empty'}
		</Badge>
		<Button variant="danger" size="sm" title="Delete the state and its transitions" data-testid="state-remove" onclick={() => void removeStates(name, [id])}>delete</Button>
	</div>
	{#if s}
		<FieldGrid data-testid="state-decision">
			<Field label="mode" doc={DECISION_HINT[s.mode]} row>
				<Segmented value={s.mode} segments={SEGMENTS} onChange={(mode) => edit({ mode: mode as Decision })} aria-label="decision" data-testid="state-mode" fill />
			</Field>
		</FieldGrid>
		<!-- The row is there in every mode, empty in two: the rows under it stay level across forms. -->
		<div class="row">
			{#if s.mode === 'expression'}
				<Field label="index" doc={DECISION_HINT.expression}>
					<ExprEditor machine={name} label="index" value={s.expression} testid="state-expression"
						placeholder="0 if vars.desk.pick > 0.5 else -1" onCommit={(expression) => edit({ expression })} />
				</Field>
			{/if}
		</div>
		<!-- Below 0 the interval is off: -1 on the wire, so the slider's low end lands there. An
		     expression drives it as one drives a param, read as each beat is armed. -->
		<SpanField label="interval" value={s.interval} vmin={-1} fallback={1} expression={s.interval_expression ?? ''}
			machine={name} viewKey={`${name}/${id}/interval`} testid="state-interval" onPreview={(interval) => preview({ interval })} onCommit={(interval) => edit({ interval })}
			onSetSource={(src) => edit({ interval_expression: src.expression ?? (src.mode === 'constant' ? '' : s.interval_expression ?? '') })} />
		<!-- The wait is the state's own share of its draw; each transition's share is in its form. -->
		<div class="row">
			{#if s.mode === 'random' && out.length > 0}
				<ParamField paramName="wait" descriptor={numberDescriptor(shares(s, out)[0], 0, 1)} viewKey={`${name}/${id}/wait`} data-testid="state-share-wait"
					onPreview={(v) => moveShare(name, m, id, 0, Number(v), false)} onCommit={(v) => moveShare(name, m, id, 0, Number(v), true)} />
			{/if}
		</div>
		<!-- The order a sequence steps through, an index counts in, and a tie of conditions falls to. -->
		<div class="row">
			{#if out.length > 1}
				<Field label="order" doc="The transitions out in the order a sequence takes them, an index counts them, and conditions that turn at one instant fall to the first">
					<ol class="order" data-testid="state-order">
						{#each out as t, k (t)}
							<!-- svelte-ignore a11y_no_static_element_interactions -->
							<li data-transition={t} onpointerenter={() => hover.overTransition(name, t)} onpointerleave={() => hover.overState(name, id)}>
								<span class="turn">{k + 1}</span>
								<span class="to">→ {m.states[m.transitions[t].to]?.name}</span>
								<IconButton variant="ghost" size="sm" label={`Move ${t} earlier`} disabled={k === 0} data-testid="order-up" onclick={() => move(k, -1)}><Icon name="arrow-up" /></IconButton>
								<IconButton variant="ghost" size="sm" label={`Move ${t} later`} disabled={k === out.length - 1} data-testid="order-down" onclick={() => move(k, 1)}><Icon name="arrow-down" /></IconButton>
							</li>
						{/each}
					</ol>
				</Field>
			{/if}
		</div>
		<ValuesField {m} values={s.exit_values ?? {}} label="on exit" doc="What a playhead is set to at the instant it leaves the state, before the transition's own values and its flight"
			viewKey={`${name}/${id}/exit`} testid="state-exit" onSet={(a, v) => edit({ exit_values: { [a]: v } })} />
	{/if}
</div>

<style>
	/* Seven rows on the grid the forms of a selection share; alone, seven rows of its own. */
	.state-form {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		grid-template-rows: subgrid;
		grid-row: span 7;
		align-content: start;
		min-width: 0;
	}
	.head {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		min-height: var(--chrome-control-h);
	}
	.name {
		flex: 1 1 auto;
		min-width: 0;
		font-weight: 600;
	}
	.row {
		min-width: 0;
	}
	.order {
		margin: 0;
		padding: 0;
		list-style: none;
	}
	.order li {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		font-family: var(--font-mono);
	}
	.turn {
		min-width: 1.5em;
		color: var(--text-muted);
	}
	.to {
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
