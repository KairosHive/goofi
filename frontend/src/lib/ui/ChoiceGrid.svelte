<!-- ChoiceGrid — the icon-over-label tile grid an empty surface offers its choices with. It fills
     the box it is given and shows every tile whole: it picks the even rows that keep the tiles
     largest, shaped like the box, and shrinks the tiles when the box holds no arrangement. -->
<script module lang="ts">
	/** One tile; `id` keys the list. */
	export interface Choice {
		id: string;
		label: string;
		icon?: string;
		/** Native tooltip: what the label had no room for. */
		title?: string;
		testid?: string;
		choose: () => void;
	}

	/** A tile's box and the gap between two, in rem. The gap is the margin round the grid too. */
	const TILE = { w: 7.5, h: 5.5, gap: 0.625 } as const;

	/** The columns and the tile scale that show `n` tiles whole in `w` by `h` rem. Each count of
	 * rows takes its fewest columns, so the rows are even: then the largest tiles, the fullest
	 * last row, and the shape most like the box, in that order. */
	function fitTiles(n: number, w: number, h: number): { cols: number; scale: number } {
		let best = { cols: 1, scale: n === 0 ? 1 : 0, holes: Infinity, skew: Infinity };
		for (let rows = 1; rows <= n; rows++) {
			const cols = Math.ceil(n / rows);
			const gw = cols * TILE.w + (cols - 1) * TILE.gap;
			const gh = rows * TILE.h + (rows - 1) * TILE.gap;
			const scale = Math.max(0, Math.min(1, w / gw, h / gh));
			const holes = Math.ceil(n / cols) * cols - n;
			const skew = w > 0 && h > 0 ? Math.abs(Math.log(gw / gh / (w / h))) : 0;
			const same = Math.abs(scale - best.scale) <= 1e-6;
			if (scale > best.scale + 1e-6 || (same && (holes < best.holes || (holes === best.holes && skew < best.skew)))) best = { cols, scale, holes, skew };
		}
		return best;
	}
</script>

<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import { Icon } from 'panelty';

	let {
		choices,
		head,
		class: klass = '',
		...rest
	}: HTMLAttributes<HTMLDivElement> & {
		choices: Choice[];
		/** What stands over the tiles; it leaves when the tiles need its room. */
		head?: Snippet;
	} = $props();

	let w = $state(0);
	let h = $state(0);
	let headH = $state(0);
	let rem = $state(16);
	$effect(() => {
		rem = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;
	});
	// Unmeasured, the tiles are full size. Measured, the head stays while the tiles keep that size.
	const layout = $derived.by(() => {
		if (w === 0 || h === 0) return { cols: Math.min(3, choices.length) || 1, scale: 1, head: true };
		const margin = 2 * TILE.gap;
		const room = (taken: number): { cols: number; scale: number } => fitTiles(choices.length, w / rem - margin, (h - taken) / rem - margin);
		const under = room(headH);
		return headH === 0 || under.scale >= 1 ? { ...under, head: true } : { ...room(0), head: false };
	});
</script>

<div {...rest} class={`ui-choice-grid ${klass}`.trim()} bind:clientWidth={w} bind:clientHeight={h}
	style={`--cols: ${layout.cols}; --s: ${layout.scale}; --tile-w: ${TILE.w}rem; --tile-h: ${TILE.h}rem; --tile-gap: ${TILE.gap}rem`}>
	{#if head}
		<div class="head" class:out={!layout.head} bind:clientHeight={headH}>{@render head()}</div>
	{/if}
	<div class="tiles">
		{#each choices as c (c.id)}
			<button class="choice" title={c.title ?? c.label} data-testid={c.testid} onclick={c.choose}>
				<span class="icon"><Icon name={c.icon ?? 'square-dashed'} /></span>
				<span class="label">{c.label}</span>
			</button>
		{/each}
	</div>
</div>

<style>
	.ui-choice-grid {
		position: relative;
		flex: 1 1 0;
		align-self: stretch;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		box-sizing: border-box;
		width: 100%;
		height: 100%;
		min-width: 0;
		min-height: 0;
		overflow: hidden;
	}
	.head {
		flex: 0 0 auto;
		max-width: 100%;
	}
	/* Out of the flow, and still measured: the head comes back when the box has its room again. */
	.head.out {
		position: absolute;
		left: 0;
		right: 0;
		visibility: hidden;
		pointer-events: none;
	}
	.tiles {
		flex: 0 0 auto;
		display: grid;
		grid-template-columns: repeat(var(--cols), calc(var(--tile-w) * var(--s)));
		grid-auto-rows: calc(var(--tile-h) * var(--s));
		gap: calc(var(--tile-gap) * var(--s));
	}
	/* A tile, not a Button, so it states its own face — a button inherits no font. */
	.choice {
		font: inherit;
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: center;
		gap: calc(var(--space-4) * var(--s));
		min-width: 0;
		min-height: 0;
		padding: calc(var(--space-3) * var(--s));
		overflow: hidden;
		background: var(--surface-1);
		border: 1px solid transparent;
		border-radius: var(--radius-md);
		color: var(--text);
		cursor: pointer;
		transition:
			border-color var(--dur-slow) var(--ease),
			background var(--dur-slow) var(--ease);
	}
	.choice:hover {
		border-color: var(--accent);
		background: var(--surface-2);
	}
	.icon {
		display: flex;
		font-size: calc(var(--fs-title) * var(--s));
		line-height: 1;
		color: var(--text-dim);
	}
	.label {
		max-width: 100%;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		font-size: calc(var(--fs-small) * var(--s));
		line-height: 1.2;
	}
</style>
