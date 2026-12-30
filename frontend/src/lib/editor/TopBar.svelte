<script lang="ts">
	import { pluginHeaders, activateHeader, headerInert } from '#lib/plugins/runtime.svelte.ts';
	import { graph } from '#lib/stores/graph.svelte.ts';
	import { history } from '#lib/stores/history.svelte.ts';
	import { selection } from '#lib/stores/selection.svelte.ts';
	import { workspace } from 'panelty';
	import { harnesses, harnessLabel } from '#lib/stores/harness.svelte.ts';
	import { presence } from '#lib/stores/presence.svelte.ts';
	import { listen } from '#lib/stores/listen.svelte.ts';
	import { variableValue, watchVariables } from '#lib/stores/variableValues.svelte.ts';
	import { paints as p } from '#lib/api/frames.ts';
	import { patchName } from '#lib/api/patchFile.ts';
	import { activeOrOnlyEditor } from '#lib/panels/editorCommands.ts';
	import { sameKeys } from './slotProximity';
	import { onMount, untrack, type Snippet } from 'svelte';
	import type { MenuItem } from 'panelty';
	import { createWidthCache, planOverflow, type OverflowItem } from 'panelty';
	import { IconButton, Badge, Button, Icon, StatusDot, ContextMenu } from '#lib/ui/index.ts';

	// The header holds APP-GLOBAL actions only; anything acting on one panel belongs to that panel.
	type Props = {
		onSave: () => void;
		onSaveAs: () => void;
		onLoad: () => void;
		/** Select a node in the active editor: where the errors indicator sends a click. */
		onFocusNode: (uid: string) => void;
		/** Workspace tab strip, rendered in the header's central gap. */
		tabs?: Snippet;
	};

	const { onSave, onSaveAs, onLoad, onFocusNode, tabs }: Props = $props();

	const g = graph();
	const h = history();
	const sel = selection();
	const ws = workspace();
	const hs = harnesses();
	const pr = presence();

	// The patch's clock is the browser device: this tab plays it, unless its button said not to.
	const ear = listen();
	watchVariables(() => ['audio.device']);
	const heard = $derived(variableValue('audio.device') === 'browser');
	$effect(() => {
		if (!heard && ear.on) ear.stop();
		else if (heard && ear.wanted && !ear.on && !ear.error) void ear.start();
	});

	// The recording, as the backend last pushed it — the elapsed time is READ, never counted here.
	const rec = $derived(g.record);
	const dropping = $derived(g.dropping.size > 0);
	const pathName = $derived(g.savePath ? patchName(g.savePath) : 'untitled');

	// A boolean, never raw `p.rate`: it ticks at 4Hz and would re-fire everything tracking it.
	const hudActive = $derived(p.rate > 0.05);
	// The app-wide paint rate, ticked off a timer rather than a perpetual rAF.
	onMount(() => {
		const id = setInterval(() => p.tick(), 250);
		return () => clearInterval(id);
	});

	let menu = $state<{ key: string; x: number; y: number; items: MenuItem[] } | null>(null);

	/** Open one header menu under its trigger, right-aligned to it. */
	function openMenu(e: MouseEvent, key: string, items: MenuItem[], w = 180): void {
		const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
		menu = { key, x: Math.max(6, r.right - w), y: r.bottom + 4, items };
	}

	function saveOptions(): MenuItem[] {
		return [{ label: 'Save As…', action: onSaveAs }];
	}

	/** Which of the set this instance is. The server marks it; nothing here derives it. */
	const example = $derived(g.examples.find((e) => e.current));

	// A whole instance each, so this is a NAVIGATION: nobody else's session is replaced by it.
	function openExamples(e: MouseEvent): void {
		const items: MenuItem[] = g.examples.map((x) => ({
			label: x.label,
			disabled: x.current,
			action: () => {
				location.href = x.url;
			}
		}));
		openMenu(e, 'examples', items, 220);
	}

	/** Raise the detach-or-kill question, and show the terminal it is about. Writes no layout: a
	 * question must not dirty the patch. */
	function askClose(id: string): void {
		hs.requestClose(id);
		const panel = hs.panelShowing(id) ?? hs.firstPanel;
		if (!panel) return;
		hs.show(panel, id);
		ws.exitMaximize();
		ws.setActive(panel);
	}

	// The nodes in error right now, as the manager last reported them.
	const errored = $derived(g.nodes.filter((n) => n.error));

	function openErrors(e: MouseEvent): void {
		const items: MenuItem[] = errored.map((n) => ({
			label: `${n.name}: ${(n.error ?? '').replace(/\s+/g, ' ').slice(0, 80)}`,
			action: () => onFocusNode(n.uid)
		}));
		openMenu(e, 'errors', items, 320);
	}

	function openAgents(e: MouseEvent): void {
		const items: MenuItem[] = hs.instances.map((i) => ({
			label: `${harnessLabel(i)}${i.state === 'running' ? '' : ` (${i.state})`}`,
			icon: 'x',
			action: () => askClose(i.id)
		}));
		openMenu(e, 'agents', items);
	}

	// `planOverflow` owns the arithmetic, this file the measuring. The budget never reads the action
	// zone's own width, which shrinks as items leave; `.tabslot` is the growable box, so it converges.

	/** Lowest priority first: the order the bar gives its residents up. */
	const SPILL_ORDER = $derived([
		...pluginHeaders.entries.map((entry) => entry.key),
		'topbar-hud',
		'topbar-record',
		'topbar-path',
		'topbar-save-caret',
		'topbar-load',
		'topbar-save',
		'topbar-redo',
		'topbar-undo'
	]);
	/** Undo and redo: each a button in the bar, and a row of the overflow menu once it spills. */
	const steps = $derived([
		{ id: 'topbar-undo', label: 'Undo', icon: 'undo-2', can: h.canUndo, title: h.undoLabel ? `Undo ${h.undoLabel}` : 'Nothing to undo', run: () => void h.undo() },
		{ id: 'topbar-redo', label: 'Redo', icon: 'redo-2', can: h.canRedo, title: h.redoLabel ? `Redo ${h.redoLabel}` : 'Nothing to redo', run: () => void h.redo() }
	] as const);
	/** The floor under the tab reservation, in tap targets, so a one-tab strip stays hittable. */
	const TABSLOT_HITS = 2;

	let barEl = $state<HTMLDivElement | null>(null);
	let tabslotEl = $state<HTMLDivElement | null>(null);
	let zoneEl = $state<HTMLDivElement | null>(null);
	let actionsEl = $state<HTMLDivElement | null>(null);
	let spilled = $state<Set<string>>(new Set());

	const isSpilled = (id: string): boolean => spilled.has(id);

	function px(el: Element, prop: string): number {
		return parseFloat(getComputedStyle(el).getPropertyValue(prop)) || 0;
	}

	/** Every resident's intrinsic width, read with none of them hidden. The hide class is stripped
	 * and restored in ONE synchronous block, so nothing is painted mid-measurement. */
	function measureWidths(): number[] {
		const host = actionsEl;
		if (!host) return [];
		const hidden = [...host.querySelectorAll<HTMLElement>('.spilled')];
		for (const el of hidden) el.classList.remove('spilled');
		const gap = px(host, 'gap');
		const widths = SPILL_ORDER.map((id) => {
			const el = host.querySelector<HTMLElement>(`[data-testid="${id}"]`);
			if (!el) return 0;
			const w = el.getBoundingClientRect().width;
			// The caret introduces no gap of its own, so it nets out the gap the plan charges.
			return id === 'topbar-save-caret' ? w - gap : w;
		});
		for (const el of hidden) el.classList.add('spilled');
		return widths;
	}

	const widthCache = createWidthCache(measureWidths);

	function replan(): void {
		const bar = barEl;
		const zone = zoneEl;
		const trigger = zone?.querySelector<HTMLElement>('[data-testid="topbar-overflow"]');
		if (!bar || !zone || !actionsEl || !trigger) return;
		const rem = px(document.documentElement, 'font-size');
		const widths = widthCache.widths(rem);
		if (widths.length === 0) return;
		const items: OverflowItem[] = SPILL_ORDER.map((id, i) => ({ id, width: widths[i] }));

		const barGap = px(bar, 'gap');
		const zoneGap = px(zone, 'gap');
		const itemGap = px(actionsEl, 'gap');
		const hit = px(document.documentElement, '--hit');
		// The header's two sections are tabs · zone, so one gap when the strip is rendered.
		const sections = tabs ? 1 : 0;
		// Summed from the children, NEVER off `scrollWidth`: the strip is `flex: 1 1 auto`, so its
		// scrollWidth is the slack the LAST plan left it — a self-read, and hysteresis.
		const strip = tabslotEl?.querySelector<HTMLElement>('[data-testid="workspace-tabs"]');
		let tabsContent = 0;
		if (strip) {
			const kids = [...strip.children] as HTMLElement[];
			tabsContent =
				kids.reduce((a, el) => a + el.getBoundingClientRect().width, 0) +
				px(strip, 'gap') * Math.max(0, kids.length - 1) +
				px(strip, 'padding-left') +
				px(strip, 'padding-right');
		}
		const reserve = tabs ? Math.max(TABSLOT_HITS * hit, tabsContent) : 0;
		// No zone resident may spill into a hidden menu, so its width comes off the budget instead.
		const unplanned = (id: string): number => {
			const el = zone.querySelector<HTMLElement>(`[data-testid="${id}"]`);
			return el ? el.getBoundingClientRect().width + zoneGap : 0;
		};
		const residents =
			unplanned('topbar-connection') +
			unplanned('topbar-peers') +
			unplanned('topbar-agents') +
			unplanned('topbar-errors') +
			unplanned('topbar-listen') +
			unplanned('topbar-examples');
		const budget =
			bar.clientWidth -
			px(bar, 'padding-left') -
			px(bar, 'padding-right') -
			residents -
			barGap * sections -
			reserve;

		const next = planOverflow(items, SPILL_ORDER, {
			gap: itemGap,
			budget,
			trigger: trigger.getBoundingClientRect().width
		});
		// Write only on a real change: the observer re-fires on the layout this write causes.
		if (!sameKeys(next, spilled)) spilled = next;
	}

	$effect(() => {
		const bar = barEl;
		const zone = zoneEl;
		const actions = actionsEl;
		if (!bar || !zone || !actions) return;
		// What the plan measures is what it watches: the bar, each resident of the zone and of its
		// actions, and each tab. One that comes, goes or changes width replans, whatever moved it.
		const ro = new ResizeObserver((seen) => {
			if (seen.some((e) => e.target !== bar)) widthCache.invalidate();
			replan();
		});
		const watch = (): void => {
			const tabs = bar.querySelector('[data-testid="workspace-tabs"]')?.children ?? [];
			for (const el of [bar, ...zone.children, ...actions.children, ...tabs]) ro.observe(el);
		};
		const mo = new MutationObserver(watch);
		mo.observe(bar, { childList: true, subtree: true });
		watch();
		// `untrack`: replan reads `spilled`, so a tracked call makes this effect its own dependency.
		untrack(replan);
		// The first measurement can land before the webfont, which no resize afterwards reports.
		let live = true;
		void document.fonts?.ready.then(() => {
			if (!live) return;
			widthCache.invalidate();
			replan();
		});
		return () => {
			live = false;
			ro.disconnect();
			mo.disconnect();
		};
	});

	/** The canvas commands, overflow-resident at every width. They address the active editor — or,
	 * when that id is stale and one editor is open, that one; never a guess between several. */
	function canvasItems(): MenuItem[] {
		const ed = activeOrOnlyEditor(sel.activeEditorId);
		const has = ed?.hasSelection() ?? false;
		// A demo withholds Load, so this is the only way back to the example it serves — and it
		// serves one patch to everyone, which is what makes a way back worth having.
		const reset: MenuItem[] = example
			? [
					{ label: `Reset to ${example.label}`, icon: 'refresh-cw', action: () => void g.newPatch() },
					{ separator: true }
				]
			: [];
		return [
			...reset,
			{ label: 'Select all', icon: 'square-dashed', disabled: !ed, action: () => ed?.selectAll() },
			// Multi-select's only pointer way out: with the mode on, a tap on empty canvas keeps.
			{ label: 'Clear selection', disabled: !has, action: () => ed?.clearSelection() },
			{
				label: 'Multi-select mode',
				checked: sel.multiSelect,
				action: () => sel.toggleMultiSelect()
			},
			{ separator: true },
			{ label: 'Delete selection', icon: 'x', disabled: !has, action: () => ed?.deleteSelection() },
			{
				label: 'Group into sub-patch',
				icon: 'group',
				disabled: !has,
				action: () => ed?.groupSelection()
			},
			{ label: 'Copy', disabled: !has, action: () => ed?.copySelection() },
			{ label: 'Cut', disabled: !has, action: () => ed?.cutSelection() },
			{ label: 'Paste', disabled: !ed, action: () => ed?.pasteClipboard() },
			{ label: 'Duplicate', disabled: !has, action: () => ed?.duplicateSelection() }
		];
	}

	/** The bar's own residents, but only the ones that no longer fit. */
	function spilledItems(): MenuItem[] {
		const items: MenuItem[] = pluginHeaders.entries.filter((entry) => isSpilled(entry.key)).map((entry) => ({
			label: entry.label, disabled: headerInert(entry), action: () => activateHeader(entry)
		}));
		if (isSpilled('topbar-hud') && hudActive)
			items.push({ label: `${p.rate.toFixed(0)} fps`, disabled: true, action: () => {} });
		if (isSpilled('topbar-record') && rec.running)
			items.push({
				label: `Recording ${g.recordClock}${dropping ? ' — dropping frames' : ''}`,
				icon: 'circle-dot',
				disabled: true,
				action: () => {}
			});
		if (isSpilled('topbar-path') && (g.savePath || g.unsavedChanges)) {
			// The chip's own 32ch cap, applied to the DATA: a menu row does not ellipsize.
			items.push({
				label: `${g.unsavedChanges ? '● ' : ''}${pathName.length > 32 ? `${pathName.slice(0, 31)}…` : pathName}`,
				disabled: true,
				action: () => {}
			});
		}
		for (const s of steps) if (isSpilled(s.id)) items.push({ label: s.label, icon: s.icon, disabled: !s.can, action: s.run });
		if (!g.demo) {
			if (isSpilled('topbar-save')) items.push({ label: 'Save', icon: 'save', action: onSave });
			if (isSpilled('topbar-save-caret')) items.push(...saveOptions());
			if (isSpilled('topbar-load'))
				items.push({ label: 'Load…', icon: 'folder-open', action: onLoad });
		}
		return items;
	}

	function openOverflow(e: MouseEvent): void {
		const above = spilledItems();
		openMenu(e, 'overflow', above.length ? [...above, { separator: true }, ...canvasItems()] : canvasItems());
	}
