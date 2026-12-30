<!-- State machine panel: one machine on a canvas — its states as boxes, its transitions as lines,
     its playheads as dots that move as the manager moves them — with the score beside it, the
     inspector that shows the whole machine as columns and rows; the seed rides the tab bar. A box
     dragged onto a param row maps the row to one of its attributes. A connection dragged out of a
     selected group fans out, into one fans in, and with Alt held it wires every box it
     crosses in turn. Every change is a `machine` op, so the manager owns the model and this panel
     the drawing and the gesture. -->
<script lang="ts">
	import { ConnectionLineType, ConnectionMode, ControlButton, Panel, ViewportPortal, type Connection, type Edge, type Node } from '@xyflow/svelte';
	import { asStateObject, workspace, type PanelProps } from 'panelty';
	import { tick, untrack } from 'svelte';
	import { isValidIdentifier } from '#lib/crdt/graphDoc.ts';
	import { on } from 'svelte/events';
	import { eventPoint } from '#lib/editor/eventPoint.ts';
	import { drag, type DragSource, type DragTag } from '#lib/drag/index.ts';
	import { formOf } from '#lib/machine/attributes.ts';
	import { quickPick } from '#lib/stores/quickPick.svelte.ts';
	import FlowCanvas from '#lib/editor/FlowCanvas.svelte';
	import RenameField from '#lib/inspector/RenameField.svelte';
	import MachineInspector from '#lib/machine/MachineInspector.svelte';
	import PlayheadDots from '#lib/machine/PlayheadDots.svelte';
	import { course, laneOf } from '#lib/machine/geometry.ts';
	import StateCard from '#lib/machine/StateCard.svelte';
	import TransitionEdge from '#lib/machine/TransitionEdge.svelte';
	import { GRID } from '#lib/editor/nodeMetrics.ts';
	import { machineHover } from '#lib/machine/hover.svelte.ts';
	import { CARD_W, TITLE_Y, cardBox } from '#lib/machine/layout.ts';
	import { addStates, allToAll, chained, connect, fragmentOf, machineOp, parseFragment, pasteFragment, summary, unwired, type Subject } from '#lib/machine/model.ts';
	import { copyText } from '#lib/clipboard.ts';
	import { centroid } from '#lib/editor/clipboard.ts';
	import { graph, type MachineOp } from '#lib/stores/graph.svelte.ts';
	import { history } from '#lib/stores/history.svelte.ts';
	import { notify } from '#lib/stores/notify.svelte.ts';
	import { selection } from '#lib/stores/selection.svelte.ts';
	import { Button, EmptyState, Field, FieldGrid, Icon, IconButton, NumberInput, Popover, Toggle, isAppEvent } from '#lib/ui/index.ts';
	import InstanceBar from './InstanceBar.svelte';
	import SidePane from './SidePane.svelte';

	interface MachineState {
		machine?: string;
	}

	let { panelId, state: panelState, setState }: PanelProps = $props();
	const g = graph();
	const hover = machineHover();
	const sel = selection();
	const ws = workspace();
	const engine = drag();

	const name = $derived((asStateObject(panelState) as MachineState).machine ?? '');
	const machine = $derived(name ? g.machines[name] : undefined);
	const tabs = $derived(Object.entries(g.machines).map(([id, m]) => ({ id, label: m.name })));

	function choose(machine: string): void {
		setState({ machine }, 'authored', `Show machine ${g.machines[machine]?.name}`);
	}
	const call = (op: MachineOp, payload: Record<string, unknown>): Promise<unknown> => machineOp(name, op, payload);
	/** A new machine, shown here, as ONE step. */
	async function create(): Promise<void> {
		await history().attempt('Add machine', async (step) => {
			const r = await g.op<{ id: string }>('machine add', {}, step);
			await g.setPanelState(panelId, { machine: r.id }, step);
		});
	}
	function rename(machine: string, to: string): void {
		if (to !== g.machines[machine]?.name && isValidIdentifier(to)) void call('machine edit', { machine, to });
	}
	/** ONE step: the last machine's successor is born first, so the removal re-aims this panel at it
	 * and one undo brings the old one back whole. The manager, never a reaction here, picks the next. */
	async function remove(machine: string): Promise<void> {
		await history().attempt(`Remove machine ${g.machines[machine]?.name}`, async (step) => {
			if (tabs.length === 1) await g.op('machine add', {}, step);
			await g.op('machine remove', { machine }, step);
		}, 'Remove machine');
	}

	// ---- the selection and the score: the editor's store, so a dismissed pane re-arms the same way.
	// The score shows the whole machine always; the selection lights its columns.
	const subject = $derived.by<Subject | null>(() => {
		const m = machine;
		if (!m) return null;
		return { selected: [...sel.nodes(panelId)].filter((id) => id in m.states), open: [...sel.edges(panelId)].filter((id) => id in m.transitions) };
	});
	const selectedStates = (): string[] => [...sel.nodes(panelId)].filter((id) => machine !== undefined && id in machine.states);

	// ---- the flow's nodes and edges, derived from the document; a drag pins a box until the doc agrees.
	let flowNodes = $state.raw<Node[]>([]);
	let flowEdges = $state.raw<Edge[]>([]);
	const pinned = new Map<string, { x: number; y: number }>();
	$effect(() => {
		const m = machine;
		if (!m) {
			flowNodes = [];
			return;
		}
		const selected = sel.nodes(panelId);
		const previous = new Map(untrack(() => flowNodes).map((n) => [n.id, n]));
		flowNodes = Object.entries(m.states).map(([id, s]) => {
			const held = previous.get(id);
			const position = pinned.get(id) ?? { x: s.pos[0], y: s.pos[1] };
			return { ...held, id, type: 'state', position, data: { machine: name, panelId }, draggable: true, selected: selected.has(id) } as Node;
		});
	});
	$effect(() => {
		const m = machine;
		if (!m) {
			flowEdges = [];
			return;
		}
		const selected = sel.edges(panelId);
		const boxes = sel.nodes(panelId);
		// A `*` transition has no box to leave from; it is listed under every state and fired there.
		const drawn = Object.entries(m.transitions).filter(([, t]) => t.from in m.states && t.to in m.states);
		// A chain in flight draws what its release adds, on the lanes those transitions will take.
		const ahead = Object.fromEntries(chainAhead.map(([from, to], i) => [`ahead:${i}`, { from, to }]));
		const planned = { states: m.states, transitions: { ...m.transitions, ...ahead } };
		const previews = Object.entries(ahead).map(([id, t]): Edge => ({
			id, source: t.from, target: t.to, type: 'transition', zIndex: 1001, selectable: false, focusable: false,
			data: { machine: name, summary: '', offset: laneOf(planned, id), labelled: false, preview: true }
		}));
		flowEdges = [...previews, ...drawn.map(([id, t]) => {
			return {
				id,
				source: t.from,
				target: t.to,
				type: 'transition',
				// Above every card, the selected one included: a label over a box is still a control.
				zIndex: 1001,
				selected: selected.has(id),
				data: {
					machine: name,
					summary: summary(m, id),
					offset: laneOf(planned, id),
					// The label shows while the transition or either of its boxes is selected.
					labelled: selected.has(id) || boxes.has(t.from) || boxes.has(t.to),
					onPick: (e: MouseEvent) => {
						sel.clickEdge(panelId, id, modifier(e));
						void tick().then(reassertSelection);
					}
				}
			};
		})];
	});
	/** Flow's own `selected` flags, written back from the store after Flow has had its say. */
	function reassertSelection(): void {
		flowNodes = flowNodes.map((n) => ({ ...n, selected: sel.nodes(panelId).has(n.id) }));
		flowEdges = flowEdges.map((e) => ({ ...e, selected: sel.edges(panelId).has(e.id) }));
	}
	const modifier = (e: MouseEvent | TouchEvent): boolean => 'shiftKey' in e && (e.shiftKey || e.ctrlKey || e.metaKey);

	const nodeTypes = { state: StateCard };
	const edgeTypes = { transition: TransitionEdge };

	let rootEl = $state<HTMLDivElement | null>(null);
	let screenToFlow = $state<((p: { x: number; y: number }) => { x: number; y: number }) | undefined>(undefined);

	// ---- adding a state: a double-click or a held finger on the bare pane.
	function addState(at: { x: number; y: number }): void {
		const p = screenToFlow?.(at) ?? { x: 0, y: 0 };
		// Its name under the gesture, so the release lands there and not on a control; then on the
		// grid, as a dragged card lands.
		const pos = [p.x - CARD_W / 2, p.y - TITLE_Y].map((v) => Math.round(v / GRID) * GRID);
		void call('machine state add', { pos });
	}
	// A double click adds a box: the browser counts a mouse's clicks; a touch's taps are counted
	// here, and only a tap that follows one that left nothing selected is the second of a pair.
	const DOUBLE_TAP_MS = 350;
	let lastTap = { at: 0, x: 0, y: 0 };
	let touching = false;
	function onPaneClick({ event }: { event: MouseEvent }): void {
		const now = performance.now();
		const bare = !sel.nodes(panelId).size && !sel.edges(panelId).size;
		const doubleTap = touching && bare && now - lastTap.at < DOUBLE_TAP_MS && Math.hypot(event.clientX - lastTap.x, event.clientY - lastTap.y) < 30;
		if (event.detail >= 2 || doubleTap) {
			lastTap.at = 0;
			addState({ x: event.clientX, y: event.clientY });
			return;
		}
		lastTap = { at: now, x: event.clientX, y: event.clientY };
		sel.clickPane(panelId, event.shiftKey);
		if (sel.nodes(panelId).size || sel.edges(panelId).size) void tick().then(reassertSelection);
	}

	// ---- several states at once: the + in the cluster adds a count, chained or not.
	let adding = $state(false);
	let addAnchor = $state<HTMLElement | null>(null);
	let addCount = $state(4);
	let addChain = $state(true);
	async function addMany(): Promise<void> {
		adding = false;
		const picked = selectedStates();
		const names = await addStates(name, Math.max(1, Math.round(addCount)), addChain, picked.length === 1 ? picked[0] : null);
		if (names.length) sel.setSelection(panelId, names, []);
	}

	// ---- a connection drawn from one box's band onto any part of another is a transition, taken by
	// its state's decision until it is edited. Flow takes the handle under the pointer and, with no
	// radius, no other: a box in flight is all handle, so the line snaps where the box lights.
	// The document is the one owner of edges: `false` keeps Flow from drawing a provisional one.
	// Out of a selected group the line fans out to the target, or asks for all-to-all when the
	// target is one of the group; into a selected group it fans in from the source. With Alt held
	// the line is a chain: it wires every box it crossed, in the order it crossed them, wherever
	// it is let go. Escape drops the line in flight and all it would add.
	let pointer = { x: 0, y: 0 };
	let alt = $state(false);
	/** The boxes a connection in flight has crossed, the source first, each once in a row. */
	let crossed = $state<string[] | null>(null);
	/** The pointer of a connection in flight, in flow units. */
	let tip = $state<{ x: number; y: number } | null>(null);
	let dropped = false;
	const chaining = $derived(alt && crossed !== null);
	/** What the chain in flight adds when it is let go. */
	const chainAhead = $derived(chaining && machine ? unwired(machine, chained(crossed!)) : []);
	/** The chain's loose end: from the last box it crossed to the pointer, once the pointer is out of it. */
	const chainTail = $derived.by(() => {
		const last = chaining ? cardBox(flowNodes, crossed![crossed!.length - 1]) : null;
		if (!last || !tip || inBox(crossed![crossed!.length - 1], tip)) return null;
		return course(last, { ...tip, w: 0, h: 0 }).d;
	});
	/** End Flow's own gesture: it listens for the release on the document, and has no other way out. */
	function dropConnection(): void {
		dropped = true;
		document.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, clientX: pointer.x, clientY: pointer.y }));
	}
	function onConnectEnd(): void {
		const path = crossed;
		if (!dropped && alt && machine && path && path.length > 1) void connect(name, machine, chained(path), 'Chain states');
		crossed = tip = null;
	}
	function inBox(id: string, q: { x: number; y: number } | undefined): boolean {
		const b = cardBox(flowNodes, id);
		return !!b && !!q && q.x >= b.x && q.x <= b.x + b.w && q.y >= b.y && q.y <= b.y + b.h;
	}
	function boxAt(p: { x: number; y: number }): string | null {
		const q = screenToFlow?.(p);
		return flowNodes.find((n) => inBox(n.id, q))?.id ?? null;
	}
	function onConnect(c: Connection): false {
		// A chain is wired where the gesture ends, on a box or off one.
		if (dropped || alt || !c.source || !c.target || !machine) return false;
		const m = machine;
		const picked = selectedStates();
		const group = picked.length > 1;
		if (group && picked.includes(c.source) && picked.includes(c.target)) {
			void askAllToAll(c.source, c.target, picked);
		} else if (group && picked.includes(c.source)) {
			void connect(name, m, picked.map((s): [string, string] => [s, c.target!]), `Connect ${picked.length} states to ${m.states[c.target].name}`);
		} else if (group && picked.includes(c.target)) {
			void connect(name, m, picked.map((s): [string, string] => [c.source!, s]), `Connect ${m.states[c.source].name} to ${picked.length} states`);
		} else {
			void addTransition(c.source, c.target);
		}
		return false;
	}
	/** The target is one of the group: all to all among them, or this one line alone. */
	async function askAllToAll(from: string, to: string, picked: string[]): Promise<void> {
		const choice = await quickPick().ask(pointer, [
			{ id: 'all', label: `All to all among the ${picked.length} selected` },
			{ id: 'one', label: `${machine!.states[from].name} → ${machine!.states[to].name} only` }
		], 'Connect');
		if (choice === 'all') await connect(name, machine!, allToAll(picked), 'Connect all to all');
		else if (choice === 'one') await addTransition(from, to);
	}
	async function addTransition(from: string, to: string): Promise<void> {
		try {
			const r = await g.op<{ id: string }>('machine transition add', { machine: name, from, to });
			sel.setSelection(panelId, [], [r.id]);
		} catch (e) {
			notify().failure('Add transition', e);
		}
	}

	/** The one delete path, as ONE step: the selected transitions first, then the states, which take
	 * their own transitions with them. */
	function deleteSelection(): void {
		const nodes = flowNodes.filter((n) => sel.nodes(panelId).has(n.id));
		const edges = flowEdges.filter((e) => sel.edges(panelId).has(e.id));
		const gone = new Set(nodes.map((n) => n.id));
		void history().attempt('Delete selection', async (step) => {
			for (const e of edges) {
				if (!gone.has(e.source) && !gone.has(e.target)) await g.op('machine transition remove', { machine: name, id: e.id }, step);
			}
			for (const n of nodes) await g.op('machine state remove', { machine: name, name: n.id }, step);
		}, 'Delete');
	}

	// ---- copy and paste: the selected states and their transitions, as text on the clipboard and
	// in hand; a paste lands them under the pointer on the canvas, else a cell off, and selected.
	let held: string | null = null;
	async function copySelection(): Promise<string | null> {
		const picked = selectedStates();
		if (!machine || picked.length === 0) return null;
		held = JSON.stringify(fragmentOf(machine, picked));
		void copyText(held);
		return held;
	}
	async function pasteText(text: string | null): Promise<void> {
		const f = text ? parseFragment(text) : null;
		if (!f || !machine) return;
		const [p, from] = [rootEl?.matches(':hover') ? screenToFlow?.(pointer) : undefined, centroid(Object.values(f.states).map((s) => s.pos))];
		const offset = p ? [p.x - CARD_W / 2 - from[0], p.y - TITLE_Y - from[1]].map((v) => Math.round(v / GRID) * GRID) : [GRID * 2, GRID * 2];
		const names = await pasteFragment(name, f, offset as [number, number]);
		if (names.length) sel.setSelection(panelId, names, []);
	}
	function onPaste(e: ClipboardEvent): void {
		if (ws.activePanelId !== panelId || !isAppEvent(e)) return;
		const text = e.clipboardData?.getData('text/plain') ?? '';
		if (parseFragment(text) || held) {
			e.preventDefault();
			void pasteText(parseFragment(text) ? text : held);
		}
	}

	// ---- a box drag previews the state's place and lands it, on the grid, as one edit. A hold
	// that never moves leaves the box where it was. Carried beyond the canvas, a lone box is a
	// mapping, not a move: the box snaps back, a chip follows the pointer, and the target that
	// takes it is handed a playhead's variable for one of the state's attributes, picked from a
	// menu when there are several.
	const dragOrigin = new Map<string, { x: number; y: number }>();
	// The state the engine carries, while it does.
	let lifted: string | null = null;

	/** The names of the attributes `state` sets, or of all of them: those a target of `tag` reads. */
	function attrsFor(state: string, tag: DragTag): string[] {
		const m = machine;
		if (!m) return [];
		const set = Object.keys(m.states[state]?.values ?? {});
		return (set.length > 0 ? set : Object.keys(m.attributes)).filter((a) => m.attributes[a] && formOf(m.attributes[a]) === tag).map((a) => m.attributes[a]?.name ?? a);
	}
	function stateSource(state: string): DragSource {
		const tags: DragTag[] = [];
		for (const tag of ['number', 'list', 'text'] as const) if (attrsFor(state, tag).length) tags.push(tag);
		return {
			key: state,
			tags,
			label: `sm('${machine?.name}').⟨playhead⟩_…`,
			home: rootEl?.querySelector('.svelte-flow') ?? rootEl,
			expression: (tag, at) => offer(state, tag, at)
		};
	}
	/** A variable of `state`'s for a target that takes `tag`: the one attribute it sets on the one
	 * playhead, or a pick. */
	function offer(state: string, tag: DragTag, at: { x: number; y: number }): string | null | Promise<string | null> {
		const m = machine;
		if (!m) return null;
		const playheads = Object.values(m.playheads).map((p) => p.name);
		const attrs = attrsFor(state, tag);
		if (playheads.length === 0) {
			notify().failure('Map state', 'no playhead travels this machine; add one in the state inspector');
			return null;
		}
		const choices = playheads.flatMap((ph) => attrs.map((a) => ({ ph, a })));
		const name = (c: { ph: string; a: string }): string => `sm('${m.name}').${c.ph}_${c.a}`;
		if (choices.length === 1) return name(choices[0]);
		return quickPick().ask(at, choices.map((c) => ({ id: name(c), label: playheads.length > 1 ? `${c.ph}.${c.a}` : c.a })), `Attribute of ${m.states[state]?.name}`);
	}
	/** The box back where its drag began, the preview with it. */
	function revert(n: Node): void {
		const o = dragOrigin.get(n.id);
		if (!o) return;
		pinned.set(n.id, o);
		flowNodes = flowNodes.map((f) => (f.id === n.id ? { ...f, position: o } : f));
		g.previewState(name, n.id, { pos: [o.x, o.y] });
	}
	function snapped(n: Node): [number, number] {
		const o = dragOrigin.get(n.id);
		if (o && o.x === n.position.x && o.y === n.position.y) return [o.x, o.y];
		return [Math.round(n.position.x / GRID) * GRID, Math.round(n.position.y / GRID) * GRID];
	}
	function onNodeDragStart(args: { nodes: Node[]; event: MouseEvent | TouchEvent }): void {
		for (const n of args.nodes) dragOrigin.set(n.id, { x: n.position.x, y: n.position.y });
		const p = eventPoint(args.event);
		if (args.nodes.length !== 1 || !p) return;
		lifted = args.nodes[0].id;
		engine.begin(stateSource(lifted), { x: p.clientX, y: p.clientY });
	}
	function onNodeDrag(args: { nodes: Node[]; event: MouseEvent | TouchEvent }): void {
		if (lifted) {
			const p = eventPoint(args.event);
			const live = p ? engine.move({ x: p.clientX, y: p.clientY }) : null;
			if (!live || !live.inHome) return revert(args.nodes[0]);
		}
		for (const n of args.nodes) {
			const [x, y] = snapped(n);
			pinned.set(n.id, { x, y });
			g.previewState(name, n.id, { pos: [x, y] });
		}
		flowNodes = flowNodes.map((n) => {
			const p = pinned.get(n.id);
			return p && args.nodes.some((d) => d.id === n.id) ? { ...n, position: p } : n;
		});
	}
	function onNodeDragStop(args: { nodes: Node[]; event: MouseEvent | TouchEvent }): void {
		if (lifted) {
			lifted = null;
			const p = eventPoint(args.event);
			const out = p ? engine.drop({ x: p.clientX, y: p.clientY }) : null;
			if (!out?.inHome) {
				revert(args.nodes[0]);
				pinned.delete(args.nodes[0].id);
				return;
			}
		}
		const moves = args.nodes.map((n) => [n.id, snapped(n)] as const);
		for (const [id, [x, y]] of moves) pinned.set(id, { x, y });
		void history().attempt('Move selection', async (step) => {
			for (const [id, pos] of moves) await g.op('machine state edit', { machine: name, name: id, pos }, step);
		}, 'Move state').finally(() => moves.forEach(([id]) => pinned.delete(id)));
	}

	/** The keys of the active panel, outside its text fields and dialogs: Escape drops a lift or the
	 * selection, Delete takes the selection, Ctrl+C copies it, Ctrl+D duplicates it, Ctrl+A takes
	 * every box. Nothing reaches a panel that is not the active one. */
	function onKeydown(e: KeyboardEvent): void {
		alt = e.altKey;
		if (ws.activePanelId !== panelId || !isAppEvent(e)) return;
		const selected = sel.nodes(panelId).size || sel.edges(panelId).size;
		const mod = e.ctrlKey || e.metaKey;
		if (e.key === 'Escape' && selected) {
			sel.clear(panelId);
			e.preventDefault();
		} else if ((e.key === 'Delete' || e.key === 'Backspace') && selected) {
			e.preventDefault();
			deleteSelection();
		} else if (mod && e.key.toLowerCase() === 'c' && selected) {
			e.preventDefault();
			void copySelection();
		} else if (mod && e.key.toLowerCase() === 'd' && selected) {
			e.preventDefault();
			void copySelection().then(pasteText);
		} else if (mod && e.key.toLowerCase() === 'a' && machine) {
			e.preventDefault();
			sel.setSelection(panelId, Object.keys(machine.states), []);
			void tick().then(reassertSelection);
		}
	}

	// The canvas mounts with the machine, so its gestures bind as it appears.
	$effect(() => {
		const root = rootEl;
		if (!root) return;
		const offs = [
			on(root, 'pointerdown', (e: PointerEvent) => (touching = e.pointerType === 'touch')),
			on(root, 'pointermove', (e: PointerEvent) => {
				pointer = { x: e.clientX, y: e.clientY };
				alt = e.altKey;
				if (crossed) {
					tip = screenToFlow?.(pointer) ?? null;
					const over = boxAt(pointer);
					if (over && crossed[crossed.length - 1] !== over) crossed = [...crossed, over];
				}
			}),
			// Before Flow's own keys: to the focused box, Escape is a selection key.
			on(document, 'keydown', (e: KeyboardEvent) => {
				if (e.key !== 'Escape' || !crossed) return;
				e.preventDefault();
				e.stopPropagation();
				dropConnection();
			}, { capture: true }),
			on(document, 'keydown', onKeydown),
			on(document, 'keyup', (e: KeyboardEvent) => (alt = e.altKey)),
			on(document, 'paste', onPaste)
		];
		return () => offs.forEach((off) => off());
	});
