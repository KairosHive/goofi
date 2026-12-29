<!-- DisplacedDialog — the notice a patch gives when it opened while a copy or a parent of it
     was open: it is in a new workspace directory, so an agent finds no earlier conversation. -->
<script lang="ts">
	import { graph } from '$lib/stores/graph.svelte';
	import { Button, ConfirmDialog } from '$lib/ui';

	const g = graph();
</script>

<ConfirmDialog
	open={g.displaced}
	question="This patch is already open"
	detail="A copy or a parent of this patch is already open, so this one opened in a new workspace directory. Agent conversations from previous sessions are not kept."
	onClose={() => (g.displaced = false)}
	data-testid="displaced-dialog"
>
	<Button data-testid="displaced-ok" onclick={() => (g.displaced = false)}>OK</Button>
</ConfirmDialog>
