import type { Component } from 'svelte';
import { registerPanel, type PanelProps } from 'panelty';
import { PANEL_TYPES, type PanelTypeId } from '$lib/api/vocab';
import { harnesses } from '$lib/stores/harness.svelte';
import EmptyPanel from './EmptyPanel.svelte';
import NodeEditorPanel from './NodeEditorPanel.svelte';
import InspectorPanel from './InspectorPanel.svelte';
import ViewerPanel from './ViewerPanel.svelte';
import ConsolePanel from './HostConsolePanel.svelte';
import VariablesPanel from './VariablesPanel.svelte';
import ControlPanel from './ControlPanel.svelte';
import MachinePanel from './MachinePanel.svelte';
import TimelinePanel from './TimelinePanel.svelte';
import AgentPanel from './HostAgentPanel.svelte';
import RecorderPanel from './HostRecorderPanel.svelte';

const components: Record<PanelTypeId, Component<PanelProps>> = {
	empty: EmptyPanel,
	'node-editor': NodeEditorPanel,
	inspector: InspectorPanel,
	viewer: ViewerPanel,
	console: ConsolePanel,
	variables: VariablesPanel,
	control: ControlPanel,
	machine: MachinePanel,
	timeline: TimelinePanel,
	agent: AgentPanel,
	recorder: RecorderPanel
};

/** Panel types that answer their own ✕: closing an agent view must not silently kill the agent. */
const confirmClose: Partial<Record<PanelTypeId, (panelId: string) => boolean>> = {
	agent: (panelId) => {
		const id = harnesses().instanceFor(panelId);
		if (!id) return false;
		harnesses().requestClose(id, panelId);
		return true;
	}
};

export function registerAppPanels(): void {
	for (const t of PANEL_TYPES) {
		registerPanel({
			id: t.id,
			title: t.title,
			icon: t.icon,
			component: components[t.id],
			confirmClose: confirmClose[t.id]
		});
	}
}
