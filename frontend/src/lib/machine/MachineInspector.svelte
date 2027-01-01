<!-- The score: the machine's states as columns, in loop order and as wide as their intervals, its
     attributes as rows, and every cell a vertical slider — so a melody is dragged across the
     columns, and read off them. A row's head opens the attribute's settings, a cell's cog the value
     with the classic widget; a drag on a column's edge sets its interval. The canvas's selection
     lights its columns, and a paint in one of them lands in all. Under the rows, a section each:
     the settings of the selected states, those of their transitions, and the playheads. -->
<script lang="ts">
	import type { Attribute, Literal, Span } from '#lib/api/generated.ts';
	import type { SourcePatch } from '#lib/api/types.ts';
	import type { MachineView } from '#lib/crdt/graphDoc.ts';
	import { beginDrag } from 'panelty';
	import { isValidIdentifier } from '#lib/crdt/graphDoc.ts';
	import ParamField from '#lib/inspector/ParamField.svelte';
	import RenameField from '#lib/inspector/RenameField.svelte';
	import { graph, type MachineOp } from '#lib/stores/graph.svelte.ts';
	import { history } from '#lib/stores/history.svelte.ts';
	import { selection } from '#lib/stores/selection.svelte.ts';
	import { variableValue, watchVariables } from '#lib/stores/variableValues.svelte.ts';
	import { Button, ColorPicker, ENVELOPE_BORN, EmptyState, EnvelopeShape, Field, FieldGrid, Icon, IconButton, Popover, Select, TextInput, Toggle, colorCss, curvePath } from '#lib/ui/index.ts';
	import { hexOf, parseHex } from '#lib/ui/color.ts';
	import AttributeForm from './AttributeForm.svelte';
	import { FACES, brief, descriptorFor, envelopeDescriptor, faceIcon, faceOf, fractionOf, literalOf, valueAt } from './attributes';
	import { machineHover } from './hover.svelte';
	import { SCORE, dotColor } from './layout';
	import { beat, editEach, machineOp, playheadsOf, playheadVariables, type Subject } from './model';
	import { scaled } from './span';
	import { columnOrder, duration, joined, widths } from './order';
	import StateForm from './StateForm.svelte';
	import TransitionForm from './TransitionForm.svelte';

	let { name, m, subject, panelId }: { name: string; m: MachineView; subject: Subject; panelId: string } = $props();

	const g = graph();
	const sel = selection();
	const hover = machineHover();
	const modifier = (e: MouseEvent): boolean => e.shiftKey || e.ctrlKey || e.metaKey || sel.multiSelect;

	// ---- the columns: the states in loop order, each as wide as its interval, filling the score.
	const order = $derived(columnOrder(m));
	const attrs = $derived(Object.keys(m.attributes));
	const selected = $derived(subject.selected.filter((s) => s in m.states));
	// What the settings show: the selected states in column order; and, in authored order, every
	// transition that is selected or joins a selected state, a `*` one leaving them all.
	const settled = $derived(order.filter((s) => selected.includes(s)));
	const opened = $derived(
		Object.entries(m.transitions)
			.filter(([id, t]) => subject.open.includes(id) || selected.includes(t.to) || (t.from === '*' ? selected.length > 0 : selected.includes(t.from)))
			.map(([id]) => id)
	);
	let scoreW = $state(0);
	// The columns fill the pane when it is wide enough, and keep their proportion past it.
	const cols = $derived.by(() => {
		const d = order.map((s) => duration(m, s));
		const sum = d.reduce((a, b) => a + b, 0);
		const room = Math.max(0, scoreW - SCORE.gutter - SCORE.add);
		return widths(d, Math.max(room, sum * SCORE.second), SCORE.minColumn);
	});
	const lefts = $derived(cols.reduce<number[]>((acc, w, i) => [...acc, (acc[i - 1] ?? 0) + (cols[i - 1] ?? 0)], []));
	const total = $derived(cols.reduce((a, b) => a + b, 0));
	/** A thick edge after column `i` where no transition joins it to the next. */
	const bold = (i: number): boolean => i < order.length - 1 && !joined(m, order[i], order[i + 1]);
	const MODE = { sequence: 'seq', random: 'rand', expression: 'expr' } as const;

	// ---- the cells: a state's value of an attribute; unset, an empty box, and the default is
	// where a paint or its widget starts from.
	const valueOf = (state: string, attr: string): Literal => m.states[state]?.values?.[attr] ?? m.attributes[attr].default;
	const isSet = (state: string, attr: string): boolean => m.states[state]?.values?.[attr] !== undefined;
	/** The expression in the place of the state's value of the attribute, where it holds one. */
	const expressionOf = (state: string, attr: string): string | null => m.states[state]?.value_expressions?.[attr] ?? null;
	const dims = (attr: string): number => {
		const d = m.attributes[attr].default;
		return Array.isArray(d) ? d.length : 1;
	};
	/** Whether the face paints under a drag: a number, a vector, a toggle or a pick among options. */
	const paintable = (a: Attribute): boolean => fractionOf(a, a.default) !== null || faceOf(a) === 'vector';

	// ---- a paint: a press on a cell sets it where the pointer is, a drag on across the columns
	// sets each cell it passes, and the release lands them all as ONE step. A selected column
	// paints every selected column with it.
	const cells: Record<string, HTMLElement | null> = {};
	const key = (attr: string, state: string): string => `${attr}/${state}`;
	let paint: { attr: string; touched: Map<string, Literal>; pointer: number } | null = null;
	function paintDown(e: PointerEvent, attr: string): void {
		if (e.button !== 0 || !paintable(m.attributes[attr])) return;
		paint = { attr, touched: new Map(), pointer: e.pointerId };
		(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
		e.preventDefault();
		paintAt(e);
	}
	function paintAt(e: PointerEvent): void {
		if (!paint) return;
		const a = m.attributes[paint.attr];
		for (const state of order) {
			const r = cells[key(paint.attr, state)]?.getBoundingClientRect();
			if (!r || e.clientX < r.left || e.clientX >= r.right) continue;
			const fraction = 1 - (e.clientY - r.top) / Math.max(1, r.height);
			const dim = Math.min(dims(paint.attr) - 1, Math.floor(((e.clientX - r.left) / Math.max(1, r.width)) * dims(paint.attr)));
			for (const t of cellTargets(state)) {
				// A cell an expression drives takes no paint.
				const v = expressionOf(t, paint.attr) === null ? valueAt(a, fraction, valueOf(t, paint.attr), dim) : null;
				if (v === null) continue;
				paint.touched.set(t, v);
				g.previewState(name, t, { values: { [paint.attr]: v } });
			}
			return;
		}
	}
	async function paintUp(): Promise<void> {
		const done = paint;
		paint = null;
		if (!done || done.touched.size === 0) return;
		await history().attempt(`Paint ${m.attributes[done.attr]?.name}`, async (step) => {
			for (const [state, v] of done.touched) await g.op('machine state edit', { machine: name, name: state, values: { [done.attr]: v } }, step);
		}, 'Paint');
	}

	// ---- a column's edge: dragged, it is the state's interval, a range keeping its ratio; a state
	// with no beat takes one.
	function resizeDown(e: PointerEvent, i: number): void {
		const state = order[i];
		const w0 = cols[i];
		const d0 = duration(m, state);
		const sum = order.reduce((a, s) => a + duration(m, s), 0);
		const perSecond = sum > 0 ? total / sum : 100;
		const held = m.states[state].interval;
		let interval: Span = held;
		e.preventDefault();
		e.stopPropagation();
		beginDrag(e.currentTarget as HTMLElement, e.pointerId, {
			move: (p) => {
				const w = Math.max(SCORE.minColumn, w0 + (p.clientX - e.clientX));
				interval = d0 > 0 ? scaled(held, w / w0) : Number((w / perSecond).toFixed(2));
				g.previewState(name, state, { interval });
			},
			commit: () => void machineOp(name, 'machine state edit', { name: state, interval }, 'Edit state'),
			cancel: () => g.previewState(name, state, { interval: held })
		});
	}

	// ---- the selection: a column's head picks its state as a box does; the canvas's choice lights here.
	function pickState(e: MouseEvent, state: string): void {
		if (modifier(e)) sel.clickNode(panelId, state, true);
		else sel.setSelection(panelId, [state], []);
	}
	const lit = (state: string): boolean => hover.litState(name, state);

	// ---- the playheads: a dot at the head of the column each rests in, and a line sweeping the
	// column from its arrival to its next beat, timed from the frame that told of the arrival.
	watchVariables(() => ['clock.playing', ...playheadVariables(m)]);
	const playing = $derived(Number(variableValue('clock.playing') ?? 1) !== 0);
	const heads = $derived(playheadsOf(m));
	/** A resting head's sweep: the column it crosses and the seconds it takes, from the arrival
	 * that made the element; null with no beat to sweep to. The browser animates it. */
	const sweep = (h: (typeof heads)[number]): { left: number; run: number; seconds: number } | null => {
		const s = m.states[h.state];
		const i = order.indexOf(h.state);
		// A range is drawn by the machine, so the beat it gives is not known here: no sweep.
		if (h.flying || !s || typeof s.interval !== 'number' || !(s.interval > 0) || i < 0) return null;
		return { left: lefts[i], run: cols[i], seconds: s.interval };
	};

	// ---- the popovers: a cell's value, a row's attribute.
	type Pick = { kind: 'cell'; attr: string; state: string } | { kind: 'attribute'; attr: string };
	let pick = $state<{ what: Pick; anchor: HTMLElement } | null>(null);
	const show = (what: Pick, e: Event): void => {
		pick = { what, anchor: (e.currentTarget as HTMLElement).closest('[data-anchor]') ?? (e.currentTarget as HTMLElement) };
	};
	/** The states an edit at `state` reaches: every selected one when `state` is among them. */
	const cellTargets = (state: string): string[] => (selected.includes(state) ? selected : [state]);
	const editCell = (state: string, attr: string, patch: Record<string, unknown>): void => void editEach(name, cellTargets(state), patch);
	const envelopeOf = (state: string, attr: string): number[] | null => m.states[state]?.envelopes?.[attr] ?? null;
	/** A cell's source: an expression in the value's place, set with the value where the state
	 * sets none; constant, the value alone again. */
	function sourceCell(state: string, attr: string, source: SourcePatch): void {
		const text = source.mode === 'constant' ? '' : source.expression;
		if (text == null) return;
		void history().attempt('machine state edit', async (step) => {
			for (const t of cellTargets(state)) {
				const values = text && !isSet(t, attr) ? { values: { [attr]: valueOf(t, attr) } } : {};
				await g.op('machine state edit', { machine: name, name: t, ...values, value_expressions: { [attr]: text } }, step);
			}
		});
	}
	// The pick follows the document: a state or an attribute gone takes its popover with it, in
	// the same render — a cell's popover reads its attribute's default.
	const live = $derived.by(() => {
		const w = pick?.what;
		if (!w) return null;
		const gone =
			(w.kind === 'cell' && (!(w.state in m.states) || !(w.attr in m.attributes))) ||
			(w.kind === 'attribute' && !(w.attr in m.attributes));
		return gone ? null : pick;
	});
	// And it stays gone: a thing of the same name born later does not bring the popover back.
	$effect(() => {
		if (pick && !live) pick = null;
	});

	// ---- a new attribute, named at the foot: set in the selected states, as ONE step.
	let fresh = $state('');
	const creatable = $derived(isValidIdentifier(fresh.trim()) && !Object.values(m.attributes).some((a) => a.name === fresh.trim()));
	async function createAttribute(): Promise<void> {
		const attr = fresh.trim();
		if (!creatable) return;
		await history().attempt(`Add attribute ${attr}`, async (step) => {
			await g.op('machine attribute add', { machine: name, name: attr, value: FACES[0].born, kind: FACES[0].kind }, step);
			for (const id of selected) await g.op('machine state edit', { machine: name, name: id, values: { [attr]: FACES[0].born } }, step);
			fresh = '';
		}, 'Add attribute');
	}
	// ---- a new state, at the score's end: after the last column, a transition from it.
	async function appendState(): Promise<void> {
		const last = order[order.length - 1];
		await history().attempt('Add state', async (step) => {
			const r = await g.op<{ id: string }>('machine state add', { machine: name }, step);
			if (last) await g.op('machine transition add', { machine: name, from: last, to: r.id }, step);
			sel.setSelection(panelId, [r.id], []);
		});
	}

	// ---- the playheads: listed under the rows; a new one starts in the selected state, or the first.
	const call = (op: MachineOp, payload: Record<string, unknown>): void => void machineOp(name, op, payload);
	const stateNames = $derived(Object.fromEntries(order.map((id) => [id, m.states[id].name])));
</script>

{#snippet cell(attr: string, state: string)}
	{@const a = m.attributes[attr]}
	{@const face = faceOf(a)}
	{@const v = valueOf(state, attr)}
	{@const set = isSet(state, attr)}
	{@const env = envelopeOf(state, attr)}
	{@const expr = expressionOf(state, attr)}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class={`cell face-${face}`} class:unset={!set} class:paintable={paintable(a) && expr === null} bind:this={cells[key(attr, state)]} data-anchor
		data-testid={`cell-${a.name}-${m.states[state].name}`} data-set={set} data-envelope={env !== null} data-source={expr === null ? 'constant' : 'expression'}
		title={set ? `${m.states[state].name}.${a.name} = ${expr ?? brief(v)}` : `${m.states[state].name} does not set ${a.name}: a playhead entering keeps what it holds`}
		onpointerdown={(e) => paintDown(e, attr)} onpointermove={paintAt} onpointerup={paintUp} onpointercancel={paintUp}>
		<!-- A state that does not set the attribute shows an empty box; an expression shows its text. -->
		{#if expr !== null}
			<div class="text expr" data-testid="cell-expression">{expr}</div>
		{:else if set}
		{#if face === 'number' || face === 'toggle' || face === 'select'}
			<div class="fill" style={`height: ${(fractionOf(a, v) ?? 0) * 100}%`}></div>
		{:else if face === 'vector'}
			<div class="bars">
				{#each (v as number[]) as _, i (i)}
					<div class="bar"><div class="fill" style={`height: ${(fractionOf(a, v, i) ?? 0) * 100}%`}></div></div>
				{/each}
			</div>
		{:else if face === 'color'}
			<div class="ink" style={`background: ${colorCss(v as number[])}`}></div>
		{:else if face === 'envelope'}
			<EnvelopeShape class="shape" value={v as number[]} />
		{/if}
		{#if face === 'text'}
			<div class="text" data-testid="cell-text">{String(v)}</div>
		{:else}
			<span class="readout" data-testid="cell-readout">{brief(v)}</span>
		{/if}
		{/if}
		{#if env}
			<span class="env" title="Plays an envelope on arrival">adsr</span>
		{/if}
		<span class="cog" onpointerdown={(e) => e.stopPropagation()}>
			<button type="button" class="cog-btn" aria-label={`${m.states[state].name} ${a.name} settings`} title="The value with its own widget, its envelope, and unset" data-testid="cell-settings"
				onclick={(e) => show({ kind: 'cell', attr, state }, e)}><Icon name="settings" /></button>
		</span>
	</div>
{/snippet}

<div class="score thin-scrollbar" data-testid="machine-inspector" data-count={selected.length} data-open={subject.open.join(' ')} data-order={order.map((s) => m.states[s].name).join(' ')} bind:clientWidth={scoreW}>
	{#if order.length === 0}
		<div class="empty">
			<EmptyState>
				{#snippet title()}No states yet{/snippet}
				{#snippet hint()}Double-click the canvas, or add one here.{/snippet}
			</EmptyState>
			<Button size="sm" data-testid="score-add-state" onclick={() => void appendState()}><Icon name="plus" />state</Button>
		</div>
	{:else}
		<div class="sheet" style={`width: ${SCORE.gutter + total + SCORE.add}px; --gutter: ${SCORE.gutter}px; --add: ${SCORE.add}px`}>
			<!-- The head: each state's name, beat and decision, its dots, and its edge. -->
			<div class="line head-line" style={`height: ${SCORE.head}px`}>
				<div class="gutter head-gutter"><span class="muted">states</span></div>
				{#each order as state, i (state)}
					{@const s = m.states[state]}
					<!-- svelte-ignore a11y_no_static_element_interactions -->
					<div class="head" class:selected={selected.includes(state)} class:lit={lit(state)} class:bold={bold(i)} style={`width: ${cols[i]}px`} data-anchor
						data-testid={`column-${s.name}`} data-selected={selected.includes(state)}
						onpointerenter={() => hover.overState(name, state)} onpointerleave={() => hover.clear()}>
						<button type="button" class="pick" title="Select the state, which opens its settings; shift adds it to the selection" data-testid="column-pick" onclick={(e) => pickState(e, state)}>
							<span class="name">{s.name}</span>
							<span class="facts">{beat(s)} · {MODE[s.mode]}</span>
						</button>
						<span class="dots">
							{#each heads.filter((h) => h.state === state) as h (h.id)}
								<span class="dot" class:flying={h.flying} style={`background: ${h.color}`} title={h.p} data-testid="score-dot" data-playhead={h.p} data-flying={h.flying}></span>
							{/each}
						</span>
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<span class="edge" title="Drag: the state's interval" data-testid="column-edge" onpointerdown={(e) => resizeDown(e, i)}></span>
					</div>
				{/each}
				<div class="add-col">
					<IconButton variant="ghost" size="sm" label="Add a state" title="Add a state after the last column, with a transition from it" data-testid="score-add-state" onclick={() => void appendState()}><Icon name="plus" /></IconButton>
				</div>
			</div>
			<!-- The rows: one per attribute, its head in the gutter and a cell per column. -->
			{#each attrs as attr (attr)}
				{@const a = m.attributes[attr]}
				<div class="line row-line" style={`height: ${SCORE.row}px`} data-testid={`row-${a.name}`}>
					<!-- The row's head is one button: the attribute's kind, name and curve, and its settings. -->
					<button type="button" class="gutter row-gutter" data-anchor aria-label={`${a.name} definition`} title={`${a.name}, a ${faceOf(a)}: its name, kind, range, default and curve, for every state`}
						data-testid="row-settings" data-face={faceOf(a)} onclick={(e) => show({ kind: 'attribute', attr }, e)}>
						<span class="row-kind"><Icon name={faceIcon(faceOf(a))} /></span>
						<span class="row-name">{a.name}</span>
						<svg class="curve-glyph" viewBox="-1 -1 26 18" aria-hidden="true"><path d={curvePath(a.curve, 24, 16, 24)} vector-effect="non-scaling-stroke" /></svg>
					</button>
					{#each order as state, i (state)}
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div class="col" class:selected={selected.includes(state)} class:lit={lit(state)} class:bold={bold(i)} style={`width: ${cols[i]}px`}
							onpointerenter={() => hover.overState(name, state)} onpointerleave={() => hover.clear()}>
							{@render cell(attr, state)}
						</div>
					{/each}
				</div>
			{/each}
			<!-- The foot: a new attribute, named. -->
			<div class="line foot-line">
				<div class="gutter foot-gutter">
					<TextInput class="fresh" inputmode="search" placeholder="attribute…" aria-label="New attribute" data-testid="attribute-name-new"
						value={fresh} onInput={(v) => (fresh = v)} onChange={(v) => { fresh = v; void createAttribute(); }} />
					<IconButton variant="ghost" size="sm" label="Add the attribute" title="Add an attribute of that name, set in the selected states" disabled={!creatable}
						data-testid="attribute-create" onclick={() => void createAttribute()}><Icon name="plus" /></IconButton>
				</div>
			</div>
			<!-- The settings of the selection, a section each: a form per selected state, then a form
			     per transition that is selected or joins one of those states. -->
			{#if settled.length > 0}
				<section class="settings thin-scrollbar" style={`width: ${scoreW}px; --rows: 7`} data-testid="machine-states">
					{#each settled as id (id)}
						<StateForm {name} {m} {id} />
					{/each}
				</section>
			{/if}
			{#if opened.length > 0}
				<section class="settings thin-scrollbar" style={`width: ${scoreW}px; --rows: 5`} data-testid="machine-transitions">
					{#each opened as id (id)}
						<TransitionForm {name} {m} {id} />
					{/each}
				</section>
			{/if}
			<!-- The playheads: as wide as the pane, and held in place while the columns scroll. -->
			<section class="playheads" style={`width: ${scoreW}px`} data-testid="machine-playheads">
				<header>
					<span class="muted">playheads</span>
					<IconButton variant="ghost" size="sm" label="Add a playhead" title="Add a playhead: it starts in the selected state, or in the first column" data-testid="machine-add-playhead"
						onclick={() => call('machine playhead add', { start: selected[0] ?? order[0], color: dotColor('', heads.length) })}><Icon name="plus" /></IconButton>
				</header>
				{#each heads as h (h.id)}
					<div class="playhead" data-testid={`playhead-${h.p}`}>
						<span class="swatch"><ColorPicker value={parseHex(h.color) ?? [0, 0, 0, 1]} aria-label={`${h.p} colour`} onChange={(rgba) => call('machine playhead edit', { name: h.id, color: hexOf(rgba.slice(0, 3)) })} /></span>
						<span class="playhead-name"><RenameField value={h.p} valid={isValidIdentifier} label="Playhead name" testid="playhead-name" onRename={(to) => call('machine playhead edit', { name: h.id, to })} /></span>
						<span class="muted" title="Where it is now, or is moving to">{h.flying ? 'to' : 'in'} <span class="mono now" data-testid="playhead-state" data-flying={h.flying}>{m.states[h.state]?.name}</span></span>
						<!-- With no state there is no start: the first state made is it. -->
						{#if order.length > 0}
							<span class="muted" title="Where a reset and a load put it">starts</span>
							<Select data-testid="playhead-start" aria-label="start state" density="chrome" value={m.playheads[h.id].start} options={order} labels={stateNames} onChange={(v) => call('machine playhead edit', { name: h.id, start: v })} />
						{/if}
						<IconButton variant="ghost" size="sm" label={`Remove ${h.p}`} title="Remove the playhead and its variables" data-testid="playhead-remove" onclick={() => call('machine playhead remove', { name: h.id })}><Icon name="x" /></IconButton>
					</div>
				{:else}
					<div class="muted">None: add one to play the machine.</div>
				{/each}
			</section>
			<!-- The sweeps: a line per resting playhead, over the rows of its column. -->
			<div class="sweeps" style={`left: ${SCORE.gutter}px; top: ${SCORE.head}px; height: ${attrs.length * SCORE.row}px`}>
				{#each heads as h (h.id)}
					{@const s = sweep(h)}
					{#if s}
						{#key `${h.state} ${h.arrived}`}
							<div class="sweep" data-testid="score-sweep" data-playhead={h.p}
								style={`left: ${s.left}px; --run: ${s.run}px; animation-duration: ${s.seconds}s; animation-play-state: ${playing ? 'running' : 'paused'}; background: ${h.color}`}></div>
						{/key}
					{/if}
				{/each}
			</div>
		</div>
	{/if}
</div>

{#if live}
	{@const w = live.what}
	<Popover anchor={live.anchor} open onDismiss={() => (pick = null)} flip role="dialog" aria-label="settings" style="--popover-min-width: 18rem; --popover-max-width: 24rem" data-testid="score-popover" data-kind={w.kind}>
		<div class="pop">
			{#if w.kind === 'cell'}
				{@const a = m.attributes[w.attr]}
				{@const targets = cellTargets(w.state)}
				{@const v = valueOf(w.state, w.attr)}
				{@const env = envelopeOf(w.state, w.attr)}
				<div class="pop-head">
					<span class="mono">{targets.length > 1 ? `${targets.length} states` : m.states[w.state].name}</span>
					<span class="muted">·</span>
					<span class="mono">{a.name}</span>
					<Button variant="ghost" size="sm" title="Unset: a playhead entering keeps what it holds" disabled={!isSet(w.state, w.attr)} data-testid="cell-unset"
						onclick={() => editCell(w.state, w.attr, { values: { [w.attr]: null } })}>unset</Button>
				</div>
				{@const expr = expressionOf(w.state, w.attr)}
				<ParamField paramName={a.name} machine={name} viewKey={`${name}/cell/${w.attr}`} open onToggle={() => {}}
					descriptor={expr === null ? descriptorFor(a, v) : { ...descriptorFor(a, v), mode: 'expression', expression: expr }}
					onSetSource={(source) => sourceCell(w.state, w.attr, source)}
					onCommit={(x) => editCell(w.state, w.attr, { values: { [w.attr]: literalOf(x) } })}
					onPreview={(x) => targets.forEach((t) => g.previewState(name, t, { values: { [w.attr]: x } }))} />
				{#if a.kind.type === 'num'}
					<FieldGrid>
						<Field label="envelope" doc="On arrival the value plays an attack, decay, sustain and release" row>
							<Toggle value={env !== null} disabled={!isSet(w.state, w.attr)} aria-label="envelope" data-testid="state-envelope"
								onChange={(on) => editCell(w.state, w.attr, { envelopes: { [w.attr]: on ? ENVELOPE_BORN : null } })} />
						</Field>
					</FieldGrid>
					{#if env}
						<ParamField paramName={`${a.name} envelope`} label="shape" descriptor={envelopeDescriptor(env)} viewKey={`${name}/cell/${w.attr}/envelope`}
							data-testid="state-attribute-envelope"
							onCommit={(x) => editCell(w.state, w.attr, { envelopes: { [w.attr]: x } })}
							onPreview={(x) => targets.forEach((t) => g.previewState(name, t, { envelopes: { [w.attr]: x as number[] } }))} />
					{/if}
				{/if}
			{:else}
				<AttributeForm {name} attr={w.attr} a={m.attributes[w.attr]} />
			{/if}
		</div>
	</Popover>
{/if}

<style>
	.score {
		position: relative;
		flex: 1;
		min-width: 0;
		min-height: 0;
		overflow: auto;
		background: var(--surface-1);
		font-size: var(--fs-small);
		user-select: none;
	}
	.empty {
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: var(--space-4);
		padding: var(--space-8);
	}
	.sheet {
		position: relative;
		display: flex;
		flex-direction: column;
	}
	.line {
		display: flex;
		align-items: stretch;
		flex: 0 0 auto;
	}
	/* The gutter holds a line's head and stays put while the columns scroll under it. */
	.gutter {
		position: sticky;
		left: 0;
		z-index: 2;
		flex: 0 0 auto;
		display: flex;
		align-items: center;
		gap: var(--space-2);
		width: var(--gutter);
		box-sizing: border-box;
		padding: 0 var(--space-3);
		background: var(--surface-1);
		border-right: 1px solid var(--border);
	}
	.head-line,
	.row-line {
		border-bottom: 1px solid var(--border);
	}
	.foot-line {
		height: var(--hit);
	}
	.foot-gutter {
		width: calc(var(--gutter) + 6rem);
		border-right: none;
	}
	.foot-gutter > :global(.fresh) {
		flex: 1 1 auto;
		min-width: 0;
	}
	.muted {
		color: var(--text-muted);
	}
	.mono {
		font-family: var(--font-mono);
	}
	/* A column's head: the name over its facts, the dots at its top edge, and the edge that drags
	   its interval. */
	.head,
	.col {
		position: relative;
		flex: 0 0 auto;
		box-sizing: border-box;
		border-right: 1px solid var(--border);
		transition: background var(--dur-fast) var(--ease);
	}
	.head.bold,
	.col.bold {
		border-right: 3px solid var(--border-strong);
	}
	.head.lit,
	.col.lit {
		background: var(--hover-fill);
	}
	.head.selected,
	.col.selected {
		background: var(--accent-fill);
	}
	.head.selected {
		box-shadow: inset 0 2px 0 var(--accent);
	}
	.pick {
		display: flex;
		flex-direction: column;
		justify-content: center;
		gap: var(--space-1);
		width: 100%;
		height: 100%;
		padding: 0 var(--space-3);
		border: 0;
		background: none;
		color: var(--text);
		font: inherit;
		text-align: left;
		cursor: pointer;
	}
	.pick:focus-visible {
		outline: var(--focus-width) solid var(--focus-ink);
		outline-offset: -2px;
	}
	.name {
		font-family: var(--font-mono);
		font-weight: 600;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.facts {
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		font-variant-numeric: tabular-nums;
		color: var(--text-muted);
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.dots {
		position: absolute;
		top: 3px;
		left: var(--space-3);
		display: flex;
		gap: var(--space-1);
		pointer-events: none;
	}
	.dot {
		width: 9px;
		height: 9px;
		border-radius: 50%;
	}
	.dot.flying {
		opacity: 0.5;
	}
	/* A cog in the corner, small enough that a column's or a cell's middle is never under it. Its
	   button is native, not `IconButton`: that one takes the hit floor under a finger, which is
	   wider than the corner a cell has for it. */
	.cog {
		position: absolute;
		right: 2px;
		bottom: 2px;
		opacity: 0;
		transition: opacity var(--dur-fast) var(--ease);
	}
	.cog-btn {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: var(--chrome-control-h);
		height: var(--chrome-control-h);
		padding: 0;
		border: 0;
		border-radius: var(--radius-sm);
		background: var(--surface-2);
		color: var(--text-dim);
		cursor: pointer;
	}
	.cog-btn:hover {
		color: var(--text);
		background: var(--surface-3);
	}
	.cog-btn:focus-visible {
		outline: var(--focus-width) solid var(--focus-ink);
	}
	.cell:hover .cog,
	.cog:focus-within {
		opacity: 1;
	}
	.edge {
		position: absolute;
		top: 0;
		bottom: 0;
		right: -4px;
		width: 8px;
		cursor: col-resize;
		touch-action: none;
		z-index: 1;
	}
	.add-col {
		flex: 0 0 var(--add);
		display: flex;
		align-items: center;
		justify-content: center;
	}
	.row-gutter {
		appearance: none;
		border-width: 0 1px 0 0;
		font: inherit;
		color: inherit;
		text-align: start;
		cursor: pointer;
	}
	.row-gutter:hover {
		background: var(--surface-2);
	}
	.row-gutter:focus-visible {
		outline: var(--focus-width) solid var(--focus-ink);
		outline-offset: calc(-1 * var(--focus-width));
	}
	.row-kind {
		flex: 0 0 auto;
		display: flex;
		color: var(--text-muted);
	}
	.row-name {
		flex: 1 1 auto;
		min-width: 0;
		font-family: var(--font-mono);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.curve-glyph {
		flex: 0 0 auto;
		width: 1.4em;
		height: 1em;
		fill: none;
		stroke: var(--text-muted);
		stroke-width: 1.5;
	}
	/* A cell: the fill from the bottom is the value's height, the readout rides its top, a text
	   wraps and scrolls in it, and a cog waits in its corner. */
	.cell {
		position: relative;
		width: 100%;
		height: 100%;
		overflow: hidden;
		touch-action: none;
	}
	.cell.paintable {
		cursor: ns-resize;
	}
	.cell.unset {
		opacity: 0.45;
	}
	.fill {
		position: absolute;
		left: 0;
		right: 0;
		bottom: 0;
		background: var(--accent-fill);
		border-top: 2px solid var(--accent);
		pointer-events: none;
	}
	.bars {
		position: absolute;
		inset: 0;
		display: flex;
		gap: 1px;
	}
	.bar {
		position: relative;
		flex: 1 1 0;
	}
	.ink {
		position: absolute;
		inset: var(--space-2);
		border-radius: var(--radius-sm);
		border: 1px solid var(--border);
	}
	.cell > :global(.shape) {
		position: absolute;
		inset: var(--space-2);
		width: calc(100% - 2 * var(--space-2));
		height: calc(100% - 2 * var(--space-2));
	}
	.readout {
		position: absolute;
		top: 2px;
		left: var(--space-2);
		right: 2.4em;
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		font-variant-numeric: tabular-nums;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		pointer-events: none;
	}
	.text {
		position: absolute;
		inset: var(--space-2);
		overflow: auto;
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		user-select: text;
	}
	.text.expr {
		color: var(--accent);
		user-select: none;
		pointer-events: none;
	}
	.env {
		position: absolute;
		top: 2px;
		right: var(--space-2);
		padding: 0 var(--space-1);
		border-radius: var(--radius-sm);
		background: var(--accent);
		color: var(--on-accent);
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		line-height: 1.4;
		pointer-events: none;
	}
	/* A settings section: a column per form. The forms share the pane's width and shrink to a
	   least width, past which the section scrolls. A form takes the rows as a subgrid. */
	.settings {
		position: sticky;
		left: 0;
		box-sizing: border-box;
		display: grid;
		grid-auto-flow: column;
		grid-auto-columns: minmax(23rem, 1fr);
		grid-template-rows: repeat(var(--rows), auto);
		gap: var(--space-3) 0;
		padding: var(--space-3) 0;
		overflow-x: auto;
		border-top: 1px solid var(--border-strong);
		user-select: text;
	}
	.settings > :global(*) {
		box-sizing: border-box;
		padding: 0 var(--space-4);
	}
	.settings > :global(* + *) {
		border-left: 1px solid var(--border);
	}
	/* The form of what the pointer rests on, here or on the canvas, as its column is lit. */
	.settings > :global(.lit) {
		background: var(--hover-fill);
		box-shadow: inset 0 2px 0 var(--accent-muted);
	}
	.playheads {
		position: sticky;
		left: 0;
		box-sizing: border-box;
		display: flex;
		flex-direction: column;
		gap: var(--space-1);
		padding: var(--space-2) var(--space-3);
		border-top: 1px solid var(--border-strong);
	}
	.playheads header {
		display: flex;
		align-items: center;
		justify-content: space-between;
		min-height: var(--chrome-control-h);
	}
	.playhead {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: var(--space-3);
		min-height: var(--hit);
	}
	.swatch {
		display: inline-flex;
		width: var(--chrome-control-h);
	}
	.playhead-name {
		flex: 1 1 4rem;
		min-width: 0;
	}
	.now {
		color: var(--text);
	}
	.sweeps {
		position: absolute;
		pointer-events: none;
	}
	.sweep {
		position: absolute;
		top: 0;
		bottom: 0;
		width: 2px;
		opacity: 0.8;
		animation: sweep linear forwards;
	}
	@keyframes sweep {
		to {
			transform: translateX(var(--run));
		}
	}
	/* The popovers: a form on the pane's step, the inspector's field rows. */
	.pop {
		display: flex;
		flex-direction: column;
		gap: var(--space-3);
		width: 22rem;
		max-width: 100%;
	}
	.pop-head {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		min-height: var(--chrome-control-h);
		font-weight: 600;
	}
	.pop-head > :global(button:last-child) {
		margin-left: auto;
	}
	@media (hover: none) and (pointer: coarse) {
		.cog {
			opacity: 1;
		}
	}
</style>
