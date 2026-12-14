// The pass lines of the release form, against the program in its version tree, as a user starts
// it: a new profile, a PATH that holds the system alone, no variable of goofi's.
//
//   node check.mjs                      (everything from the environment)
//
//   RP_ROOT     the install root                     RP_LABEL  a name for the lines
//   RP_RUNS     how many runs (default 5)            RP_FRESH  0: one profile for every run
//   RP_STEPS    headless,shader,python,record,frontend,audio (default: all)
//   RP_BROWSER  the channel of the runner's browser (chrome, msedge)
//   RP_GIL_IMPORT  the package with native code that the subprocess tier node imports (cv2)
//   RP_WORK     where profiles and logs go
//
// Each step prints `RESULT <label> run=<n> <step> PASS|FAIL <detail>`; the end prints how many
// runs each step passed, and the exit code is 1 when one did not pass.
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const win = process.platform === 'win32';
const mac = process.platform === 'darwin';
const root = process.env.RP_ROOT;
const label = process.env.RP_LABEL ?? process.platform;
const runs = Number(process.env.RP_RUNS ?? 5);
const fresh = process.env.RP_FRESH !== '0';
const steps = new Set((process.env.RP_STEPS ?? 'headless,shader,python,record,frontend,audio').split(','));
const work = process.env.RP_WORK ?? path.join(process.env.RUNNER_TEMP ?? '/tmp', 'rp-check');
const gilImport = process.env.RP_GIL_IMPORT ?? 'cv2';
const version = fs.readdirSync(path.join(root, 'versions'))[0];
const prog = path.join(root, 'versions', version, `goofi${win ? '.exe' : ''}`);
const WAIT = 20 * 60_000;

const tally = new Map();
function result(run, step, ok, detail) {
	const line = `RESULT ${label} run=${run} ${step} ${ok ? 'PASS' : 'FAIL'} ${String(detail).replace(/\s+/g, ' ').slice(0, 600)}`;
	console.log(line);
	const t = tally.get(step) ?? { pass: 0, runs: 0, fails: new Map() };
	t.runs++;
	if (ok) t.pass++;
	else {
		const key = String(detail).replace(/\d+(\.\d+)?/g, 'N').slice(0, 200);
		t.fails.set(key, (t.fails.get(key) ?? 0) + 1);
	}
	tally.set(step, t);
	return ok;
}