</script>


<div class="wrap" class:chaining data-testid="machine-panel" data-machine={machine?.name ?? ''}>
	<InstanceBar testid="machine-tabs" items={tabs} active={name} onSelect={choose} onAdd={() => void create()} onRename={rename}
		onClose={(m) => void remove(m)} />
	{#if machine}
		<FlowCanvas
			{panelId}
			bind:root={rootEl}
			bind:nodes={flowNodes}
			bind:edges={flowEdges}
			bind:screenToFlow
			fitWhen={() => Object.keys(machine.states).length > 0}
			onHold={(at) => addState({ x: at.clientX, y: at.clientY })}
			{nodeTypes}
			{edgeTypes}
			connectionMode={ConnectionMode.Loose}
			connectionLineType={ConnectionLineType.Straight}
			connectionRadius={0}
			onbeforeconnect={onConnect}
			onconnectstart={(_, p) => {
				dropped = false;
				crossed = p.nodeId ? [p.nodeId] : null;
			}}
			onconnectend={onConnectEnd}
			onnodedragstart={onNodeDragStart}
			onnodedrag={onNodeDrag}
			onnodedragstop={onNodeDragStop}
			onnodeclick={({ node, event }) => {
				// A plain click is the whole selection, the transition included, as Flow itself has it.
				if (modifier(event) || sel.multiSelect) sel.clickNode(panelId, node.id, true);
				else sel.setSelection(panelId, [node.id], []);
				void tick().then(reassertSelection);
			}}
			onedgepointerenter={({ edge }) => hover.overTransition(name, edge.id)}
			onedgepointerleave={() => hover.clear()}
			onedgeclick={({ edge, event }) => {
				sel.clickEdge(panelId, edge.id, modifier(event));
				void tick().then(reassertSelection);
			}}
			onselectionend={() => sel.setSelection(panelId, flowNodes.filter((n) => n.selected).map((n) => n.id), flowEdges.filter((e) => e.selected).map((e) => e.id))}
			onpaneclick={onPaneClick}
		>
			{#snippet controls()}
				<!-- The manager puts the states on a ring. The camera stays; the fit button frames. -->
				<ControlButton title="Arrange the states on a ring" aria-label="Arrange" data-testid="arrange" onclick={() => void call('machine arrange', {})}>
					<Icon name="workflow" />
				</ControlButton>
				<span bind:this={addAnchor}>
					<ControlButton title="Add several states at once" aria-label="Add states" data-testid="add-states" onclick={() => (adding = !adding)}>
						<Icon name="plus" />
					</ControlButton>
				</span>
			{/snippet}
			{#snippet inside()}
				<ViewportPortal target="front">
					<PlayheadDots m={machine} nodes={flowNodes} />
					{#if chainTail}
						<svg class="chain-tail" width="1" height="1" data-testid="chain-tail"><path d={chainTail} /></svg>
					{/if}
				</ViewportPortal>
				<!-- The canvas's corner: the seed of the random draws, a label until it is pressed, and the reset. -->
				<Panel position="top-right" class="corner">
					<span class="seed" title="Starts the random draws, so a run repeats">
						<span class="seed-label">seed</span>
						<RenameField value={String(machine.seed ?? 0)} valid={(text) => /^\d+$/.test(text) && Number.isSafeInteger(Number(text))}
							onRename={(text) => void call('machine edit', { seed: Number(text) })} label="seed" testid="machine-seed" />
					</span>
					<IconButton variant="ghost" size="sm" label="Reset the playheads" title="Put every playhead back in its start state" data-testid="machine-reset"
						onclick={() => void call('machine reset', {})}><Icon name="refresh-cw" /></IconButton>
				</Panel>
			{/snippet}
			{#snippet empty()}
				<EmptyState>
					{#snippet title()}No states yet{/snippet}
					{#snippet hint()}Double-click or hold the canvas to add one; drag from a box's edge to another box for a transition.{/snippet}
				</EmptyState>
			{/snippet}
			<Popover anchor={addAnchor} open={adding} onDismiss={() => (adding = false)} flip role="dialog" aria-label="Add states" data-testid="add-states-menu">
				<FieldGrid>
					<Field label="states" row>
						<NumberInput value={addCount} min={1} max={64} step={1} aria-label="how many" data-testid="add-states-count" onChange={(v) => (addCount = v)} />
					</Field>
					<Field label="chain" doc="Each to the next; from the selected state when one is selected" row>
						<Toggle value={addChain} aria-label="chain them" data-testid="add-states-chain" onChange={(v) => (addChain = v)} />
					</Field>
					<span class="add-go"><Button size="sm" data-testid="add-states-go" onclick={() => void addMany()}>add</Button></span>
				</FieldGrid>
			</Popover>
			<SidePane {subject} {panelId}>
				{#snippet children(shown)}
					<MachineInspector {name} m={machine} subject={shown} {panelId} />
				{/snippet}
			</SidePane>
		</FlowCanvas>
	{/if}
</div>

<style>
	/* The bar, then the canvas in whatever is left. */
	.wrap {
		display: grid;
		grid-template-rows: auto minmax(0, 1fr);
		height: 100%;
	}
	/* The corner, ghosted over the canvas as the inspector's switch is, and left of that switch
	   while it shows. `margin: 0`: Flow's own panel margin would stack on these offsets. */
	.wrap :global(.svelte-flow__panel.corner) {
		display: flex;
		align-items: center;
		gap: var(--space-2);
		margin: 0;
		top: 10px;
		right: 10px;
		min-height: var(--hit);
		opacity: 0.5;
		transition: opacity var(--dur-fast) var(--ease);
	}
	.wrap :global(.svelte-flow__panel.corner:hover),
	.wrap :global(.svelte-flow__panel.corner:focus-within) {
		opacity: 1;
	}
	.wrap :global(.flow-canvas:has(> .inspector-toggle) .svelte-flow__panel.corner) {
		right: calc(10px + var(--hit) + var(--space-2));
	}
	.seed {
		display: inline-flex;
		align-items: baseline;
		gap: var(--space-2);
	}
	.seed-label {
		color: var(--text-muted);
	}
	.seed :global(.rename) {
		width: 6em;
	}
	/* A chain's loose end stands in for Flow's own line, which runs from the first box. */
	.wrap.chaining :global(.svelte-flow__connection) {
		display: none;
	}
	.chain-tail {
		position: absolute;
		left: 0;
		top: 0;
		overflow: visible;
		pointer-events: none;
	}
	.chain-tail path {
		fill: none;
		stroke: var(--accent);
		stroke-width: 2;
		stroke-linecap: round;
		stroke-dasharray: 6 6;
	}
	.add-go {
		grid-column: 2;
		justify-self: end;
	}
</style>
