<!-- SharePanel — the host's Share button and the popover behind it: open the guest door, make an
     invite link for a role, see who holds a session, send one away, close the door. A guest's
     page never mounts this: the share is the host's alone. -->
<script lang="ts">
	import { share } from '$lib/stores/share.svelte';
	import { presence } from '$lib/stores/presence.svelte';
	import { copyText } from '$lib/clipboard';
	import type { ShareRole } from '$lib/api/control';
	import { Button, IconButton, Icon, Popover, Segmented, StatusDot, Toggle, Select } from '$lib/ui';

	const s = share();
	const pr = presence();

	let open = $state(false);
	let button = $state<HTMLElement | null>(null);
	let tunnel = $state(true);
	let role = $state<ShareRole>('editor');
	let uses = $state('1');
	let copied = $state(false);

	const st = $derived(s.status);
	const guests = $derived(st.guests ?? []);
	const waiting = $derived((st.invites ?? []).reduce((n, i) => n + i.uses, 0));
	/** A guest is online while one of its browsers holds a presence socket. */
	const online = $derived(new Map(pr.peers.filter((p) => p.guest != null).map((p) => [p.guest as number, p.hue])));

	const ROLES = [
		{ id: 'editor', label: 'Editor', testid: 'share-role-editor' },
		{ id: 'viewer', label: 'Viewer', testid: 'share-role-viewer' }
	];
	const SAYS: Record<ShareRole, string> = {
		editor:
			'Adds, wires and tunes the nodes that stay inside the patch, and turns the knobs of the ones that reach out (sound, devices, network). Writes no code, opens no file, saves nothing, undoes only their own steps.',
		viewer: 'Watches the patch live, with pointers. Changes nothing.'
	};

	/** Where the door can be reached, and how well, in a few words. */
	const reach = $derived.by((): { tone: 'success' | 'warning' | 'danger'; text: string } => {
		const t = st.tunnel;
		if (!t) return { tone: 'success', text: 'This computer only' };
		if (!t.running) return { tone: 'danger', text: 'The tunnel ended: guests are cut' };
		if (!t.connected) return { tone: 'warning', text: 'Connecting to Cloudflare…' };
		return { tone: 'success', text: 'Online' };
	});

	async function copy(): Promise<void> {
		if (!s.link) return;
		copied = await copyText(s.link.url);
		if (copied) setTimeout(() => (copied = false), 1500);
	}

	function since(ms: number): string {
		return new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
	}
</script>