/** The environment of a user who has never run goofi: a home of their own, the system's PATH. */
function cleanEnv(profile) {
	fs.mkdirSync(path.join(profile, 'tmp'), { recursive: true });
	if (win) {
		const sys = process.env.SystemRoot ?? 'C:\\Windows';
		const keep = ['SystemDrive', 'ProgramData', 'ProgramFiles', 'ProgramFiles(x86)', 'ProgramW6432', 'CommonProgramFiles', 'CommonProgramFiles(x86)', 'NUMBER_OF_PROCESSORS', 'PROCESSOR_ARCHITECTURE', 'PROCESSOR_IDENTIFIER', 'USERNAME', 'USERDOMAIN', 'COMPUTERNAME', 'PATHEXT', 'OS'];
		const env = Object.fromEntries(keep.filter((k) => process.env[k] !== undefined).map((k) => [k, process.env[k]]));
		for (const dir of ['AppData/Local', 'AppData/Roaming']) fs.mkdirSync(path.join(profile, dir), { recursive: true });
		return {
			...env,
			SystemRoot: sys,
			windir: sys,
			ComSpec: `${sys}\\System32\\cmd.exe`,
			PATH: [`${sys}\\System32`, sys, `${sys}\\System32\\Wbem`, `${sys}\\System32\\WindowsPowerShell\\v1.0`].join(';'),
			USERPROFILE: profile,
			LOCALAPPDATA: path.join(profile, 'AppData', 'Local'),
			APPDATA: path.join(profile, 'AppData', 'Roaming'),
			TEMP: path.join(profile, 'tmp'),
			TMP: path.join(profile, 'tmp')
		};
	}
	return {
		HOME: profile,
		PATH: mac ? '/usr/bin:/bin:/usr/sbin:/sbin' : '/usr/bin:/bin',
		TMPDIR: path.join(profile, 'tmp'),
		LANG: 'C.UTF-8',
		USER: process.env.USER ?? 'runner',
		SHELL: '/bin/sh'
	};
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function until(what, ms, f) {
	const end = Date.now() + ms;
	let last = 'nothing yet';
	while (Date.now() < end) {
		try {
			const v = await f();
			if (v.ok) return v;
			if (v.fatal) throw Object.assign(new Error(v.fatal), { fatal: true });
			last = v.why ?? last;
		} catch (e) {
			if (e?.fatal) throw e;
			last = String(e?.message ?? e);
		}
		await sleep(1000);
	}
	throw new Error(`${what}: no answer in ${Math.round(ms / 1000)} s (last: ${last})`);
}

/** One op over a `/control` socket of its own, as a client of the op vocabulary. */
async function call(port, op, payload = {}) {
	const ws = new WebSocket(`ws://127.0.0.1:${port}/control`);
	await new Promise((ok, no) => {
		ws.onopen = ok;
		ws.onerror = () => no(new Error('the control socket did not open'));
	});
	try {
		const id = Math.floor(Math.random() * 1e9);
		return await new Promise((ok, no) => {
			const timer = setTimeout(() => no(new Error(`${op}: no reply in 120 s`)), 120_000);
			ws.onmessage = (e) => {
				if (typeof e.data !== 'string') return;
				const m = JSON.parse(e.data);
				if (m.id !== id) return;
				clearTimeout(timer);
				ok(m);
			};
			ws.send(JSON.stringify({ id, op, payload }));
		});
	} finally {
		ws.close();
	}
}

async function must(port, op, payload) {
	const m = await call(port, op, payload);
	if (m.error !== undefined && m.error !== null) throw new Error(`${op}: ${JSON.stringify(m.error)}`);
	return m.result;
}

function start(profile, args, log) {
	// Each line of the log carries the seconds since the spawn.
	const out = fs.createWriteStream(log);
	const t0 = Date.now();
	const child = spawn(prog, args, { env: cleanEnv(profile), cwd: profile, stdio: ['ignore', 'pipe', 'pipe'] });
	for (const stream of [child.stdout, child.stderr]) {
		let rest = '';
		stream.setEncoding('utf8');
		stream.on('data', (chunk) => {
			const lines = (rest + chunk).split('\n');
			rest = lines.pop();
			for (const line of lines) out.write(`[+${((Date.now() - t0) / 1000).toFixed(1)} s] ${line}\n`);
		});
	}
	// A start that the system refuses emits `error` and no `exit`: it ends there.
	child.ended = new Promise((r) => {
		child.once('exit', (code, signal) => r(`exit=${code} signal=${signal}`));
		child.once('error', (e) => {
			child.refused = `the start was refused: ${e.message}`;
			r(child.refused);
		});
	});
	return child;
}

const gone = (child) => child.exitCode !== null || child.signalCode !== null || child.refused !== undefined;

async function stop(child) {
	if (gone(child)) return;
	child.kill('SIGTERM');
	const left = await Promise.race([child.ended, sleep(30_000).then(() => null)]);
	if (left === null) child.kill('SIGKILL');
	await child.ended;
}

function tail(log, n = 30) {
	try {
		return fs.readFileSync(log, 'utf8').split('\n').slice(-n).join('\n');
	} catch {
		return '(no log)';
	}
}

/** The instances that answered so far: an answer that names one of them is a session of an
 * earlier run, not this start. */
const seen = new Set();

/** `goofi session status`, the CLI client of the one binary, in the user's environment. */
function cliStatus(profile) {
	const out = spawnSync(prog, ['session', 'status'], { env: cleanEnv(profile), cwd: profile, encoding: 'utf8', timeout: 60_000 });
	const text = `${out.stdout ?? ''}${out.stderr ?? ''}`.trim();
	const id = /"instance_id":\s*"([^"]+)"/.exec(text)?.[1];
	if (out.status === 0 && id && seen.has(id)) return { ok: false, text, why: `a stale answer: instance ${id} of an earlier run` };
	const ok = out.status === 0 && id !== undefined;
	if (ok) seen.add(id);
	return { ok, text, why: `exit=${out.status} ${String(out.stderr ?? out.error ?? '').slice(0, 300)}` };
}

const FT_NODE = `import os
import sys
import numpy as np
import goofi


class RpFt(goofi.SignalNode):
    PRODUCER = True
    OUTPUTS = {"out": goofi.DataType.ARRAY}

    def process(self):
        x = np.abs(np.fft.rfft(np.sin(np.linspace(0.0, 8.0 * np.pi, 64))))[:8]
        return x, {"pid": os.getpid(), "exe": sys.executable, "gil": bool(sys._is_gil_enabled()), "numpy": np.__version__, "at": np.__file__}
`;

const GIL_NODE = `import os
import sys
import numpy as np
import ${gilImport} as native
import goofi


class RpGil(goofi.SignalNode):
    PRODUCER = True
    OUTPUTS = {"out": goofi.DataType.ARRAY}

    def process(self):
        return np.arange(8, dtype=np.float64), {"pid": os.getpid(), "exe": sys.executable, "native": getattr(native, "__version__", "?"), "at": native.__file__}
`;

