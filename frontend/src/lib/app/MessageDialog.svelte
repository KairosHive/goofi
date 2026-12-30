<!-- MessageDialog — the app's general dialog: the title, the text and the buttons a caller set as
     `notify().dialog`. A button closes the dialog, then runs its own callback. -->
<script lang="ts">
	import { notify, type DialogButton } from '#lib/stores/notify.svelte.ts';
	import { Button, ConfirmDialog } from '#lib/ui/index.ts';

	const n = notify();

	function answer(button?: DialogButton): void {
		n.dialog = null;
		button?.onclick?.();
	}
</script>

<ConfirmDialog
	open={n.dialog !== null}
	question={n.dialog?.title ?? ''}
	detail={n.dialog?.text ?? ''}
	onClose={() => answer()}
	data-testid="message-dialog"
>
	{#each n.dialog?.buttons ?? [] as button (button.label)}
		<Button onclick={() => answer(button)}>{button.label}</Button>
	{/each}
</ConfirmDialog>
