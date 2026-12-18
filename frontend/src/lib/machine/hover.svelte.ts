import { lazy } from '$lib/lazy';

/** The state or the transition the pointer rests on in one machine, shared by its canvas and its
 * score: a state lit on one lights the other, and either shows its arcs in the score's lane. */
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
	/** The state of `machine` under the pointer, if one is. */
	stateIn(machine: string): string | null {
		return this.machine === machine ? this.state : null;
	}
	litState(machine: string, state: string): boolean {
		return this.stateIn(machine) === state;
	}
	litTransition(machine: string, transition: string): boolean {
		return this.machine === machine && this.transition === transition;
	}
}

export const machineHover = lazy(() => new MachineHover());