async function snapshot(port, output, want, ms = 180_000) {
	return until(`a frame on ${output}`, ms, async () => {
		const r = await must(port, 'node snapshot', { output });
		if (r.frame === null) return { ok: false, why: r.reason };
		return want(r) ? { ok: true, r } : { ok: false, why: JSON.stringify(r).slice(0, 300) };
	});
}

async function engineSteps(run, port, pid, log) {
	if (steps.has('shader')) {
		try {
			const g = await must(port, 'node add', { type: 'graphics:Gradient' });
			const b = await must(port, 'node add', { type: 'graphics:Blur' });
			await must(port, 'link add', { from: `${g.name}/out`, to: `${b.name}/input` });
			const { r } = await snapshot(port, `${b.name}/out`, (r) => Array.isArray(r.shape) && r.shape.length === 3 && r.range && r.range.max > r.range.min);
			result(run, 'shader', true, `Gradient -> Blur: shape ${JSON.stringify(r.shape)} range ${JSON.stringify(r.range)}`);
		} catch (e) {
			// What the graph says of its nodes: the errors of `session status`.
			const errors = await must(port, 'session status').then((st) => JSON.stringify(st.errors ?? null).slice(0, 600)).catch((x) => `(session status: ${x.message})`);
			result(run, 'shader', false, `${e.message} :: errors ${errors}`);
			// What goofi said meanwhile: its lines of the graphics engine, then its last lines.
			const lines = tail(log, 100000).split('\n');
			const gfx = lines.filter((l) => /graphic|adapter|wgpu|gpu|shader|pipeline|render|texture/i.test(l)).slice(-20);
			console.log(`---- run ${run}: goofi's graphics lines ----\n${gfx.join('\n')}\n---- its last lines ----\n${lines.slice(-15).join('\n')}`);
		}
	}
	let ft = null;
	if (steps.has('python') || steps.has('record')) {
		try {
			const status = await must(port, 'session status');
			const dir = path.join(status.workspace, 'nodes_signal');
			fs.mkdirSync(dir, { recursive: true });
			fs.writeFileSync(path.join(dir, 'rp_ft.py'), FT_NODE);
			fs.writeFileSync(path.join(dir, 'rp_gil.py'), GIL_NODE);
			await must(port, 'library refresh');
		} catch (e) {
			result(run, 'python-files', false, e.message);
		}
	}
	if (steps.has('python') || steps.has('record')) {
		try {
			ft = await must(port, 'node add', { type: 'RpFt' });
			const { r } = await snapshot(port, `${ft.name}/out`, (r) => Array.isArray(r.shape) && r.shape[0] === 8);
			const m = r.meta ?? {};
			const inProcess = m.pid === pid;
			result(run, 'python-ft', inProcess && m.gil === false, `in goofi's process=${inProcess} meta=${JSON.stringify(m).slice(0, 400)}`);
		} catch (e) {
			result(run, 'python-ft', false, e.message);
		}
	}
	if (steps.has('python')) {
		try {
			const n = await must(port, 'node add', { type: 'RpGil' });
			const { r } = await snapshot(port, `${n.name}/out`, (r) => Array.isArray(r.shape) && r.shape[0] === 8);
			const m = r.meta ?? {};
			const sub = m.pid !== pid && typeof m.exe === 'string' && m.exe.includes('python-gil-');
			result(run, 'python-gil', sub, `a child on the GIL interpreter=${sub} (${gilImport}) meta=${JSON.stringify(m).slice(0, 400)}`);
		} catch (e) {
			result(run, 'python-gil', false, e.message);
		}
	}
	if (steps.has('record')) {
		try {
			if (!ft) throw new Error('no RpFt node to record');
			await must(port, 'record arm', { output: `${ft.name}/out` });
			await must(port, 'record start', { name: `rp-${run}` });
			await until('frames written', 120_000, async () => {
				const s = await must(port, 'record status');
				const frames = (s.streams ?? []).reduce((a, x) => a + (x.frames ?? 0), 0);
				return { ok: frames >= 5, why: JSON.stringify(s).slice(0, 300) };
			});
			const { folder } = await must(port, 'record stop');
			const files = fs.readdirSync(folder).map((f) => `${f}:${fs.statSync(path.join(folder, f)).size}`);
			const npy = files.some((f) => /\.npy:(\d+)$/.test(f) && Number(f.split(':').pop()) > 128);
			result(run, 'record', npy, `${folder} :: ${files.join(' ')}`);
		} catch (e) {
			result(run, 'record', false, e.message);
		}
	}
}

