import type { FullConfig } from '@playwright/test';
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { BASE_PORT, BIN, HOMES, LOG_DIR, REPO_ROOT, WAIT, homeOf } from './playwright.config';

type Backend = { child: ChildProcess; port: number; log: string };

/** Where goofi keeps its sessions and their workspaces (`session::system_base`). */
const SYSTEM = process.platform === 'win32' ? path.join(os.homedir(), 'AppData', 'Local', 'Temp', 'goofi-system') : '/tmp/goofi-system';

/**
 * One PREBUILT backend per worker slot, on `BASE_PORT + slot`.
 *
 * A backend is shared variable state (`waitForApp` in `lib/app.ts`, which hands back the patch, is
 * written against exactly that), so a worker owns its backend alone: every intra-worker ordering
 * assumption holds; only a cross-worker one would not, and the suite has none.
 *
 * There is deliberately NO `/dev/shm` sweep here. Unlinking a same-user tmpfs file never fails,
 * so a JS sweep cannot tell a corpse from a LIVE sibling's segment — it once severed a running
 * dev server's wires, silently. The fleet's own boots reclaim what the last run's SIGKILL left,
 * through the session sweep, which reads the lock that says a session is dead.
 *
 * Each backend logs to its own file, and the directory is announced at start so a red test still
 * has somewhere to look.
 */
export default async function spawnFleet(config: FullConfig): Promise<() => Promise<void>> {
	if (!fs.existsSync(BIN))
		throw new Error(`${BIN} is missing — \`npm run build:backend\` builds it and the SPA it serves`);
	fs.mkdirSync(LOG_DIR, { recursive: true });
	// Test-scoped `GOOFI_HOME`s, wiped up front: each backend's session files and the test agent
	// config land in its own, never in the runner's real home. A mount a killed backend left names
	// its home (`autosave.json`): it is wiped with the home rather than offered as a recovery.
	fs.rmSync(HOMES, { recursive: true, force: true });
	const mounts = path.join(SYSTEM, 'workspaces');
	for (const session of fs.existsSync(mounts) ? fs.readdirSync(mounts) : [])
		for (const nonce of fs.readdirSync(path.join(mounts, session))) {
			const mount = path.join(mounts, session, nonce);
			let home = '';
			try {
				home = JSON.parse(fs.readFileSync(path.join(mount, 'autosave.json'), 'utf8')).goofi_home ?? '';
			} catch {
				// No sidecar, or a torn one: not a mount this suite can name as its own.
			}
			if (home && path.resolve(home).startsWith(HOMES)) fs.rmSync(mount, { recursive: true, force: true });
		}
	for (let slot = 0; slot < config.workers; slot++) makeHome(slot);
	// The node library is built ONCE, by a boot that serves nothing, before the fleet boots
	// against it: N backends indexing a cold cache at once outlast the boot deadline together.
	const warm = spawnSync(BIN, [], { cwd: REPO_ROOT, env: { ...envOf(0), GOOFI_BOOT_ONLY: '1' }, encoding: 'utf8' });
	if (warm.status !== 0)
		throw new Error(`goofi could not boot its node library:\n${(warm.stdout + warm.stderr).slice(-800)}`);
	const fleet: Backend[] = [];
	for (let slot = 0; slot < config.workers; slot++) {
		const port = BASE_PORT + slot;
		const log = path.join(LOG_DIR, `backend-${slot}.log`);
		const fd = fs.openSync(log, 'w');
		// From the repo root, so it serves `frontend/build/`. NOT detached: the fleet stays in the
		// runner's process group, so a Ctrl-C reaches it even before `reap` gets its turn.
		// `--debug` opens `/dev/*`, which the integrity sweep drives: the gallery is a real route of
		// the shipped app, reachable only when it is asked for.
		const child = spawn(BIN, ['--bind', '127.0.0.1', '--port', String(port), '--debug'], {
			cwd: REPO_ROOT,
			env: envOf(slot),
			stdio: ['ignore', fd, fd]
		});
		fs.closeSync(fd);
		fleet.push({ child, port, log });
	}
	// SIGTERM first: a clean shutdown drops the mount, so a dirty patch a spec left behind is not
	// what the next run's boot sweep offers to recover. SIGKILL after a grace, so no backend stays
	// on a fixed port for the next run to collide with.
	const reap = async () => {
		for (const { child } of fleet) child.kill('SIGTERM');
		const gone = fleet.map(({ child }) => new Promise<void>((done) => child.once('exit', () => done())));
		const grace = new Promise<void>((done) => setTimeout(done, 5000).unref());
		await Promise.race([Promise.all(gone), grace]);
		for (const { child } of fleet) if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
	};
	try {
		await Promise.all(fleet.map(serving));
		// The one e2e pin on the session records: a REAL binary spawn writes
		// `<SYSTEM>/<id>/session.json` per server, each url naming the port it serves.
		const sessions = fs
			.readdirSync(SYSTEM)
			.map((id) => path.join(SYSTEM, id, 'session.json'))
			.filter((p) => fs.existsSync(p))
			.map((p) => JSON.parse(fs.readFileSync(p, 'utf8')));
		for (const { port } of fleet)
			if (!sessions.some((s) => s.url === `http://127.0.0.1:${port}`))
				throw new Error(`no session file names :${port} — got ${JSON.stringify(sessions)}`);
	} catch (e) {
		await reap(); // a fleet that never came up is still a fleet to reap
		throw e;
	}
	console.log(`  ${fleet.length} backend(s) on :${BASE_PORT}-${BASE_PORT + fleet.length - 1} · logs in ${LOG_DIR}`);
	return reap;
}

/** One slot's home: its own `.goofi`, and the `_sh` agent entry the specs drive. */
function makeHome(slot: number): void {
	const home = homeOf(slot);
	fs.mkdirSync(path.join(home, '.goofi'), { recursive: true });
	// `_sh` is a CONFIG entry a test writes, exactly as a user's own entry would be; the servers'
	// own seeding is absent-only, so this file stands.
	fs.writeFileSync(path.join(home, '.goofi', 'config.toml'), '[[agents]]\nname = "_sh"\ncommand = "sh"\n');
}

/**
 * A backend's environment: its slot's home. The runtime is the checkout's, so a run shares
 * the build caches with `goofi-tests` and never rebuilds a shipped node. SHELL is one known POSIX
 * shell: the `_sh` command is POSIX text, and the product runs it under the user's own login shell.
 */
function envOf(slot: number): NodeJS.ProcessEnv {
	return { ...process.env, GOOFI_HOME: homeOf(slot), SHELL: '/bin/sh' };
}

/**
 * Resolve once this backend answers `/`, or throw carrying the tail of its own log. A backend that
 * never starts has no test to fail, so this is the one place where the stdout that left the report
 * would otherwise be missed entirely — the likeliest cause being a port already taken.
 */
async function serving({ child, port, log }: Backend): Promise<void> {
	const deadline = Date.now() + 5 * WAIT;
	let exited = false;
	child.once('exit', () => (exited = true));
	for (;;) {
		try {
			if ((await fetch(`http://127.0.0.1:${port}/`)).ok) return;
		} catch {
			/* not listening yet */
		}
		if (exited || Date.now() > deadline)
			throw new Error(
				`goofi on :${port} never served / — tail of ${log}:\n${fs.readFileSync(log, 'utf8').slice(-800)}`
			);
		await new Promise((r) => setTimeout(r, 25));
	}
}
