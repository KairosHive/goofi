<!-- Per-slot viewer settings: a cog opening a Popover of the kind's settings, one under the
     other. Its role is `group`, not a menu: no row is a menuitem. -->
<script lang="ts">
	import { MODULES } from './registry';
	import type { SettingDescriptor } from './module';
	import type { ViewBinding } from './viewBinding';
	import { Field, FieldGrid, EmptyState, Icon, IconButton, NumberInput, Popover, ScrollArea, Select, Toggle } from '$lib/ui';

	let { binding }: { binding: ViewBinding } = $props();

	const schema = $derived(MODULES[binding.kind].settings);
	const settings = $derived(binding.settings);

	function visible(s: SettingDescriptor): boolean {
		return !s.showWhen || s.showWhen.anyOf.includes(settings[s.showWhen.key]);
	}

	let open = $state(false);
	let anchor = $state<HTMLElement | null>(null);

	function toggle(e: MouseEvent): void {
		// Not also a click on what hosts the button: a node header's collapse, a card's selection.
		e.stopPropagation();
		open = !open;
	}
</script>

<span class="vs-anchor" bind:this={anchor}>
	<IconButton variant="ghost" size="sm" class={open ? 'vs-cog on' : 'vs-cog'} label="viewer settings" aria-expanded={open} data-testid="viewer-settings-cog" onclick={toggle}>
		<Icon name="settings" />
	</IconButton>
	<Popover {anchor} {open} onDismiss={() => (open = false)} role="group" aria-label="viewer settings" class="vs-menu" data-testid="viewer-settings-menu">
		<div class="vs-body">
			<ScrollArea>
				{#if schema.length === 0}
					<EmptyState>
						{#snippet hint()}No settings{/snippet}
					</EmptyState>
				{/if}
				<FieldGrid>
					{#each schema.filter(visible) as s (s.key)}
						<Field label={s.label} row>
							{#if s.type === 'toggle'}
								<Toggle value={settings[s.key] as boolean} onChange={(v) => binding.setSetting(s.key, v)} />
							{:else if s.type === 'select'}
								<Select
									options={s.options ?? []}
									value={settings[s.key] as string}
									onChange={(v) => binding.setSetting(s.key, v)}
								/>
							{:else}
								<NumberInput
									value={settings[s.key] as number}
									onChange={(v) => binding.setSetting(s.key, v)}
									min={s.min}
									max={s.max}
									step={s.step ?? 1}
								/>
							{/if}
						</Field>
					{/each}
				</FieldGrid>
			</ScrollArea>
		</div>
	</Popover>
</span>

<style>
	.vs-anchor {
		display: inline-flex;
	}
	:global(.vs-menu) {
		--popover-min-width: 0;
		/* The menu overhangs a small button, which Popover's default --radius-md rounds too much. */
		--popover-radius: var(--radius-sm);
		max-height: 70dvh;
		display: flex;
		flex-direction: column;
	}
	/* Popover owns the surface's style, so the width rides a body inside it. */
	.vs-body {
		display: flex;
		flex-direction: column;
		min-height: 0;
		width: 232px;
		max-width: calc(100dvw - 2 * var(--space-6));
	}
	/* The frozen node header wants the bare 16px glyph, not the 28px --hit box. Scoped through
	   `.vs-anchor` because a fully-`:global()` rule only TIES the primitive's, across CSS chunks. */
	.vs-anchor :global(.vs-cog) {
		min-width: 16px;
		min-height: 16px;
		color: var(--text-muted);
	}
	.vs-anchor :global(.vs-cog.on) {
		color: var(--text);
	}
	/* Hover half gated on real hover; the OPEN half above stays unconditional, as it reports state. */
	@media (hover: hover) {
		.vs-anchor :global(.vs-cog:hover) {
			color: var(--text);
		}
	}
	/* Real chrome lets the cog's box take the coarse floor; `--vs-cog-box` is the frozen 24px slot
	   header's opt-out, where a 44px box would hang out of the node. */
	@media (hover: none) and (pointer: coarse) {
		.vs-anchor :global(.vs-cog) {
			min-width: var(--vs-cog-box, var(--hit));
			min-height: var(--vs-cog-box, var(--hit));
		}
		.vs-anchor :global(.vs-cog::after) {
			inset: calc((var(--node-u) - 100%) / -2);
		}
	}
</style>
