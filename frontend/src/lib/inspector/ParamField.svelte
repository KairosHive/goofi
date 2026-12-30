<!-- One param row, every part of it named by `rowPlan`: the face control, disabled when a source
     drives it, and the open region with the list or the entries, the source editor and the foot.
     A row with no descriptor has no face: its label and `more` alone, as a transition's row is.
     A row that takes a source owns its menu, its hover keys and its drops, wherever it is drawn. -->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import type { ParamDescriptor, ParamMode, SourcePatch } from '#lib/api/types.ts';
	import {
		Field,
		Slider,
		ColorPicker,
		EnvelopePanel,
		NumberInput,
		Toggle,
		Select,
		RefreshSelect,
		TextInput,
		Button,
		Icon,
		IconButton,
		Segmented,
		ContextMenu
	} from '#lib/ui/index.ts';
	import { createLongPress, type MenuItem } from 'panelty';
	import { isTextEditingTarget } from '#lib/ui/textEditing.ts';
	import { ui } from '#lib/stores/ui.svelte.ts';
	import { graph } from '#lib/stores/graph.svelte.ts';
	import { selection } from '#lib/stores/selection.svelte.ts';
	import { drag, dropTarget, takes, type DragSource, type DragTag, type DropTargetOptions } from '#lib/drag/index.ts';
	import { stepOf } from '#lib/ui/knob.ts';
	import { elementName as nameOf, isList, isNumeric, rowPlan, type RowPlan } from './controlKind';
	import { numValue, numValues } from '#lib/api/types.ts';
	import { numbersOf } from '#lib/ui/index.ts';
	import { modeSegments, sourceForMode } from './paramSeed';
	import ExprEditor from './expr/ExprEditor.svelte';
	import MidiLearn from './MidiLearn.svelte';

	let {
		paramName,
		label = paramName,
		descriptor,
		note,
		more,
		open: opened,
		onToggle,
		onCommit,
		onPreview,
		onSetSource,
		onCommitElement,
		onSetElementSource,
		onRefresh,
		onPulse,
		onReset,
		triggers = false,
		refreshing = false,
		selfName,
		machine,
		accept,
		viewKey = '',
		...rest
	}: HTMLAttributes<HTMLDivElement> & {
		paramName: string;
		/** What the row is called; a slot of a list wears its name inside the section. */
		label?: string;
		/** The value the row shows and edits; absent, the row has no face. */
		descriptor?: ParamDescriptor;
		/** A muted note after the face: what the row sums up. */
		note?: string;
		/** What the open row shows besides the descriptor's own parts. */
		more?: Snippet;
		/** Whether the row is open, where the parent owns that with `onToggle`; else the row does. */
		open?: boolean;
		onToggle?: () => void;
		onCommit: (value: unknown) => unknown;
		/** A step of a drag on the value, ahead of its commit. */
		onPreview?: (value: number | number[]) => unknown;
		/** Absent on a literal row — a machine attribute's value — with no source to pick, trigger or learn. */
		onSetSource?: (source: SourcePatch) => void;
		/** One element of a vector: its literal into its dimension, and its own source. */
		onCommitElement?: (index: number, value: number) => unknown;
		onSetElementSource?: (index: number, source: SourcePatch) => void;
		onRefresh?: () => void;
		onPulse?: () => void;
		/** Put the value back where it started: what the `r` key asks for. */
		onReset?: () => void;
		refreshing?: boolean;
		/** The row's node runs when something asks it to, so the foot offers this param as a cause. */
		triggers?: boolean;
		/** The node's display name, handed to the expression editor as `me`. */
		selfName?: string;
		/** The machine whose setting this row is: its expression reads the machine's own scope. */
		machine?: string;
		/** An exception to what the row takes by its type, such as the node it belongs to. */
		accept?: (source: DragSource) => boolean;
		/** `uid/group/name`, under which a colour's view (picker or vector) is remembered. */
		viewKey?: string;
	} = $props();

	const learnId = $props.id();
	const uiStore = ui();
	let row = $state<HTMLDivElement>();
	const engine = drag();
	let ownOpen = $state(false);
	const open = $derived(onToggle ? opened === true : ownOpen);
	function toggle(): void {
		if (onToggle) onToggle();
		else ownOpen = !ownOpen;
	}

	/** A row with nothing of its own to show. */
	const NONE: Omit<RowPlan, 'face'> & { face: null } = { face: null, viewSwitch: false, individual: false, disabled: false, list: false, elements: false, source: false, foot: false };
	/** Every part the row shows, from the descriptor and the reader's view; see `rowPlan`. */
	const plan = $derived(descriptor ? rowPlan(descriptor, { individual: uiStore.paramView[viewKey] === 'individual', sources: onSetSource !== undefined, entrySources: onSetElementSource !== undefined }) : NONE);
	/** The form the row takes a dropped value in: a text, one number, or a list for a whole vector. */
	const tag = $derived<DragTag>(descriptor?.type === 'string' ? 'text' : descriptor && isList(descriptor) ? 'list' : 'number');
	/** What lands a dropped value's expression: the whole's source, or one entry's. */
	const lands = (set: (source: SourcePatch) => void): DropTargetOptions['onDrop'] => async ({ source, tag, at }) => {
		const expression = await source.expression?.(tag, at);
		if (expression) set({ expression });
	};
	/** The row is one target while it has one source; opened as entries, each entry is its own. */
	const target = $derived<DropTargetOptions | null>(
		!onSetSource || !descriptor || plan.elements ? null : { tags: [tag], accept, onDrop: lands((s) => onSetSource?.(s)) }
	);
	const armed = $derived(target !== null && engine.source !== null && takes(target, engine.source) !== null);
	const over = $derived(row !== undefined && engine.isOver(row));
	/** Entry `i` as a target of one number, on the face (`face`) or on its open row (`row`). */
	const entryId = (i: number, where: 'face' | 'row'): string => `${learnId}:${where}:${i}`;
	const entryTarget = (i: number, where: 'face' | 'row'): DropTargetOptions | null =>
		plan.elements ? { id: entryId(i, where), tags: ['number'], accept, onDrop: lands((s) => onSetElementSource?.(i, s)) } : null;

	/** Whether the label has anything to open. */
	const openable = $derived(plan.list || plan.elements || plan.source || plan.foot || more !== undefined);
	const dims = $derived(descriptor && isNumeric(descriptor) ? numValues(descriptor).length : 1);
	/** Each element's own source, which an entry row shows beside its number. */
	const elements = $derived(descriptor?.elements ?? []);
	const elementDisabled = (i: number): boolean => driven || (elements[i]?.mode ?? 'constant') !== 'constant';

	const elementName = (i: number): string => (descriptor ? nameOf(descriptor, i) : String(i));
	function chooseElement(i: number, mode: ParamMode): void {
		const el = elements[i];
		if (!el || mode === el.mode) return;
		const seed = { ...descriptor, value: numValues(num!)[i], expression: el.expression } as ParamDescriptor;
		onSetElementSource?.(i, sourceForMode(seed, mode));
	}

	// `step` uses the declared bounds, so the arrow keys move in rungs that fit the range.
	const num = $derived(descriptor && isNumeric(descriptor) ? descriptor : null);
	const step = $derived(num ? (num.int ? 1 : stepOf(num.vmin, num.vmax)) : 1);
	/** The vector with one dimension replaced, which is what a dimension's control commits. */
	const withDim = (i: number, v: number): number[] => numValues(num!).map((held, k) => (k === i ? v : held));

	const options = $derived(descriptor?.type === 'string' ? (descriptor.options ?? []) : []);

	const driven = $derived(descriptor !== undefined && descriptor.mode !== 'constant');
	/** Whether a move of the param runs its node, and what a move of it is called. */
	const runs = $derived(descriptor?.trigger === true);
	const moves = $derived(descriptor?.type === 'pulse' ? 'fires' : 'moves');

	const MODE_TITLE: Record<ParamMode, string> = {
		constant: 'a value set here by hand, unchanging until you edit it',
		expression: "a bare nd('node'), vars.group.element or sm('playhead').x copied as it comes, or Python over them"
	};

	function choose(mode: ParamMode): void {
		if (descriptor && mode !== descriptor.mode) onSetSource?.(sourceForMode(descriptor, mode));
	}

	const g = graph();
	function modulate(kind: 'lfo' | 'nse'): void {
		onSetSource?.({ expression: `${kind}(freq=${0.01 + Math.random() * 0.19})` });
	}
	/** The expression the app-wide pick gives this row, or null where the row may not take it. */
	function pickedSource(d: ParamDescriptor): SourcePatch | null {
		const pick = selection().reference;
		if (!pick) return null;
		if ('variable' in pick) {
			const held = g.variables.some((v) => v.name === pick.variable) && (accept?.({ key: pick.variable, tags: [tag] }) ?? true);
			return held ? { expression: `vars.${pick.variable}` } : null;
		}
		const expression = (accept?.({ key: pick.node, tags: ['node'] }) ?? true) ? g.readFor(pick.node, d.type, pick.slot) : null;
		return expression ? { expression } : null;
	}
	/** The row's menu, from a right click or a held touch: LFO and Noise on a numeric row, and the pick. */
	function menuItems(): MenuItem[] {
		if (!descriptor || !onSetSource) return [];
		const items: MenuItem[] = isNumeric(descriptor)
			? [
					{ label: 'LFO', action: () => modulate('lfo') },
					{ label: 'Noise', action: () => modulate('nse') }
				]
			: [];
		const source = pickedSource(descriptor);
		if (source) items.push({ label: `Reference selection: ${source.expression}`, icon: 'circle-dot', action: () => onSetSource(source) });
		return items;
	}
	let menu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
	function openMenu(x: number, y: number): boolean {
		const items = menuItems();
		if (items.length) menu = { x, y, items };
		return items.length > 0;
	}
	// One hold for the row: movement cancels it, and the click its release fires is swallowed.
	let held = false;
	const press = createLongPress((at) => {
		held = true;
		openMenu(at.clientX, at.clientY);
	});

	/** The hover keys: c and e pick the source, l and n modulate, x draws a value, r resets. They
	 * act on the row under the pointer, or failing that the one holding the focus. */
	function onKey(event: KeyboardEvent): void {
		const d = descriptor;
		if (!onSetSource || !d || !row || menu) return;
		if (event.defaultPrevented || event.repeat || event.ctrlKey || event.metaKey || event.altKey || event.shiftKey || event.isComposing) return;
		const key = event.key;
		if (!['l', 'n', 'r', 'x', 'c', 'e'].includes(key) || isTextEditingTarget(event.target)) return;
		const hovered = row.matches(':hover') && !row.querySelector('.pf-param:hover');
		const focused = (event.target as Element | null)?.closest?.('.pf-param') === row && !document.querySelector('.pf-param:hover');
		if (!hovered && !focused) return;
		if (key === 'c' || key === 'e') {
			event.preventDefault();
			choose(key === 'c' ? 'constant' : 'expression');
		} else if (key === 'r') {
			if (d.type === 'pulse' || !onReset) return;
			event.preventDefault();
			onReset();
		} else if (!isNumeric(d)) {
			return;
		} else if (key === 'x') {
			const min = d.int ? Math.ceil(d.vmin) : d.vmin;
			const max = d.int ? Math.floor(d.vmax) : d.vmax;
			if (!Number.isFinite(min) || !Number.isFinite(max) || min > max) return;
			event.preventDefault();
			const draw = (): number => {
				const fraction = Math.random();
				return d.int ? Math.min(max, min + Math.floor(fraction * (max - min + 1))) : min * (1 - fraction) + max * fraction;
			};
			onCommit(Array.isArray(d.value) ? d.value.map(draw) : draw());
		} else {
			event.preventDefault();
			modulate(key === 'l' ? 'lfo' : 'nse');
		}
	}
