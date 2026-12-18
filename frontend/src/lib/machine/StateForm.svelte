<!-- The settings of one state: its name, how it decides and how often, and the transitions out of
     and into it, each row opening on its own settings and each row out carrying its share of the
     state's draw. It is six rows, so the forms of a selection stand side by side on one grid and
     a setting reads across them. The attributes are the score's rows, the playheads its list. -->
<script lang="ts">
	import type { Decision } from '$lib/api/generated';
	import type { MachineView } from '$lib/crdt/graphDoc';
	import { type MenuItem } from 'panelty';
	import { isValidIdentifier } from '$lib/crdt/graphDoc';
	import ParamField from '$lib/inspector/ParamField.svelte';
	import RenameField from '$lib/inspector/RenameField.svelte';
	import { graph, type MachineOp } from '$lib/stores/graph.svelte';
	import { watchVariables } from '$lib/stores/variableValues.svelte';
	import ExprEditor from '$lib/inspector/expr/ExprEditor.svelte';
	import { Badge, Button, Field, FieldGrid, Icon, IconButton, Segmented, under, ContextMenu } from '$lib/ui';
	import { numberDescriptor } from './attributes';
	import { DECISIONS, machineOp, outgoing as outgoingOf, relink, removeStates, shares, stateOf, summary as transitionSummary, weightsOf } from './model';
	import TransitionForm from './TransitionForm.svelte';

	let { name, m, id }: { name: string; m: MachineView; id: string } = $props();

	const g = graph();
	const call = (op: MachineOp, payload: Record<string, unknown>): void => void machineOp(name, op, payload);
	const s = $derived(m.states[id]);
	const transitions = $derived(Object.entries(m.transitions));
	const incoming = $derived(transitions.filter(([, t]) => t.to === id));
	const outgoing = $derived(transitions.filter(([, t]) => t.from === id || t.from === '*'));
	const arrow = (t: MachineView['transitions'][string]): string => `${t.from === '*' ? 'any' : m.states[t.from]?.name} → ${m.states[t.to]?.name}`;

	const edit = (patch: Record<string, unknown>): void => call('machine state edit', { name: id, ...patch });
	const preview = (patch: Parameters<typeof g.previewState>[2]): void => g.previewState(name, id, patch);
	const SEGMENTS = DECISIONS.map((d) => ({ id: d.id, label: d.label, title: d.title, testid: `state-mode-${d.id}` }));
	const DECISION_HINT: Record<Decision, string> = {
		sequence: 'Each interval, the next transition out in its turn',
		random: 'Each interval, a draw by the shares on the transitions out; the wait is no move',
		expression: 'The index of the transition out to take, 0 first; a negative one waits'
	};

	// ---- the state's draw: a dragged share moves the others in their own ratio, and the release
	// lands all of them as one edit. The drag reads from the shares it started on, so nothing drifts.
	const out = $derived(outgoingOf(m, id));
	let draft = $state<{ base: number[]; now: number[] } | null>(null);
	const committed = $derived(s ? shares(s, out) : [1]);
	const shown = $derived(draft?.now ?? committed);
	function drag(k: number, v: number): void {
		const base = draft?.base ?? committed;
		draft = { base, now: relink(base, k, v) };
		preview(weightsOf(draft.now, out));
	}
	function land(k: number, v: number): void {
		const p = relink(draft?.base ?? committed, k, v);
		draft = null;
		edit(weightsOf(p, out));
	}
	let opens = $state<Record<string, boolean>>({});

	// ---- the playheads resting in the state now.
	const playheads = $derived(Object.keys(m.playheads));
	watchVariables(() => playheads.map((p) => `${m.playheads[p].name}.state`));
	const resting = $derived(playheads.filter((p) => stateOf(m, p) === id).map((p) => m.playheads[p].name));

	// ---- a transition out, added here rather than dragged: to a state picked from a menu under the +.
	let picker = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
	function pickTransition(e: MouseEvent): void {
		const add = (to: string): void => void machineOp(name, 'machine transition add', { from: id, to }, 'Add transition');
		picker = { ...under(e), items: Object.entries(m.states).map(([to, s]) => ({ label: s.name, action: () => add(to) })) };
	}
	/** A playhead that starts in the state refuses its removal, as the manager says. */
	const remove = (): void => void removeStates(name, [id]);
</script>