</script>

<div class="topbar" bind:this={barEl}>
	{#if tabs}
		<div class="tabslot" bind:this={tabslotEl}>{@render tabs()}</div>
	{/if}

	<!-- What this instance IS, so a visitor to the public one can see it is not their own. Centred
	     on the BAR rather than placed in the flow, which the overflow plan measures. -->
	{#if g.demo}
		<span
			class="demo"
			title="The public demo: one patch, shared by everyone here, and no files"
			data-testid="topbar-demo">demo</span
		>
	{/if}

	<div class="action-zone" bind:this={zoneEl}>
		<!-- One instance per example, so the set is a set of ADDRESSES and this is a link. -->
		{#if example}
			<Button
				variant="ghost"
				size="sm"
				data-testid="topbar-examples"
				aria-expanded={menu?.key === 'examples'}
				title="Open another example"
				onclick={openExamples}>{example.label}<Icon name="chevron-down" /></Button
			>
		{/if}
		<!-- The connection speaks only when it needs attention, and never spills into a menu. -->
		{#if g.disconnected}
			<Badge tone="warning" data-testid="topbar-connection">disconnected</Badge>
		{/if}
		<!-- Only company is worth a word: alone, the count says nothing. -->
		{#if pr.peers.length > 1}
			<Badge tone="accent" title="Browsers in this patch" data-testid="topbar-peers"
				><Icon name="users" />{pr.peers.length}</Badge
			>
		{/if}
		{#if hs.instances.length > 0}
			<Button
				variant="ghost"
				size="sm"
				style="--panelty-btn-ink: var(--accent)"
				data-testid="topbar-agents"
				aria-expanded={menu?.key === 'agents'}
				title="Running agents"
				onclick={openAgents}><Icon name="bot" />{hs.instances.length}</Button
			>
		{/if}
		<!-- The browser device plays in this tab unless it is turned off here. -->
		{#if heard}
			<IconButton
				variant="ghost"
				style={ear.on ? '--panelty-btn-ink: var(--accent)' : ''}
				data-testid="topbar-listen"
				aria-pressed={ear.on}
				label={ear.error ? `Sound stopped: ${ear.error}. Press to play again` : ear.waiting ? 'Sound on: it starts at the first click or key in this tab' : ear.on ? 'Sound on: this tab plays the patch' : 'Sound off: press to hear the patch in this tab'}
				onclick={() => ear.toggle()}><Icon name={ear.on ? 'volume-2' : 'volume-x'} /></IconButton
			>
		{/if}
		<!-- The nodes in error: a count that opens their list, each row selecting its node. -->
		{#if errored.length > 0}
			<Button
				variant="ghost"
				size="sm"
				style="--panelty-btn-ink: var(--danger)"
				data-testid="topbar-errors"
				aria-expanded={menu?.key === 'errors'}
				title={errored.length === 1 ? 'One node in error' : `${errored.length} nodes in error`}
				onclick={openErrors}><StatusDot tone="danger" />{errored.length}</Button
			>
		{/if}
		<div class="actions" bind:this={actionsEl}>
			{#each pluginHeaders.entries as entry (entry.key)}
				<div class:spilled={isSpilled(entry.key)} data-testid={entry.key}>
					<Button size="sm" title={entry.title ?? entry.label} disabled={headerInert(entry)} onclick={() => activateHeader(entry)}>{entry.label}</Button>
				</div>
			{/each}
			<!-- Identity and actions are ONE overflow group with ONE gap. -->
			{#if rec.running}
				<span
					class="info record"
					class:dropping
					class:spilled={isSpilled('topbar-record')}
					data-testid="topbar-record"
					title={dropping ? 'Recording — frames are dropping' : 'Recording'}
					aria-label={dropping ? 'Recording — frames are dropping' : 'Recording'}
				>
					<span class="record-dot"></span>
					<span class="record-time">{g.recordClock}</span>
				</span>
			{/if}
			<span
				class="info hud-info"
				class:active={hudActive}
				class:spilled={isSpilled('topbar-hud')}
				title="Paints per second: how often the page draws a new batch of frames, whatever the stream count. Streams served together paint together, so this reads the viewer cap at rest."
				data-testid="topbar-hud">{p.rate.toFixed(0)} fps</span
			>
			{#if g.savePath || g.unsavedChanges}
				<span
					class="info path"
					class:spilled={isSpilled('topbar-path')}
					data-testid="topbar-path"
					title={g.savePath || undefined}
				>
					<span class="path-value">{g.unsavedChanges ? '● ' : ''}{pathName}</span>
				</span>
			{/if}
			{#each steps as s (s.id)}
				<IconButton
					variant="ghost"
					data-testid={s.id}
					class={isSpilled(s.id) ? 'spilled' : ''}
					disabled={!s.can}
					title={s.title}
					label={s.label}
					onclick={s.run}><Icon name={s.icon} /></IconButton
				>
			{/each}
			<!-- A demo has no patch file to write or read, so neither button is drawn. -->
			{#if !g.demo}
			<!-- `.no-caret` restores Save's right-hand corners once the caret has spilled. -->
			<div class="split" class:spilled={isSpilled('topbar-save')} class:no-caret={isSpilled('topbar-save-caret')}>
				<IconButton
					variant="ghost"
					class="seg-main"
					data-testid="topbar-save"
					label="Save"
					onclick={onSave}><Icon name="save" /></IconButton
				>
				<IconButton
					variant="ghost"
					class={`seg-caret ${isSpilled('topbar-save-caret') ? 'spilled' : ''}`}
					data-testid="topbar-save-caret"
					label="Save options"
					onclick={(e) => openMenu(e, 'save', saveOptions())}><Icon name="chevron-down" /></IconButton
				>
			</div>
			<IconButton
				variant="ghost"
				data-testid="topbar-load"
				class={isSpilled('topbar-load') ? 'spilled' : ''}
				label="Load…"
				onclick={onLoad}><Icon name="folder-open" /></IconButton
			>
			{/if}
		</div>
		<!-- Resident at every width; its accent is multi-select mode's always-visible tell. -->
		<IconButton
			variant="ghost"
			data-testid="topbar-overflow"
			class={sel.multiSelect ? 'multi-on' : ''}
			aria-expanded={menu?.key === 'overflow'}
			title={sel.multiSelect ? 'More actions — multi-select mode is on' : 'More actions'}
			label="More actions"
			onclick={openOverflow}><Icon name="ellipsis" /></IconButton
		>
	</div>
</div>

<ContextMenu bind:menu />

<style>
	.topbar {
		display: flex;
		align-items: center;
		position: relative;
		gap: var(--space-7);
		padding: 0 var(--space-6);
		background: var(--surface-1);
		/* No fixed height: the resident --hit-sized controls set it, so it grows on a coarse pointer. */
		font-size: var(--fs-body);
		z-index: 10;
	}
	/* Out of the flow entirely, so the bar's centre is the bar's, not the leftover between two
	   boxes whose widths move. It reads, and it is never a target. */
	.demo {
		position: absolute;
		left: 50%;
		transform: translateX(-50%);
		font-weight: 700;
		letter-spacing: 0.14em;
		text-transform: uppercase;
		color: var(--text);
		pointer-events: none;
	}
	/* Where the strip fills the bar there is no centre left to stand in. */
	@media (max-width: 46rem) {
		.demo {
			display: none;
		}
	}
	.tabslot {
		flex: 1 1 auto;
		min-width: 0;
		align-self: stretch;
		display: flex;
		align-items: stretch;
	}
	/* Never a shrink absorber: an item fits whole or moves whole, which keeps the plan honest. */
	.info {
		display: inline-flex;
		align-items: center;
		min-height: var(--hit);
		min-width: 0;
		padding-inline: var(--topbar-info-inset);
		font-size: var(--fs-chrome);
		flex: 0 0 auto;
	}
	/* Tabular figures hold the column still as the counter ticks. */
	.hud-info {
		font-variant-numeric: tabular-nums;
		color: var(--text-dim);
		white-space: nowrap;
	}
	/* Hidden while nothing paints. */
	.hud-info:not(.active) {
		display: none;
	}
	.record {
		gap: var(--space-2);
		color: var(--text);
		font-variant-numeric: tabular-nums;
		border-radius: var(--radius-sm);
		outline: 2px solid transparent;
		outline-offset: -2px;
	}
	.record-dot {
		width: 0.5em;
		height: 0.5em;
		border-radius: 50%;
		background: var(--danger);
	}
	/* The one thing that must be seen from across a room, so it is motion, not colour alone. */
	.record.dropping {
		animation: record-alarm 700ms steps(1, end) infinite alternate;
	}
	@keyframes record-alarm {
		from {
			outline-color: transparent;
		}
		to {
			outline-color: var(--warning);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.record.dropping {
			animation: none;
			outline-color: var(--warning);
		}
	}
	.path {
		color: var(--text-dim);
	}
	.path-value {
		display: block;
		max-width: 32ch;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	/* Two boxes: `.actions` holds every item that can relocate, the trigger is chrome beside it. */
	.action-zone {
		--topbar-item-gap: var(--space-2);
		--topbar-info-inset: calc((var(--hit) - var(--fs-body)) / 2);
		display: flex;
		align-items: center;
		gap: var(--topbar-item-gap);
		flex: 0 0 auto;
	}
	.actions {
		display: flex;
		align-items: center;
		gap: var(--topbar-item-gap);
	}
	/* A spilled item stays in the DOM, so its intrinsic width stays re-readable. `:global`, because
	   an action's class rides a primitive's `class` prop onto its inner <button>. */
	.actions :global(.spilled) {
		display: none;
	}
	.action-zone :global(.multi-on) {
		color: var(--accent);
		border-color: var(--accent);
	}
	/* Save split: the touching corners are squared, so the two read as one segmented control. */
	.split {
		position: relative;
		display: inline-flex;
		align-items: stretch;
	}
	.split :global(.seg-main) {
		border-top-right-radius: 0;
		border-bottom-right-radius: 0;
	}
	.split :global(.seg-caret) {
		border-top-left-radius: 0;
		border-bottom-left-radius: 0;
	}
	.split.no-caret :global(.seg-main) {
		border-top-right-radius: var(--radius-sm);
		border-bottom-right-radius: var(--radius-sm);
	}
</style>
