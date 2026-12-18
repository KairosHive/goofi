<!-- The score's transition lane: an arc and a summary chip for each transition of what is selected
     or under the pointer, and nothing else. A click on a chip selects its transition. -->
<script lang="ts">
	import type { MachineView } from '$lib/crdt/graphDoc';
	import { machineHover } from './hover.svelte';
	import { summary, touches } from './model';
	import { SCORE } from './layout';

	let {
		name,
		m,
		order,
		centres,
		width,
		picked,
		states,
		onPick
	}: {
		name: string;
		m: MachineView;
		order: string[];
		/** Each column's centre in px, in column order. */
		centres: number[];
		width: number;
		/** The selected transitions, and the selected states. */
		picked: ReadonlySet<string>;
		states: ReadonlySet<string>;
		onPick: (id: string, e: MouseEvent) => void;
	} = $props();

	const hover = machineHover();
	const LANE_H = SCORE.lane;
	const BASE = LANE_H - 4;
	const at = (state: string): number => centres[order.indexOf(state)] ?? -1;

	/** Each drawn transition: its path, where its chip sits, and whether it is a `*`. */
	const arcs = $derived.by(() => {
		const out: { id: string; d: string; x: number; y: number; any: boolean }[] = [];
		const seen = new Map<string, number>();
		for (const [id, t] of Object.entries(m.transitions)) {
			const to = at(t.to);
			if (to < 0) continue;
			if (t.from === '*') {
				out.push({ id, d: `M ${to} 4 L ${to} ${BASE - 6}`, x: to, y: 10, any: true });
				continue;
			}
			const from = at(t.from);
			if (from < 0) continue;
			// Parallel arcs between one pair climb a little further each, so their chips clear.
			const key = [t.from, t.to].sort().join('|');
			const k = seen.get(key) ?? 0;
			seen.set(key, k + 1);
			if (t.from === t.to) {
				const r = 10 + k * 6;
				out.push({ id, d: `M ${from - r} ${BASE} A ${r} ${r} 0 1 1 ${from + r} ${BASE}`, x: from, y: BASE - r - 4, any: false });
				continue;
			}
			const span = Math.abs(to - from);
			const h = Math.min(BASE - 8, 12 + span * 0.12 + k * 8);
			const mid = (from + to) / 2;
			const dir = to > from ? 1 : -1;
			const tip = `M ${to - dir * 6} ${BASE - 5} L ${to} ${BASE} L ${to - dir * 6} ${BASE + 2}`;
			// The chip sits seven tenths of the way along the quadratic, toward the column it enters.
			const s = 0.7;
			const cx = (1 - s) * (1 - s) * from + 2 * (1 - s) * s * mid + s * s * to;
			const cy = (1 - s) * (1 - s) * BASE + 2 * (1 - s) * s * (BASE - 2 * h) + s * s * BASE;
			out.push({ id, d: `M ${from} ${BASE} Q ${mid} ${BASE - 2 * h} ${to} ${BASE} ${tip}`, x: cx, y: cy, any: false });
		}
		return out;
	});

	/** How an arc shows: `picked` itself, `selected` by a state it touches, or `hovered`, the
	 * faintest, by the pointer on it or on such a state. One with none of these is not drawn. */
	const tierOf = (id: string): 'picked' | 'selected' | 'hovered' | null => {
		const t = m.transitions[id];
		if (picked.has(id)) return 'picked';
		if (touches(t, states)) return 'selected';
		const over = hover.stateIn(name);
		return hover.litTransition(name, id) || (over !== null && touches(t, new Set([over]))) ? 'hovered' : null;
	};
	const shown = $derived(arcs.flatMap((a) => {
		const tier = tierOf(a.id);
		return tier ? [{ ...a, tier }] : [];
	}));
</script>

<div class="lane" style={`width: ${width}px; height: ${LANE_H}px`} data-testid="transition-lane">
	<svg {width} height={LANE_H} aria-hidden="true">
		{#each shown as a (a.id)}
			<path class={`arc ${a.tier}`} d={a.d} />
		{/each}
	</svg>
	{#each shown as a (a.id)}
		<button type="button" class={`chip ${a.tier}`} class:any={a.any}
			style={`left: ${a.x}px; top: ${a.y}px`} title={`${m.states[m.transitions[a.id].from]?.name ?? '*'} → ${m.states[m.transitions[a.id].to]?.name}: its settings`} data-testid={`arc-${a.id}`} data-tier={a.tier}
			onclick={(e) => onPick(a.id, e)}>{a.any ? 'any' : summary(m, a.id)}</button>
	{/each}
</div>

<style>
	.lane {
		position: relative;
		flex: 0 0 auto;
	}
	svg {
		display: block;
		overflow: visible;
	}
	.arc {
		fill: none;
		stroke: var(--text);
		stroke-width: 1.5;
		stroke-linecap: round;
		stroke-linejoin: round;
	}
	.arc.hovered {
		stroke: var(--text-muted);
		opacity: 0.6;
	}
	.arc.picked {
		stroke: var(--accent);
		stroke-width: 2;
	}
	.chip {
		position: absolute;
		transform: translate(-50%, -50%);
		max-width: 6rem;
		padding: 0 var(--space-2);
		border: 1px solid var(--border);
		border-radius: 999px;
		background: var(--surface-2);
		color: var(--text);
		font: inherit;
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		line-height: 1.4;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		cursor: pointer;
	}
	.chip.any,
	.chip.hovered {
		color: var(--text-muted);
	}
	.chip:hover,
	.chip.picked {
		border-color: var(--accent);
	}
	.chip.picked {
		background: var(--accent-fill);
	}
</style>