{#snippet transitionList(title: string, list: [string, MachineView['transitions'][string]][], testid: string, addable: boolean)}
	<section class="section" data-testid={testid}>
		<header>
			<span>{title}</span>
			{#if addable}
				<IconButton variant="ghost" size="sm" label="Add a transition" title="Add a transition out, to a state picked from the menu" data-testid="transition-add"
					onclick={pickTransition}><Icon name="plus" /></IconButton>
			{/if}
		</header>
		{#if list.length === 0 && !addable}
			<div class="empty">None.</div>
		{/if}
		{#if addable && s?.mode === 'random' && list.length > 0}
			<ParamField paramName="wait" descriptor={numberDescriptor(shown[0], 0, 1)} viewKey={`${name}/${id}/wait`} data-testid="state-share-wait"
				onPreview={(v) => drag(0, Number(v))} onCommit={(v) => land(0, Number(v))} />
		{/if}
		{#each list as [tid, t] (tid)}
			{@const k = out.indexOf(tid)}
			{@const share = addable && s?.mode === 'random' && k >= 0}
			<ParamField paramName={tid} label={arrow(t)} note={`${transitionSummary(m, tid)}${t.condition ? ` · if ${t.condition}` : ''}`}
				descriptor={share ? numberDescriptor(shown[k + 1], 0, 1) : undefined} viewKey={`${name}/${tid}/share`}
				onPreview={(v) => drag(k + 1, Number(v))} onCommit={(v) => land(k + 1, Number(v))}
				open={opens[tid] === true} onToggle={() => (opens = { ...opens, [tid]: !opens[tid] })} data-testid={`transition-row-${tid}`} data-open={opens[tid] === true}>
				{#snippet more()}
					<TransitionForm {name} {m} id={tid} />
				{/snippet}
			</ParamField>
		{/each}
	</section>
{/snippet}

<ContextMenu bind:menu={picker} />

<div class="state-form" data-testid="state-form" data-state={s?.name}>
	<div class="head">
		<span class="name"><RenameField value={s?.name ?? ''} valid={isValidIdentifier} label="State name" testid="state-name" onRename={(to) => call('machine state edit', { name: id, to })} /></span>
		<Badge tone={resting.length > 0 ? 'accent' : 'neutral'} title={resting.length > 0 ? `Resting here now: ${resting.join(', ')}` : 'No playhead rests here now'}>
			{resting.length > 0 ? `${resting.length} here` : 'empty'}
		</Badge>
		<Button variant="danger" size="sm" title="Delete the state and its transitions" data-testid="state-remove" onclick={remove}>delete</Button>
	</div>
	{#if s}
		<FieldGrid data-testid="state-decision">
			<Field label="mode" doc={DECISION_HINT[s.mode]} row>
				<Segmented value={s.mode} segments={SEGMENTS} onChange={(mode) => edit({ mode: mode as Decision })} aria-label="decision" data-testid="state-mode" fill />
			</Field>
		</FieldGrid>
		<!-- The row is there in every mode, empty in two: the rows under it stay level across forms. -->
		<div class="index">
			{#if s.mode === 'expression'}
				<Field label="index" doc={DECISION_HINT.expression}>
					<ExprEditor machine={name} label="index" value={s.expression} testid="state-expression"
						placeholder="0 if vars.desk.pick > 0.5 else -1" onCommit={(expression) => edit({ expression })} />
				</Field>
			{/if}
		</div>
		<!-- Below 0 the interval is off: -1 on the wire, so the slider's low end lands there. An
		     expression drives it as one drives a param, read as each beat is armed. -->
		<ParamField paramName="interval" descriptor={numberDescriptor(s.interval, -1, 10, 1, s.interval_expression ?? '')}
			machine={name} viewKey={`${name}/${id}/interval`} data-testid="state-interval" onPreview={(v) => preview({ interval: Number(v) })} onCommit={(v) => edit({ interval: Number(v) < 0 ? -1 : Number(v) })}
			onSetSource={(src) => edit({ interval_expression: src.expression ?? (src.mode === 'constant' ? '' : s.interval_expression ?? '') })} />
		{@render transitionList('Transitions Out', outgoing, 'transitions-out', true)}
		{@render transitionList('Transitions In', incoming, 'transitions-in', false)}
	{/if}
</div>

<style>
	/* Six rows on the grid the forms of a selection share; alone, six rows of its own. */
	.state-form {
		display: grid;
		grid-template-columns: minmax(0, 1fr);
		grid-template-rows: subgrid;
		grid-row: span 6;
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
	.index {
		min-width: 0;
	}
	.section {
		display: flex;
		flex-direction: column;
		gap: var(--space-2);
		padding-top: var(--space-3);
		border-top: 1px solid var(--border);
	}
	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: var(--space-3);
		min-height: var(--chrome-control-h);
		font-weight: 600;
		white-space: nowrap;
	}
	.empty {
		color: var(--text-muted);
		font-size: var(--fs-small);
	}
</style>
