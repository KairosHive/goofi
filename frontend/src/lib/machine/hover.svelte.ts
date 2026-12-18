import { lazy } from '$lib/lazy';

/** The state the pointer rests on in one machine, shared by its canvas and its score: a state lit
 * on one lights its box or its column on the other. */
class MachineHover {
	machine = $state<string | null>(null);
	state = $state<string | null>(null);

	overState(machine: string, state: string): void {
		this.machine = machine;
		this.state = state;
	}
	clear(): void {
		this.state = null;
	}
	litState(machine: string, state: string): boolean {
		return this.machine === machine && this.state === state;
	}
}

export const machineHover = lazy(() => new MachineHover());
