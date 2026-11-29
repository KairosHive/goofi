<!-- ContextMenu — panelty's menu over a `Catcher`: the press that closes it does nothing else. It
     opens at a bound `menu`, and a close clears it unless `onClose` takes the close. -->
<script lang="ts">
	import type { ComponentProps } from 'svelte';
	import { ContextMenu, type MenuItem } from 'panelty';
	import Catcher from './Catcher.svelte';

	type Props = Partial<Omit<ComponentProps<typeof ContextMenu>, 'x' | 'y' | 'items'>>;
	let { menu = $bindable(), ...props }: Props & { menu: { x: number; y: number; items: MenuItem[] } | null } = $props();
</script>

{#if menu}
	<Catcher />
	<ContextMenu x={menu.x} y={menu.y} items={menu.items} onClose={() => (menu = null)} {...props} />
{/if}
