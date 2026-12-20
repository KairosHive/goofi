/** The host's view of the share: whether the guest door is open, where, who holds a session, and
 * the last invite link made. A guest never builds one: it is the host's alone. */
import { getControl } from '$lib/api/control';
import type { Control, ControlEvent, ShareRole, ShareStatus } from '$lib/api/control';
import type { OpName } from '$lib/api/ops';
import { door } from './door.svelte';
import { errorText } from './notify.svelte';
import { lazy } from '$lib/lazy';

/** How long a link waits to be used, by default: a day, for a friend who opens it later. */
export const INVITE_TTL_S = 24 * 60 * 60;

export class ShareStore {
	status = $state.raw<ShareStatus>({ open: false });
	/** The last link this page made; the server keeps no copy to show again. */
	link = $state<{ url: string; role: ShareRole } | null>(null);
	busy = $state(false);
	error = $state<string | null>(null);
	private ctl: Control;

	constructor(ctl: Control = getControl()) {
		this.ctl = ctl;
		ctl.on((ev) => this.handle(ev));
	}

	private handle(ev: ControlEvent): void {
		// A guest's client asks nothing of the share: the op is the host's alone.
		if (ev.event === 'hello' && !door.guest) void this.refresh();
		else if (ev.event === 'share_changed') this.adopt(ev.payload);
	}

	private adopt(s: ShareStatus): void {
		this.status = s;
		if (!s.open) this.link = null;
	}

	async refresh(): Promise<void> {
		try {
			this.adopt((await this.ctl.call('share status', {})) as ShareStatus);
		} catch {
			// A server too old to share answers nothing: the door stays shown as closed.
		}
	}

	/** Run one share op, keeping its refusal to show beside the control that asked. */
	private async run<T>(op: OpName, args: Record<string, unknown>): Promise<T | null> {
		this.busy = true;
		this.error = null;
		try {
			return (await this.ctl.call(op, args)) as T;
		} catch (e) {
			this.error = errorText(e);
			return null;
		} finally {
			this.busy = false;
		}
	}

	async start(tunnel: boolean): Promise<void> {
		await this.run('share start', { tunnel });
	}

	async stop(): Promise<void> {
		await this.run('share stop', {});
	}

	async invite(role: ShareRole, uses: number): Promise<void> {
		const made = await this.run<{ link: string; role: ShareRole }>('share invite', { role, uses, expires: INVITE_TTL_S });
		if (made) this.link = { url: made.link, role: made.role };
	}

	async kick(guest: number): Promise<void> {
		await this.run('share kick', { guest });
	}
}

export const share = lazy(() => new ShareStore());
