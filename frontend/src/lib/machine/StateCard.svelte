<!-- A state's box on the machine canvas: its name, a flag per playhead that starts in it, what it
     sets, and its facts as icons. Its settings are the score's. Its rim is the one connection handle, an even band laid over the
     content and a lip past the border: a drag from it draws a transition, a drag from the name moves the box. The pointer on it lights its
     column in the score, and the score's column lights it. Its menu wires a selected group. -->
<script lang="ts">
	import { Handle, Position, type NodeProps } from '@xyflow/svelte';
	import { createLongPress, type MenuItem } from 'panelty';
	import { ContextMenu, Icon } from '#lib/ui/index.ts';
	import { graph } from '#lib/stores/graph.svelte.ts';
	import { selection } from '#lib/stores/selection.svelte.ts';
	import { machineHover } from './hover.svelte';
	import { DECISIONS, allToAll, beat, byPosition, chained, connect, machineOp, outgoing, removeStates } from './model';
	import { CARD_H, CARD_W, dotColor } from './layout';

	let { id, data }: NodeProps = $props();
	const g = graph();
	const sel = selection();
	const hover = machineHover();
	const machine = $derived(data.machine as string);
	const panelId = $derived(data.panelId as string);
	const m = $derived(g.machines[machine]);
	const s = $derived(m?.states[id]);
	const out = $derived(m ? outgoing(m, id).length : 0);
	const mode = $derived(DECISIONS.find((d) => d.id === s?.mode));
	const starts = $derived(Object.values(m?.playheads ?? {}).map((p, i) => ({ ...p, color: dotColor(p.color, i) })).filter((p) => p.start === id));
	const set = $derived(Object.keys(s?.values ?? {}).map((a) => m.attributes[a]?.name ?? a));

	let menu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
	/** The menu: a selected group of two or more wires itself in a pattern; any box deletes. */
	function openMenu(x: number, y: number): void {
		const picked = [...sel.nodes(panelId)].filter((s) => m && s in m.states);
		const group = picked.length > 1 && picked.includes(id) && m ? picked : null;
		const patterns: MenuItem[] = group
			? [
					{ label: `Connect ${group.length} all to all`, icon: 'workflow', action: () => void connect(machine, m!, allToAll(group), 'Connect all to all') },
					{ label: 'Chain by position', icon: 'link', action: () => void connect(machine, m!, chained(byPosition(m!, group)), 'Chain states') },
					{ label: 'Ring by position', icon: 'refresh-cw', action: () => void connect(machine, m!, chained(byPosition(m!, group), true), 'Ring states') }
				]
			: [];
		menu = {
			x,
			y,
			items: [
				...patterns,
				...(group
					? []
					: [
							{
								label: 'Add a playhead here',
								icon: 'plus' as const,
								action: () => void machineOp(machine, 'machine playhead add', { start: id, color: dotColor('', Object.keys(m?.playheads ?? {}).length) }, 'Add playhead')
							}
						]),
				{
					label: group ? `Delete ${group.length} states` : 'Delete state',
					icon: 'x',
					action: () => void removeStates(machine, group ?? [id])
				}
			]
		};
	}
	// The touch door onto the menu; the click its release fires must not then select the box.
	const press = createLongPress((at) => openMenu(at.clientX, at.clientY));
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="card" class:lit={hover.litState(machine, id)} style={`width: ${CARD_W}px; height: ${CARD_H}px`} data-testid={`state-card-${s?.name}`} data-state={s?.name} data-mode={s?.mode}
	onpointerenter={() => hover.overState(machine, id)} onpointerleave={() => hover.clear()}>
	<Handle type="source" position={Position.Top} class="port" />
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div
		class="body"
		oncontextmenu={(e) => {
			e.preventDefault();
			openMenu(e.clientX, e.clientY);
		}}
		onpointerdown={(e) => {
			if (e.pointerType !== 'mouse') press.start(e);
		}}
		onpointermove={press.move}
		onpointerup={press.cancel}
		onpointercancel={press.cancel}
	>
		<div class="main">
			<div class="title">
				<span class="name" data-testid="state-card-name">{s?.name}</span>
				{#each starts as p (p.name)}
					<span class="start" style={`color: ${p.color}`} title={`${p.name} starts here`} data-testid="state-card-start" data-playhead={p.name}><Icon name="flag" /></span>
				{/each}
			</div>
			<!-- What the state sets, by name, in the room under the name; the rest is an ellipsis. -->
			{#if set.length > 0}
				<div class="attrs" data-testid="state-card-attrs" title={set.join(', ')}>
					{#each set as a (a)}<span class="attr">{a}</span>{/each}
				</div>
			{/if}
		</div>
		{#if s}
			<!-- The facts, stacked at the end: how it decides and how often, what it sets, the ways out. -->
			<div class="facts" data-testid="state-card-summary">
				<span title={mode?.title} data-fact="mode"><Icon name={mode?.icon ?? 'square-dashed'} />{mode?.label}</span>
				<span title="The interval between its decisions" data-fact="interval"><Icon name="timer" />{beat(s)}</span>
				<span class="muted" title="The attributes it sets" data-fact="set"><Icon name="sliders-horizontal" />{set.length}</span>
				<span class="muted" title="The transitions out of it" data-fact="out"><Icon name="arrow-up-right" />{out}</span>
			</div>
		{/if}
	</div>
</div>

<ContextMenu bind:menu />

<style>
	.card {
		position: relative;
		box-sizing: border-box;
		background: var(--surface-1);
		border: 1px solid var(--border-strong);
		border-radius: var(--radius-md);
		font-size: var(--fs-small);
	}
	/* The handle is the card's rim, over the content: a frame `--band` deep inside every side and
	   `--out` past the border, cut out of a box that covers both. `--reach` is its whole depth. */
	.card {
		--band: var(--space-7);
		--out: var(--space-3);
		--reach: calc(var(--band) + var(--out) + 1px);
		--rim: color-mix(in srgb, var(--text) 9%, transparent);
		--lip: transparent;
	}
	.card :global(.port) {
		position: absolute;
		z-index: 2;
		inset: calc(-1px - var(--out));
		width: auto;
		height: auto;
		min-width: 0;
		min-height: 0;
		transform: none;
		border: none;
		border-radius: calc(var(--radius-md) + var(--out));
		background: transparent;
		cursor: crosshair;
		clip-path: polygon(evenodd, 0 0, 100% 0, 100% 100%, 0 100%, 0 0, var(--reach) var(--reach), var(--reach) calc(100% - var(--reach)), calc(100% - var(--reach)) calc(100% - var(--reach)), calc(100% - var(--reach)) var(--reach), var(--reach) var(--reach));
	}
	/* A raised edge on the card's own border: light from above, shade below, the fade over the
	   band, and the lip past the border. */
	.card :global(.port::before) {
		content: '';
		position: absolute;
		inset: var(--out);
		border-radius: var(--radius-md);
		pointer-events: none;
		box-shadow:
			inset 0 1px 0 color-mix(in srgb, var(--text) 14%, transparent),
			inset 0 -1px 0 rgba(0, 0, 0, 0.4),
			inset 0 0 calc(var(--band) / 2) calc(var(--band) / 2) var(--rim),
			0 0 0 var(--out) var(--lip);
		transition: box-shadow var(--dur-slow) var(--ease);
	}
	/* The pointer in the rim lights the whole of it, the lip past the border included. */
	.card :global(.port:hover) {
		--rim: var(--accent-muted);
		--lip: color-mix(in srgb, var(--accent-muted) 55%, transparent);
	}
	/* While a cable is in flight every box is a target, whole: the pointer on a box IS its handle,
	   so the box lights exactly where the cable snaps. */
	:global(.svelte-flow:has(.port.connectingfrom)) .card :global(.port) {
		clip-path: none;
	}
	/* ONE ring: the border turns accent and a hairline joins it outside, following the same radius,
	   so no grey shows through at the corners. It lights under the pointer, on the selected box, and
	   while a cable in flight has this box as its target. */
	:global(.svelte-flow__node.selected) .card,
	.card:hover,
	.card.lit,
	.card:has(> :global(.port.connectingto)),
	.card:has(> :global(.port.valid)) {
		border-color: var(--accent);
		box-shadow: 0 0 0 1px var(--accent);
	}
	/* The card's footprint is the one `CARD_H` the manager places by: the band, the title, the line. */
	.body {
		position: relative;
		z-index: 1;
		display: flex;
		align-items: stretch;
		gap: var(--space-2);
		margin: var(--space-5);
		border-radius: var(--radius-sm);
		background: var(--surface-1);
	}
	.main {
		flex: 1 1 auto;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.title {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		height: 34px;
		padding: 0 var(--space-2);
	}
	/* The names wrap in the room left under the title; past two lines they end in an ellipsis. */
	.attrs {
		display: -webkit-box;
		-webkit-box-orient: vertical;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		overflow: hidden;
		padding: 0 var(--space-2);
		font-family: var(--font-mono);
		font-size: var(--fs-small);
		line-height: 1.2;
		color: var(--text-muted);
		overflow-wrap: anywhere;
	}
	.attr + .attr::before {
		content: ' ';
	}
	/* The facts stand at the end, centred: an icon, then its value. */
	.facts {
		flex: 0 0 auto;
		display: flex;
		flex-direction: column;
		justify-content: center;
		align-items: flex-end;
		padding-inline-end: var(--space-2);
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		font-variant-numeric: tabular-nums;
		line-height: 1.25;
		white-space: nowrap;
	}
	.facts > span {
		display: inline-flex;
		align-items: center;
		gap: var(--space-2);
	}
	.start {
		display: flex;
		flex: 0 0 auto;
	}
	.name {
		flex: 1;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-family: var(--font-mono);
		font-size: var(--fs-display);
		font-weight: 600;
	}
	.muted {
		color: var(--text-muted);
	}
	/* A finger needs a wider rim to start a transition from. */
	@media (hover: none) and (pointer: coarse) {
		.card {
			--band: calc(var(--space-7) + var(--space-2));
			--out: var(--space-4);
		}
		.body {
			margin: var(--space-7);
		}
	}
</style>
