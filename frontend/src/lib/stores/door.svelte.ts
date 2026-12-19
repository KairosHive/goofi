/**
 * Which door this tab came through: the host's own, or the guest door a share opens. The hello
 * says it, with the ops the guest may send; every other surface asks here.
 */
export type Role = 'host' | 'viewer' | 'editor';

/** What the hello's `guest` field carries; absent on the host's door. */
export interface GuestInfo {
	id: number;
	role: 'viewer' | 'editor';
	ops: string[];
}

class Door {
	role = $state<Role>('host');
	id = $state<number | null>(null);
	/** The ops a guest may send; null on the host's door, where all are. */
	private ops: Set<string> | null = null;

	/** Take what a hello or a replaced graph says about this tab. */
	adopt(guest: GuestInfo | null | undefined): void {
		if (!guest || (guest.role !== 'viewer' && guest.role !== 'editor')) {
			this.role = 'host';
			this.id = null;
			this.ops = null;
			return;
		}
		this.role = guest.role;
		this.id = guest.id;
		this.ops = new Set(guest.ops);
	}

	get guest(): boolean {
		return this.role !== 'host';
	}

	/** Whether this tab may send `op` at all: what the door would refuse is never sent. */
	allows(op: string): boolean {
		return this.ops === null || this.ops.has(op);
	}
}

export const door = new Door();