</script>

<svelte:window onkeydown={onKey} />

<ContextMenu bind:menu />

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
	class="pf-param"
	bind:this={row}
	use:dropTarget={target}
	class:armed
	class:over
	class:open
	{...rest}
	oncontextmenu={(e) => {
		if (!openMenu(e.clientX, e.clientY)) return;
		e.preventDefault();
		e.stopPropagation();
	}}
	onpointerdown={(e) => {
		held = false;
		if (e.pointerType !== 'mouse' && menuItems().length) press.start(e);
	}}
	onpointermove={press.move}
	onpointerup={press.cancel}
	onpointercancel={press.cancel}
	onclickcapture={(e) => {
		if (!held) return;
		held = false;
		e.preventDefault();
		e.stopPropagation();
	}}
>
	<!-- Which face a vector wears, L or I: one list with one source (a colour's picker over it), or
	     one row per entry with a source each; an envelope's numbers, as one list or a field per
	     stage under its knobs. It sits at the row's end in both, so it stays put. -->
	{#snippet viewSwitch()}
		<Segmented
			class="pf-view"
			value={plan.individual ? 'individual' : 'list'}
			segments={[
				{ id: 'list', label: 'L', name: 'List', title: 'List — the values as one list', testid: 'param-view-list' },
				{ id: 'individual', label: 'I', name: 'Individual', title: 'Individual — one field per entry', testid: 'param-view-individual' }
			]}
			onChange={(v) => {
				if (v === 'individual') uiStore.paramView[viewKey] = 'individual';
				else delete uiStore.paramView[viewKey];
			}}
			aria-label={`${paramName} view`}
			data-testid="param-view"
		/>
	{/snippet}

	<Field
		{label}
		doc={descriptor?.doc ?? undefined}
		expanded={open}
		onExpand={openable ? toggle : undefined}
	>
		<!-- `display: contents` so the face inherits WITHOUT laying out: Field requires paired controls to
		     be its direct children, and a real box would take them out of the @container column-flip. -->
		<div class="pf-value">
			{#if !descriptor}
				<!-- No face: the note alone, where a value would sit. -->
			{:else if num && plan.face === 'color'}
				<ColorPicker
					value={numValues(num)}
					onChange={onCommit}
					onInput={onPreview}
					disabled={plan.disabled}
					title={plan.disabled && !driven ? 'An entry has a source of its own; see the individual view' : undefined}
					data-param-edit
					data-testid="param-color"
				/>
				{#if plan.viewSwitch}{@render viewSwitch()}{/if}
			{:else if num && plan.face === 'envelope'}
				<!-- The whole editor, on the row: a range that admits -1 lets the release hold. -->
				<EnvelopePanel
					class="pf-envelope"
					value={numValues(num)}
					max={num.vmax}
					hold={num.vmin < 0}
					fields={plan.individual ? 'entries' : 'list'}
					onChange={onCommit}
					onInput={onPreview}
					disabled={plan.disabled}
					label={paramName}
					data-param-edit
					data-testid="param-envelope"
				/>
				{@render viewSwitch()}
			{:else if num && plan.face === 'vector'}
				<!-- One number per dimension, sharing the row's width as the picker would; each commits
				     the whole vector. -->
				<div class="pf-vector" data-testid="param-vector">
					{#each numValues(num) as held, i (i)}
						{@const id = entryId(i, 'face')}
						<div class="pf-fill pf-entry" use:dropTarget={entryTarget(i, 'face')} class:armed={engine.takes(id) !== null} class:over={engine.isOver(id)}>
							<NumberInput
								value={held}
								onChange={(v) => onCommit(withDim(i, v))}
								{step}
								disabled={elementDisabled(i)}
								data-param-edit
								data-testid={`param-number-${i}`}
							/>
						</div>
					{/each}
				</div>
				{#if plan.viewSwitch}{@render viewSwitch()}{/if}
			{:else if num}
				<!-- SOFT bounds → Slider only; the NumberInput is UNBOUNDED (the engine does not clamp on set). -->
				{#if num.int && num.options?.length}
					<Segmented
						value={String(num.value)}
						segments={num.options.map((value) => ({ id: String(value), label: String(value) }))}
						onChange={(value) => onCommit(Number(value))}
						disabled={driven}
						data-testid="param-options"
						fill
					/>
				{:else}
				<Slider
					value={numValue(num)}
					onChange={onCommit}
					onInput={onPreview}
					min={num.vmin}
					max={num.vmax}
					{step}
					disabled={driven}
					data-testid="param-slider"
				/>
				{/if}
				<NumberInput
					value={numValue(num)}
					onChange={onCommit}
					{step}
					disabled={driven}
					data-param-edit
					data-testid="param-number"
				/>
			{:else if plan.face === 'toggle'}
				<Toggle
					value={Boolean(descriptor.value)}
					onChange={onCommit}
					disabled={driven}
					data-param-edit
					data-testid="param-toggle"
				/>
			{:else if plan.face === 'select'}
				<Select
					{options}
					value={String(descriptor.value)}
					onChange={onCommit}
					disabled={driven}
					data-param-edit
					data-testid="param-select"
				/>
			{:else if plan.face === 'refresh'}
				<RefreshSelect
					{options}
					value={String(descriptor.value)}
					onChange={onCommit}
					onRefresh={() => onRefresh?.()}
					{refreshing}
					disabled={driven}
					data-param-edit
					data-testid="param-refresh"
				/>
			{:else if plan.face === 'text'}
				<TextInput
					value={String(descriptor.value)}
					onChange={onCommit}
					disabled={driven}
					data-param-edit
					data-testid="param-text"
				/>
			{:else if plan.face === 'pulse'}
				<!-- A pulse holds no value to read out, so a driven one keeps its button: firing one by
				     hand is a request, and the source fires on its own edges. -->
				<Button class="pf-pulse" title="Fire one pulse" onclick={onPulse} data-param-edit data-testid="param-pulse">
					pulse
				</Button>
			{:else if plan.face === 'unknown'}
				<code class="unknown" data-testid="param-unknown">{JSON.stringify(descriptor.value)}</code>
			{/if}
			{#if note}<span class="pf-note" data-testid="param-note">{note}</span>{/if}
		</div>
	</Field>

	{#if open}
		<div class="pf-more" data-testid="param-more">
			{#if more}
				<div class="pf-extra">{@render more()}</div>
			{/if}
			{#if num && plan.elements}
				<!-- One row per element: its number, and a source of its own that drives that dimension. -->
				<div class="pf-elements" data-testid="param-elements">
					{#each numValues(num) as held, i (i)}
						{@const el = elements[i]}
						{@const id = entryId(i, 'row')}
						<div class="pf-element" data-testid={`param-element-${i}`} use:dropTarget={entryTarget(i, 'row')} class:armed={engine.takes(id) !== null} class:over={engine.isOver(id)}>
							<div class="pf-element-row">
								<span class="pf-element-name">{elementName(i)}</span>
								<NumberInput
									class="pf-fill"
									value={el?.value ?? held}
									onChange={(v) => onCommitElement?.(i, v)}
									{step}
									disabled={elementDisabled(i)}
									title={driven ? 'A source drives the whole list; see the list view' : undefined}
									data-param-edit
									data-testid={`param-element-number-${i}`}
								/>
								<Segmented
									value={el?.mode ?? 'constant'}
									bad={!!el?.error}
									segments={modeSegments(MODE_TITLE, (id) => `param-element-mode-${id}-${i}`)}
									onChange={(m) => chooseElement(i, m as ParamMode)}
									aria-label={`${paramName} ${elementName(i)} source`}
								/>
								<MidiLearn
									label={`${paramName} ${elementName(i)}`}
									target={`param:${learnId}:${i}`}
									onLearn={(reference, index) => onSetElementSource?.(i, { expression: `${reference}[${index}]` })}
									testid={`param-element-learn-${i}`}
								/>
							</div>
							{#if el?.mode === 'expression'}
								{@render exprField(el.expression, el.error, (expression) => onSetElementSource?.(i, { expression }), `${paramName} ${elementName(i)} expression`, `param-element-expr-${i}`)}
							{/if}
							{#if el?.error}
								{@render errorLine(el.error)}
							{/if}
						</div>
					{/each}
				</div>
			{/if}
			{#if num && plan.list}
				<!-- The whole list, typed as one: what an expression would hand the param. -->
				<TextInput
					class="pf-list"
					value={`[${numValues(num).map((v) => Number(v.toFixed(4))).join(', ')}]`}
					onChange={(text) => {
						const list = numbersOf(text, dims);
						if (list) onCommit(list);
					}}
					disabled={plan.disabled}
					spellcheck={false}
					aria-label={`${paramName} as a list`}
					data-testid="param-list"
				/>
			{/if}
			{#if plan.source && descriptor}
				<div class="src-region">
					{@render exprField(descriptor.expression, descriptor.error, (expression) => onSetSource?.({ expression }), `${paramName} expression`, 'param-expr-input')}
				</div>
			{/if}
			{#if plan.foot && descriptor}
			<Segmented
				value={descriptor.mode}
				bad={!!descriptor.error}
				segments={modeSegments(MODE_TITLE, (id) => `param-mode-${id}`)}
				onChange={(m) => choose(m as ParamMode)}
				aria-label={`${paramName} source`}
				data-testid="param-mode"
			/>
			{#if triggers}
				<span class="pf-runs" style={runs ? '--panelty-text: var(--accent)' : undefined}><IconButton variant="ghost" size="sm" aria-pressed={runs} data-testid="param-trigger"
					label={runs ? `The node runs each time ${paramName} ${moves}. Press to stop that` : `Run the node each time ${paramName} ${moves}`}
					onclick={() => onSetSource?.({ trigger: !runs })}><Icon name="play" /></IconButton></span>
			{/if}
			{#if num}
				<MidiLearn label={paramName} target={`param:${learnId}`}
					onLearn={(reference, index) => onSetSource?.({ expression: `${reference}[${index}]` })} />
			{/if}
			{/if}
		</div>
	{/if}
	<!-- Shown whether or not the source is unfolded: the value beside it is the literal standing in,
	     and a failure is not a readout. -->
	{#if driven && descriptor?.error}
		{@render errorLine(descriptor.error, 'param-source-error')}
	{/if}
</div>

{#snippet exprField(value: string | null, error: string | null, onCommit: (expression: string) => void, label: string, testid: string)}
	<ExprEditor {selfName} {machine} value={value ?? ''} {error} {onCommit} {label} placeholder="nd('oscillator0').out.data.mean()" {testid} />
{/snippet}

{#snippet errorLine(error: string, testid?: string)}
	<div class="src-error" title={error} data-testid={testid}>
		<span class="prefix"><Icon name="triangle-alert" /></span>
		<span class="msg">{error}</span>
	</div>
{/snippet}

<style>
	/* The run switch's ink while it is on, through the button's colour hook. */
	.pf-runs {
		display: inline-flex;
	}
	.pf-param {
		position: relative;
		display: flex;
		flex-direction: column;
		gap: var(--space-2);
		padding: var(--space-3);
		margin-inline: calc(0px - var(--space-3));
		isolation: isolate;
		border-radius: var(--radius-sm);
		min-width: 0;
	}
	.pf-param.open {
		background: var(--surface-2);
	}
	.pf-value > :global(*),
	.pf-more > :global(*) {
		position: relative;
		pointer-events: auto;
	}
	/* An `outline` rather than a border: a row that becomes a target must not move the rows under it.
	   It draws inside the box, which is the drop area, so the outlines of adjacent rows never overlap. */
	.pf-param.armed,
	.pf-entry.armed,
	.pf-element.armed {
		outline: 1px dashed var(--border-strong);
		outline-offset: -1px;
	}
	.pf-param.over,
	.pf-entry.over,
	.pf-element.over {
		outline: 1px solid var(--accent);
		background: var(--accent-fill);
	}
	/* Values are data; the label above them is chrome. Box-less, so the controls inside stay Field's
	   own direct children. */
	.pf-value {
		display: contents;
		font-family: var(--font-mono);
		/* Narrower than the primitive's default: a param row seats a slider and a number beside a name,
		   and the number is the one with slack to give. */
		--number-width: 4rem;
	}
	/* A pulse has no value beside it, so the whole row is the target — and it takes the rung above
	   the fields around it, so a press target never reads as one more box to type in. */
	.pf-value :global(.pf-pulse) {
		flex: 1 1 auto;
		background: var(--surface-3);
		border-color: var(--border-strong);
	}
	/* The note sits after the face, muted, and takes the slack where there is no face. */
	.pf-note {
		flex: 1 1 auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--text-muted);
		font-size: var(--fs-small);
	}
	/* What a parent opens in the row: its own form, on the row's full width. */
	.pf-extra {
		flex: 1 1 100%;
		min-width: 0;
	}
	.pf-more {
		pointer-events: none;
		display: flex;
		align-items: center;
		justify-content: flex-end;
		flex-wrap: wrap;
		gap: var(--space-3);
	}
	/* Wide enough to type an expression in, and the first thing to take its own line when the pane
	   is narrower than that. */
	.src-region {
		flex: 1 1 14rem;
		min-width: 0;
		display: flex;
	}
	.src-error {
		display: flex;
		align-items: baseline;
		gap: var(--space-2);
		min-width: 0;
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		padding: 0 var(--space-1);
		color: var(--danger);
	}
	.src-error .prefix {
		flex-shrink: 0;
	}
	.src-error .msg {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		min-width: 0;
	}
	.pf-value :global(.pf-view) {
		flex: 0 0 auto;
	}
	/* An envelope takes the room the row has, at the height its shape and knobs need. */
	.pf-value :global(.pf-envelope) {
		flex: 1 1 12rem;
		width: auto;
		height: auto;
		pointer-events: auto;
	}
	.pf-value :global(.pf-envelope > .ui-envelope-shape) {
		flex: 0 0 2.5rem;
	}
	.pf-vector {
		flex: 1 1 auto;
		min-width: 0;
		display: flex;
		gap: var(--space-2);
		--number-width: 100%;
	}
	/* A number that shares its row: the picker's bar fills the row, so its numbers do too. */
	.pf-vector .pf-fill,
	.pf-element-row :global(.pf-fill) {
		flex: 1 1 0;
		min-width: 0;
	}
	.pf-entry {
		display: flex;
		border-radius: var(--radius-sm);
	}
	.pf-elements {
		flex: 1 1 100%;
		display: flex;
		flex-direction: column;
		gap: var(--space-2);
	}
	.pf-element {
		display: flex;
		flex-direction: column;
		gap: var(--space-1);
	}
	.pf-element-row {
		display: flex;
		align-items: center;
		gap: var(--space-3);
		--number-width: 100%;
	}
	.pf-element-name {
		flex: 0 0 1.5rem;
		font-family: var(--font-mono);
		font-size: var(--fs-small);
		color: var(--text-muted);
	}
	/* The list shares its row with the source foot, and takes its own line only when the pane is
	   too narrow for both. */
	.pf-more :global(.pf-list) {
		flex: 1 1 10rem;
		min-width: 0;
		font-family: var(--font-mono);
	}
	.unknown {
		font-size: var(--fs-micro);
		color: var(--text-muted);
	}
</style>
