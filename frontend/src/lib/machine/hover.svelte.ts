import { lazy } from '#lib/lazy.ts';

/** What the pointer rests on in one machine, a state or a transition, shared by its canvas, its
 * score and its settings: lit on one, it lights its box or line, its column and its form. */
class MachineHover {
	machine = $state<string | null>(null);
	state = $state<string | null>(null);
	transition = $state<string | null>(null);

	overState(machine: string, state: string): void {
		this.machine = machine;
		this.state = state;
		this.transition = null;
	}
	overTransition(machine: string, transition: string): void {
		this.machine = machine;
		this.transition = transition;
		this.state = null;
	}
	clear(): void {
		this.state = null;
		this.transition = null;
	}
	litState(machine: string, state: string): boolean {
		return this.machine === machine && this.state === state;
	}
	litTransition(machine: string, transition: string): boolean {
		return this.machine === machine && this.transition === transition;
	}
}

export const machineHover = lazy(() => new MachineHover());
