<script lang="ts">
	import type { PanelProps } from 'panelty';
	import HostOnly from './HostOnly.svelte';
	import ConsolePanel from './ConsolePanel.svelte';

	let props: PanelProps = $props();
</script>

<HostOnly inner={ConsolePanel} what="log" {...props} />
