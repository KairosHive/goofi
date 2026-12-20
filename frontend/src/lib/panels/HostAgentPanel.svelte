<script lang="ts">
	import type { PanelProps } from 'panelty';
	import HostOnly from './HostOnly.svelte';
	import AgentPanel from './AgentPanel.svelte';

	let props: PanelProps = $props();
</script>

<HostOnly inner={AgentPanel} what="agents" {...props} />
