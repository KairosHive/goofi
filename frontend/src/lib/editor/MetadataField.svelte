<script lang="ts">
	import { Icon } from '#lib/ui/index.ts';

	let { name, body, inline }: { name: string; body: string; inline: string } = $props();
	const bodyId = $props.id();
	const firstLine = $derived(inline.split(/\r?\n/, 1)[0]);
	const multiline = $derived(firstLine.length < inline.length);
	let preview = $state<HTMLSpanElement>();
	let overflow = $state(false);
	const expandable = $derived(multiline || overflow);
	// A value that stops being expandable closes.
	let open = $derived((void expandable, false));

	function measure(): void {
		if (preview) overflow = preview.scrollWidth > preview.clientWidth;
	}

	// A ResizeObserver sees the box, not the text: a value that shortens in place re-measures here.
	$effect(() => {
		firstLine;
		measure();
	});
	$effect(() => {
		if (!preview) return;
		const observer = new ResizeObserver(measure);
		observer.observe(preview);
		return () => observer.disconnect();
	});
</script>

{#snippet row()}
	<span class="disclosure-caret" class:available={expandable} class:open><Icon name="chevron-right" /></span>
	<span class="key">{name}</span>
	<!-- Keep the inline space measurable while the value is shown below. -->
	<span class="preview" class:concealed={open} aria-hidden={open} bind:this={preview}>{firstLine}{multiline ? '…' : ''}</span>
{/snippet}

<div class="meta-field" data-meta-key={name}>
	{#if expandable}
		<button class="row" type="button" aria-expanded={open} aria-controls={bodyId} onclick={() => (open = !open)}>
			{@render row()}
		</button>
	{:else}
		<div class="row">{@render row()}</div>
	{/if}
	{#if open}
		<div id={bodyId} class="value">{body}</div>
	{/if}
</div>

<style>
	.row {
		display: flex;
		align-items: baseline;
		gap: var(--space-5);
		width: 100%;
		padding: var(--space-2) var(--space-1);
		border: none;
		background: transparent;
		text-align: left;
		font-family: var(--font-mono);
		font-size: var(--fs-small);
		border-radius: var(--radius-sm);
	}
	button.row {
		cursor: pointer;
	}
	button.row:hover {
		background: var(--surface-2);
	}
	.disclosure-caret {
		align-self: center;
		visibility: hidden;
	}
	.disclosure-caret.available {
		visibility: visible;
	}
	.key {
		flex: 0 1 auto;
		min-width: 0;
		overflow-wrap: anywhere;
		color: var(--text);
		font-weight: 600;
	}
	.preview {
		flex: 1 1 0;
		min-width: 0;
		color: var(--text-muted);
		font-size: var(--fs-micro);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: pre;
	}
	.preview.concealed {
		visibility: hidden;
	}
	.value {
		font-family: var(--font-mono);
		font-size: var(--fs-micro);
		color: var(--text-dim);
		white-space: pre-wrap;
		overflow-wrap: anywhere;
		padding: var(--space-1) 0 var(--space-3) var(--space-7);
	}
</style>
