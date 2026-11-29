import type { Program } from './gl';
import { rgba, type Rect } from './math';

/** The GL handles a plot owns, made for one context and program; rebuilt after a context loss
 * from the CPU copy. */
export interface PlotGpu {
	gl: WebGL2RenderingContext;
	prog: Program;
}

/** What every plot on a surface has: its rect, its place in the stack, its background, its GL
 * handles, and the way it leaves. A change asks the surface for a frame. */
export abstract class BasePlot<G extends PlotGpu = PlotGpu> {
	rect: Rect = { x: 0, y: 0, w: 0, h: 0 };
	order = 0;
	background: [number, number, number, number] = [0, 0, 0, 1];
	protected gpu: G | null = null;

	constructor(protected readonly invalidate: () => void, private readonly detach: () => void) {}

	setRect(x: number, y: number, w: number, h: number): void {
		this.rect = { x, y, w, h };
		this.invalidate();
	}
	setOrder(z: number): void {
		this.order = z;
		this.invalidate();
	}
	setBackground(hex: string): void {
		this.background = rgba(hex);
		this.invalidate();
	}
	remove(): void {
		this.detach();
		this.release();
	}
	/** The handles for `gl` and `prog`: the held ones, else new ones. */
	protected attach(gl: WebGL2RenderingContext, prog: Program): G {
		if (this.gpu && this.gpu.gl === gl && this.gpu.prog === prog) return this.gpu;
		return (this.gpu = this.create(gl, prog));
	}
	/** @internal Drop the GL handles; the CPU copy stays for the next attach. */
	release(): void {
		if (this.gpu && !this.gpu.gl.isContextLost()) this.free(this.gpu);
		this.gpu = null;
	}
	protected abstract create(gl: WebGL2RenderingContext, prog: Program): G;
	/** Delete the handles of a live context. */
	protected abstract free(g: G): void;
}

/** A plot that draws the data its last push gave; handles with an `uploaded` field hold a copy of it. */
export abstract class DataPlot<D, G extends PlotGpu & { uploaded?: D | null }> extends BasePlot<G> {
	protected data: D | null = null;

	/** The caller's data is kept, not copied: a frame is never written after it is decoded. */
	push(data: D): void {
		this.data = data;
		this.invalidate();
	}
	/** Drop the data: `draw` paints the background alone until the next push. */
	clear(): void {
		this.data = null;
		if (this.gpu?.uploaded) this.gpu.uploaded = null;
		this.invalidate();
	}
}
