<script lang="ts">
	import type { PanelProps } from 'panelty';
	import HostOnly from './HostOnly.svelte';
	import RecorderPanel from './RecorderPanel.svelte';

	let props: PanelProps = $props();
</script>

<HostOnly inner={RecorderPanel} what="recordings" {...props} />