async function browserSteps(run, port) {
	const { chromium } = await import('playwright');
	const browser = await chromium.launch({ channel: process.env.RP_BROWSER, headless: true });
	try {
		const page = await browser.newPage();
		const url = `http://127.0.0.1:${port}/`;
		let ok = false;
		try {
			await page.goto(url);
			await page.waitForFunction(() => ((window).goofi?.query.nodeTypes()?.length ?? 0) > 0, null, { timeout: 120_000 });
			const types = await page.evaluate(() => (window).goofi.query.nodeTypes().length);
			// A headless run that the probe stopped hard (Windows has no SIGTERM: a kill is a crash)
			// leaves its patch for recovery; the app offers it, and the probe skips as a user can.
			const skip = page.getByTestId('recover-skip');
			const recover = await skip.waitFor({ state: 'visible', timeout: 10_000 }).then(() => true, () => false);
			if (recover) await skip.click();
			ok = result(run, 'frontend', true, `${browser.version()} at ${url}: ${types} node types; recover dialog: ${recover ? 'shown, skipped' : 'none'}`);
		} catch (e) {
			result(run, 'frontend', false, e.message);
			if (steps.has('audio')) result(run, 'audio', false, 'the frontend did not load');
		}
		if (ok && steps.has('audio')) {
			try {
				await must(port, 'node add', { type: 'audio:AudioOut', param: [{ name: 'audio/device', value: 'browser' }] });
				const button = page.getByTestId('topbar-listen');
				await button.waitFor({ timeout: 60_000 });
				// A press in the tab is what lets a page play: off, then on, as a user does.
				await button.click();
				await button.click();
				const heard = await until('a second of the browser mix', 120_000, async () => {
					const l = await page.evaluate(() => (window).goofi.query.listening());
					return { ok: l.frames > 48000 && !l.error, why: JSON.stringify(l), l };
				});
				result(run, 'audio', true, `browser clock: ${JSON.stringify(heard.l)}`);
			} catch (e) {
				// What stands over the page: the text of each open dialog.
				const dialogs = await page.locator('dialog[open]').allInnerTexts().catch(() => []);
				const pressed = await page.getByTestId('topbar-listen').getAttribute('aria-pressed').catch(() => '?');
				result(run, 'audio', false, `${e.message.split('\n')[0]} :: listen aria-pressed=${pressed}; open dialogs: ${JSON.stringify(dialogs.map((d) => d.replace(/\s+/g, ' ').slice(0, 300)))}`);
			}
		}
	} finally {
		await browser.close();
	}
}

async function one(run) {
	const profile = path.join(work, fresh ? `profile-${label}-${run}` : `profile-${label}`);
	if (fresh) fs.rmSync(profile, { recursive: true, force: true });
	fs.mkdirSync(profile, { recursive: true });
	const hp = 8610 + run;
	const log = path.join(work, `goofi-${label}-${run}-headless.log`);
	const headless = start(profile, ['--headless', '--port', String(hp)], log);
	const t0 = Date.now();
	let up = false;
	try {
		const answer = await until('session status', WAIT, async () => {
			if (gone(headless)) return { fatal: `goofi ended before it answered (${await headless.ended})` };
			return cliStatus(profile);
		});
		up = result(run, 'headless', true, `answered after ${Math.round((Date.now() - t0) / 1000)} s: ${answer.text.slice(0, 200)}`);
	} catch (e) {
		result(run, 'headless', false, `${e.message} :: ${tail(log, 12)}`);
	}
	if (up) await engineSteps(run, hp, headless.pid, log);
	await stop(headless);
	// The first run's whole start, as the user sees it: what a start of 75 s and more spends.
	if (!up || run === 1) console.log(`---- log of run ${run} (headless) ----\n${tail(log, 80)}`);
	if (steps.has('frontend') || steps.has('audio')) {
		const fp = 8640 + run;
		const flog = path.join(work, `goofi-${label}-${run}-app.log`);
		const app = start(profile, ['--port', String(fp)], flog);
		try {
			await until('the app answers', WAIT, async () => {
				if (gone(app)) return { fatal: `goofi ended (${await app.ended})` };
				const res = await fetch(`http://127.0.0.1:${fp}/`);
				return { ok: res.status === 200, why: `HTTP ${res.status}` };
			});
			await browserSteps(run, fp);
		} catch (e) {
			result(run, 'frontend', false, `${e.message} :: ${tail(flog, 12)}`);
			if (steps.has('audio')) result(run, 'audio', false, 'no app to play in');
		}
		await stop(app);
	}
}

console.log(`program: ${prog}`);
for (let run = 1; run <= runs; run++) await one(run);
let failed = false;
for (const [step, t] of tally) {
	console.log(`SUMMARY ${label} ${step}: ${t.pass} of ${t.runs}`);
	for (const [why, n] of t.fails) console.log(`    x${n} ${why}`);
	failed ||= t.pass !== t.runs;
}
process.exit(failed ? 1 : 0);
