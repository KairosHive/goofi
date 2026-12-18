<!-- Popover — an anchored, self-dismissing overlay portalled to <body> and clamped to the
     viewport. It hangs beneath an element or at a point. It imposes no role of its own; the
     consumer declares one through `...rest`. -->
<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import { portal, clampToViewport, overlayViewport } from 'panelty';
	import Catcher from './Catcher.svelte';

	type Point = { x: number; y: number; align?: 'start' | 'end' | 'center' };

	let {
		anchor,
		open,
		onDismiss,
		flip = false,
		catcher = true,
		class: klass = '',
		children,
		...rest
	}: HTMLAttributes<HTMLDivElement> & {
		/** The element the popover hangs beneath, or a client point that names the surface's left
		 * edge (`start`, the default), its right edge (`end`) or its centre (`center`). */
		anchor: HTMLElement | Point | null;
		open: boolean;
		onDismiss: () => void;
		/** Let the surface flip ABOVE a bottom-anchored trigger rather than shift up and cover it. */
		flip?: boolean;
		/** The layer under the surface that takes the press which dismisses it, so that press does
		 * nothing else. Off for a surface that is no place to act in, a tooltip, and for one whose
		 * anchor is typed into while it is open, a combobox's list. */
		catcher?: boolean;
		children?: Snippet;
	} = $props();

	let menuEl = $state<HTMLDivElement | null>(null);
	let pos = $state<{ left: number; top: number }>({ left: 0, top: 0 });
	// Hidden until the first measurement lands, so nothing flashes at (0,0).
	let placed = $state(false);

	$effect(() => {
		if (!open || !menuEl || !anchor) {
			placed = false;
			return;
		}
		const el = menuEl;
		const a = anchor;
		const place = (): void => {
			const m = el.getBoundingClientRect();
			const ar = a instanceof Element ? a.getBoundingClientRect() : pointRect(a, m);
			pos = clampToViewport(ar, { width: m.width, height: m.height }, overlayViewport(), { flip });
			placed = true;
		};
		// Re-measured on every resize, not once per open: the consumer's content can grow while open,
		// and so can the anchor.
		const ro = new ResizeObserver(place);
		ro.observe(el);
		if (a instanceof Element) ro.observe(a);
		// …and on every visual-viewport change: a soft keyboard shrinks the space without resizing us.
		const vv = window.visualViewport;
		vv?.addEventListener('resize', place);
		place();
		return () => {
			ro.disconnect();
			vv?.removeEventListener('resize', place);
		};
	});

	/** A point anchor as the degenerate rect the clamp hangs the surface `m` from. */
	function pointRect(p: Point, m: DOMRect): DOMRect {
		const left = p.align === 'end' ? p.x - m.width : p.align === 'center' ? p.x - m.width / 2 : p.x;
		const top = p.align === 'center' ? p.y - m.height / 2 : p.y;
		return new DOMRect(left, top, 0, 0);
	}

	/** Whether `t` is in this surface or in one opened over it — a picker's popover, a menu.
	 * Surfaces are portalled as they open, so those stand after it; the one it hangs from does not. */
	function holds(t: Element): boolean {
		const surface = t.closest('.ui-popover, .context-menu');
		return !!surface && !!menuEl && (surface === menuEl || (menuEl.compareDocumentPosition(surface) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0);
	}
	function onWindowPointerDown(e: PointerEvent): void {
		const t = e.target as Element | null;
		// The anchor is not "outside": its own onclick toggles, so a dismiss here would reopen.
		if (t && anchor instanceof Element && anchor.contains(t)) return;
		if (t && holds(t)) return;
		onDismiss();
	}
	function onWindowKeydown(e: KeyboardEvent): void {
		if (e.key !== 'Escape') return;
		// A key from inside reaches its element first: an editor's open completion takes the
		// Escape; the one it lets through dismisses, from `onInnerKeydown`.
		if (menuEl?.contains(e.target as Node)) return;
		// The topmost surface alone answers: one opened from this one is portalled after it.
		const open = document.querySelectorAll('.ui-popover');
		if (open[open.length - 1] !== menuEl) return;
		// Consumed, and capture-phase for it: no window-bubble listener beneath may also act on it.
		e.stopPropagation();
		onDismiss();
	}
	function onInnerKeydown(e: KeyboardEvent): void {
		if (e.key !== 'Escape' || e.defaultPrevented) return;
		e.stopPropagation();
		onDismiss();
	}
</script>

<!-- Both at capture: no element under the press, or under the key, can keep it from the surface. -->
<svelte:window
	onpointerdowncapture={open ? onWindowPointerDown : undefined}
	onkeydowncapture={open ? onWindowKeydown : undefined}
/>

<!-- One portalled element per block: Svelte tears a block down by walking siblings from its first
     node to its last, so a moved LAST node would take the anchor's neighbours instead. -->
{#if open && catcher}
	<Catcher />
{/if}
{#if open}
	<div
		{...rest}
		bind:this={menuEl}
		class={`ui-popover ${klass}`.trim()}
		style:left="{pos.left}px"
		style:top="{pos.top}px"
		style:visibility={placed ? 'visible' : 'hidden'}
		onkeydown={onInnerKeydown}
		use:portal
	>
		{@render children?.()}
	</div>
{/if}

<style>
	.ui-popover {
		position: fixed;
		z-index: var(--popover-z, var(--z-menu));
		min-width: var(--popover-min-width, 12rem);
		max-width: var(--popover-max-width, 90vw);
		padding: var(--popover-pad, var(--space-4));
		background: var(--popover-bg, var(--surface-2));
		border: var(--popover-border, 1px solid var(--border-strong));
		border-radius: var(--popover-radius, var(--radius-md));
		box-shadow: var(--popover-shadow, var(--shadow-2));
		color: var(--text);
		font-size: var(--fs-small);
	}
</style>