<span bind:this={button} class="share-trigger">
	<Button
		variant="ghost"
		size="sm"
		style={st.open ? '--panelty-btn-ink: var(--accent)' : ''}
		data-testid="topbar-share"
		aria-haspopup="dialog"
		aria-expanded={open}
		title={st.open ? `Shared: ${guests.length} guest${guests.length === 1 ? '' : 's'}` : 'Share this patch'}
		onclick={() => (open = !open)}
		><Icon name="globe" />{#if st.open}{guests.length}{:else}Share{/if}</Button
	>
</span>

<Popover anchor={button} {open} onDismiss={() => (open = false)} role="dialog" aria-label="Share this patch" class="share-pop" data-testid="share-panel">
	<div class="share">
		{#if !st.open}
			<h3>Share this patch</h3>
			<p class="muted">
				Guests join through a link you send. They reach the patch, never this computer: no code, no files, no
				terminal, no agents. The patch is saved to a checkpoint first.
			</p>
			<label class="row">
				<Toggle value={tunnel} onChange={(v) => (tunnel = v)} data-testid="share-tunnel" />
				<span>Over the internet, through a Cloudflare tunnel</span>
			</label>
			<Button variant="primary" disabled={s.busy} data-testid="share-start" onclick={() => void s.start(tunnel)}
				>{s.busy ? 'Opening…' : 'Start sharing'}</Button
			>
		{:else}
			<div class="row status" data-testid="share-status">
				<StatusDot tone={reach.tone} />
				<span>{reach.text}</span>
				<span class="url" title={st.url}>{st.url}</span>
			</div>

			<h4>Invite</h4>
			<Segmented value={role} segments={ROLES} onChange={(id) => (role = id as ShareRole)} fill />
			<p class="muted" data-testid="share-role-says">{SAYS[role]}</p>
			<div class="row">
				<Select
					value={uses}
					options={['1', '2', '5', '10']}
					labels={{ '1': 'One browser', '2': 'Two browsers', '5': 'Five browsers', '10': 'Ten browsers' }}
					onChange={(v) => (uses = v)}
				/>
				<Button disabled={s.busy} data-testid="share-invite" onclick={() => void s.invite(role, Number(uses))}
					><Icon name="link" />Make link</Button
				>
			</div>
			{#if s.link}
				<div class="row link">
					<input readonly value={s.link.url} data-testid="share-link" aria-label="Invite link" onfocus={(e) => e.currentTarget.select()} />
					<IconButton variant="ghost" label={copied ? 'Copied' : 'Copy link'} data-testid="share-copy" onclick={() => void copy()}
						><Icon name="copy" /></IconButton
					>
				</div>
				<p class="muted">An {s.link.role} link, good for a day. Send it to one person: whoever opens it gets in.</p>
			{/if}
			{#if waiting > 0}
				<p class="muted" data-testid="share-waiting">{waiting} {waiting === 1 ? 'seat' : 'seats'} waiting on links</p>
			{/if}

			<h4>Guests</h4>
			{#if guests.length === 0}
				<p class="muted">Nobody has joined yet.</p>
			{:else}
				<ul class="guests" data-testid="share-guests">
					{#each guests as g (g.guest)}
						<li data-testid={`share-guest-${g.guest}`}>
							<span class="hue" style={online.has(g.guest) ? `background: hsl(${online.get(g.guest)} 70% 55%)` : ''}></span>
							<span class="who">Guest {g.guest}</span>
							<span class="muted">{g.role} · {online.has(g.guest) ? 'here' : 'away'} · since {since(g.since)}</span>
							<IconButton variant="ghost" label={`Send guest ${g.guest} away`} data-testid={`share-kick-${g.guest}`} onclick={() => void s.kick(g.guest)}
								><Icon name="x" /></IconButton
							>
						</li>
					{/each}
				</ul>
			{/if}

			{#if st.checkpoint}
				<p class="muted checkpoint" title={st.checkpoint}>
					The patch as it was before the share is in a checkpoint; loading it brings that back.
				</p>
			{/if}
			<Button variant="danger" disabled={s.busy} data-testid="share-stop" onclick={() => void s.stop()}>Stop sharing</Button>
		{/if}
		{#if s.error}
			<p class="error" role="alert" data-testid="share-error">{s.error}</p>
		{/if}
	</div>
</Popover>

<style>
	.share-trigger {
		display: inline-flex;
	}
	.share {
		display: flex;
		flex-direction: column;
		gap: var(--space-3);
		padding: var(--space-5);
		width: min(26rem, 90vw);
		font-size: var(--fs-small);
	}
	h3,
	h4 {
		margin: 0;
		color: var(--text);
	}
	h4 {
		margin-top: var(--space-3);
	}
	p {
		margin: 0;
	}
	.muted {
		color: var(--text-muted);
	}
	.error {
		color: var(--danger);
	}
	.row {
		display: flex;
		align-items: center;
		gap: var(--space-2);
	}
	.status .url {
		margin-left: auto;
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		color: var(--text-muted);
	}
	.link input {
		flex: 1 1 auto;
		min-width: 0;
		font: inherit;
		color: var(--text);
		background: var(--surface-2);
		border: 1px solid var(--border);
		border-radius: var(--radius-sm);
		padding: var(--space-2);
	}
	.guests {
		list-style: none;
		margin: 0;
		padding: 0;
		display: flex;
		flex-direction: column;
		gap: var(--space-1);
	}
	.guests li {
		display: flex;
		align-items: center;
		gap: var(--space-2);
	}
	.guests .who {
		color: var(--text);
	}
	.guests :global(button) {
		margin-left: auto;
	}
	.hue {
		width: 0.6em;
		height: 0.6em;
		border-radius: 50%;
		background: var(--text-dim);
	}
</style>
