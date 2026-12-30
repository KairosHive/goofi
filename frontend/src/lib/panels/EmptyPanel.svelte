<script lang="ts">
	import { listPanelTypes, type PanelProps } from 'panelty';
	import { workspace } from 'panelty';
	import { EMPTY_PANEL_TYPE } from '#lib/api/vocab.ts';
	import { ChoiceGrid, EmptyState, type Choice } from '#lib/ui/index.ts';

	let { panelId }: PanelProps = $props();
	const ws = workspace();

	const choices: Choice[] = listPanelTypes()
		.filter((t) => t.id !== EMPTY_PANEL_TYPE)
		.map((t) => ({
			id: t.id,
			label: t.title,
			icon: t.icon,
			title: t.title,
			choose: () => ws.setType(panelId, t.id)
		}));
</script>

<div class="launcher" data-testid="empty-panel">
	<ChoiceGrid {choices}>
		{#snippet head()}
			<EmptyState>
				{#snippet title()}Choose panel content{/snippet}
			</EmptyState>
		{/snippet}
	</ChoiceGrid>
</div>
