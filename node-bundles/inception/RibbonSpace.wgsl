/* goofi
{ "doc": "Inception: living iridescent thought-forms unfolding from within.\nInspired by Besant and Leadbeater's Thought-Forms (1901), especially the meditation and music plates. Nested luminous membranes continually bloom, curl and dissolve. Stateful reaction-diffusion bends and illuminates the membranes, with vortices, orbital drift and peristaltic waves. Speed controls metabolism; morph changes the organism; intricacy adds fine ribs; iridescence controls interference colour. Each artistic param except speed starts with an lfo() expression that makes it drift slowly around its default: edit the expression to change the drift, or switch the param to its constant to stop it. Speed has a sine LFO in the shader: speed_hz is its rate and speed_depth is its peak excursion, limited to the room that speed has in its range; zero depth stops it. The motion reads the integral of that LFO, so a changing speed is not multiplied by the elapsed time.",
  "tags": ["image", "generator", "simulation"],
  "state": ["chem"],
  "params": [
    {"group": "inception", "name": "speed", "kind": "num", "default": 0.24, "min": 0, "max": 2},
    {"group": "inception", "name": "morph", "kind": "num", "default": 0.5, "min": 0, "max": 4, "expression": "lfo(freq=0.0037, src=t+103.23, vmin=0, vmax=1)"},
    {"group": "inception", "name": "intricacy", "kind": "num", "default": 0.65, "min": 0, "max": 1, "expression": "lfo(freq=0.0071, src=t+107.6, vmin=0.35, vmax=0.95)"},
    {"group": "inception", "name": "iridescence", "kind": "num", "default": 0.8, "min": 0, "max": 1, "expression": "lfo(freq=0.0043, src=t+33.93, vmin=0.6, vmax=1)"},
    {"group": "inception", "name": "bloom", "kind": "num", "default": 1.1, "min": 0.1, "max": 3, "expression": "lfo(freq=0.0053, src=t+99.6, vmin=0.7, vmax=1.5)"},
    {"group": "inception", "name": "zoom", "kind": "num", "default": 1, "min": 0.4, "max": 2.5, "expression": "lfo(freq=0.0047, src=t+193.58, vmin=0.84, vmax=1.16)"},
    {"group": "form", "name": "petals", "kind": "num", "default": 0.5, "min": 0, "max": 1, "expression": "lfo(freq=0.0061, src=t+47.84, vmin=0.03, vmax=0.97)"},
    {"group": "form", "name": "fold", "kind": "num", "default": 0.115, "min": 0, "max": 0.3, "expression": "lfo(freq=0.0083, src=t+81.18, vmin=0.005, vmax=0.225)"},
    {"group": "form", "name": "warp", "kind": "num", "default": 0.035, "min": 0, "max": 0.16, "expression": "lfo(freq=0.0097, src=t+5.75, vmin=0, vmax=0.07)"},
    {"group": "form", "name": "elongation", "kind": "num", "default": 1, "min": 0.55, "max": 1.65, "expression": "lfo(freq=0.0059, src=t+74.19, vmin=0.7, vmax=1.3)"},
    {"group": "form", "name": "twist", "kind": "num", "default": 0.055, "min": -0.2, "max": 0.2, "expression": "lfo(freq=0.0041, src=t+199.92, vmin=-0.09, vmax=0.2)"},
    {"group": "form", "name": "spacing", "kind": "num", "default": 1, "min": 0.4, "max": 2.4, "expression": "lfo(freq=0.0033, src=t+61.1, vmin=0.4, vmax=1.6)"},
    {"group": "form", "name": "rotation", "kind": "num", "default": 0, "min": -3.14, "max": 3.14, "expression": "lfo(freq=0.0029, src=t+201.24, vmin=-1.4, vmax=1.4)"},
    {"group": "surface", "name": "membrane", "kind": "num", "default": 0.065, "min": 0.015, "max": 0.16, "expression": "lfo(freq=0.0067, src=t+144.11, vmin=0.02, vmax=0.11)"},
    {"group": "surface", "name": "halo", "kind": "num", "default": 0.025, "min": 0.005, "max": 0.09, "expression": "lfo(freq=0.0079, src=t+43.99, vmin=0.005, vmax=0.045)"},
    {"group": "surface", "name": "lace", "kind": "num", "default": 0.65, "min": 0, "max": 1, "expression": "lfo(freq=0.0103, src=t+70.82, vmin=0.3, vmax=1)"},
    {"group": "surface", "name": "rib_density", "kind": "num", "default": 1, "min": 0.3, "max": 2, "expression": "lfo(freq=0.0051, src=t+21.85, vmin=0.4, vmax=1.6)"},
    {"group": "surface", "name": "transparency", "kind": "num", "default": 0.895, "min": 0.5, "max": 1, "expression": "lfo(freq=0.0089, src=t+55.44, vmin=0.79, vmax=1)"},
    {"group": "color", "name": "hue", "kind": "num", "default": 0, "min": -1, "max": 1, "expression": "lfo(freq=0.0039, src=t+224.46, vmin=-0.7, vmax=0.7)"},
    {"group": "color", "name": "dispersion", "kind": "num", "default": 0.073, "min": 0, "max": 0.2, "expression": "lfo(freq=0.0057, src=t+45.15, vmin=0.003, vmax=0.143)"},
    {"group": "color", "name": "core", "kind": "num", "default": 1, "min": 0, "max": 2, "expression": "lfo(freq=0.0127, src=t+50.34, vmin=0.2, vmax=1.8)"},
    {"group": "color", "name": "aura", "kind": "num", "default": 1, "min": 0, "max": 3, "expression": "lfo(freq=0.0113, src=t+1.88, vmin=0, vmax=2)"},
    {"group": "life", "name": "feed", "kind": "num", "default": 0.035, "min": 0.025, "max": 0.045, "expression": "lfo(freq=0.0023, src=t+175.33, vmin=0.032, vmax=0.038)"},
    {"group": "life", "name": "kill", "kind": "num", "default": 0.06, "min": 0.054, "max": 0.066, "expression": "lfo(freq=0.0019, src=t+413.27, vmin=0.058, vmax=0.062)"},
    {"group": "life", "name": "metabolism", "kind": "num", "default": 0.8, "min": 0.3, "max": 1, "expression": "lfo(freq=0.0063, src=t+26.54, vmin=0.65, vmax=0.95)"},
    {"group": "life", "name": "emergence", "kind": "num", "default": 0.6, "min": 0, "max": 1, "expression": "lfo(freq=0.0049, src=t+112.07, vmin=0.35, vmax=0.85)"},
    {"group": "motion", "name": "flow", "kind": "num", "default": 0.18, "min": 0, "max": 0.5, "expression": "lfo(freq=0.0073, src=t+127.55, vmin=0.04, vmax=0.32)"},
    {"group": "motion", "name": "turbulence", "kind": "num", "default": 0.4, "min": 0, "max": 1, "expression": "lfo(freq=0.0081, src=t+38.65, vmin=0.1, vmax=0.7)"},
    {"group": "motion", "name": "orbit", "kind": "num", "default": 0.08, "min": 0, "max": 0.2, "expression": "lfo(freq=0.0036, src=t+193.07, vmin=0.015, vmax=0.145)"},
    {"group": "motion", "name": "peristalsis", "kind": "num", "default": 0.35, "min": 0, "max": 1, "expression": "lfo(freq=0.0091, src=t+8.46, vmin=0.05, vmax=0.65)"},
    {"group": "speed_lfo", "name": "speed_hz", "kind": "num", "default": 0.0031, "min": 0.0001, "max": 0.1},
    {"group": "speed_lfo", "name": "speed_depth", "kind": "num", "default": 0.09, "min": 0, "max": 1} ] }
*/

// Stateful Gray-Scott chemistry on a 192-square logical grid, plus nacre sheets.
// Local reaction, diffusion and weak advection retain history across frames.
const TAU: f32 = 6.28318530718;
const GRID: f32 = 192.0;

fn cell(at: vec2i) -> vec2f {
    let wrapped = ((at % vec2i(192)) + vec2i(192)) % vec2i(192);
    let pixel = vec2i((vec2f(wrapped)+0.5)*resolution/GRID);
    return textureLoad(chem,pixel,0).rg;
}
fn chemicals(at: vec2f) -> vec2f {
    let b = vec2i(floor(at));
    let f = fract(at);
    return mix(mix(cell(b),cell(b+vec2i(1,0)),f.x),
        mix(cell(b+vec2i(0,1)),cell(b+vec2i(1,1)),f.x),f.y);
}
fn seedhash(at: vec2i) -> f32 {
    let q = vec2u(at+65536);
    var h = q.x*1597334673u ^ q.y*3812015801u;
    h = (h ^ (h >> 16u))*2246822519u;
    return f32(h ^ (h >> 13u))/4294967296.0;
}
fn next_chem(uv: vec2f) -> vec4f {
    let at = vec2i(floor(uv*GRID));
    if frame == 0u {
        let blot = step(0.88,seedhash(at/vec2i(4)));
        return vec4f(1.0-0.5*blot,0.55*blot,0.0,1.0);
    }
    let s = cell(at);
    let east = cell(at+vec2i(1,0));
    let west = cell(at-vec2i(1,0));
    let north = cell(at+vec2i(0,1));
    let south = cell(at-vec2i(0,1));
    let lap = -s+0.2*(east+west+north+south)+0.05*(
        cell(at+vec2i(1,1))+cell(at+vec2i(-1,1))+
        cell(at+vec2i(1,-1))+cell(at-vec2i(1,1)));
    let xy = (vec2f(at)+0.5)/GRID*TAU;
    let drift = p.flow*vec2f(sin(xy.y*2.0+time*0.023),sin(xy.x*2.0-time*0.019));
    let curl = p.turbulence*vec2f(north.y-south.y,west.y-east.y)*0.6;
    let carried = chemicals(vec2f(at)-drift-curl);
    let reaction = s.x*s.y*s.y;
    let next = clamp(carried+p.metabolism*(vec2f(0.85,0.42)*lap+
        vec2f(-reaction+p.feed*(1.0-s.x),reaction-(p.feed+p.kill)*s.y)),vec2f(0.0),vec2f(1.0));
    return vec4f(next,0.0,1.0);
}
fn rotate(q: vec2f, a: f32) -> vec2f {
    return vec2f(cos(a)*q.x-sin(a)*q.y,sin(a)*q.x+cos(a)*q.y);
}
fn pearl(x: f32) -> vec3f {
    return 0.52 + 0.48*cos(TAU*(vec3f(0.02,0.35,0.67)+x));
}
fn shade(uv: vec2f) -> vec4f {
    let omega = TAU*max(p.speed_hz,0.0001);
    let speedamp = min(p.speed_depth,max(0.0,min(p.speed,2.0-p.speed)));
    let t = time*p.speed+speedamp*(1.0-cos(omega*time))/omega;
    let life = chemicals(uv*GRID-0.5).y;
    let grad = vec2f(chemicals(uv*GRID+vec2f(1.0,0.0)).y-chemicals(uv*GRID-vec2f(1.0,0.0)).y,
        chemicals(uv*GRID+vec2f(0.0,1.0)).y-chemicals(uv*GRID-vec2f(0.0,1.0)).y);
    var q = (uv-0.5)*vec2f(resolution.x/max(resolution.y,1.0),1.0)*2.6/max(p.zoom,0.1);
    q += p.emergence*0.3*vec2f(grad.y,-grad.x);
    let r0 = length(q);
    var col = vec3f(0.003,0.005,0.014);
    col += p.aura*vec3f(0.032,0.016,0.065)*exp(-2.8*r0*r0);
    let aa = 2.6/max(resolution.y,1.0)/max(p.zoom,0.1);
    // Back to front, like transparent nacre sheets around a luminous seed.
    for(var j=0; j<18; j++) {
        let k = f32(j);
        let depth = pow(k/17.0,p.spacing);
        let phase = t*0.7+k*0.41+p.morph*2.0;
        let orbiting = p.orbit*vec2f(sin(t*0.37+k*0.6),cos(t*0.29+k*0.47));
        var v = rotate(q+orbiting,p.rotation+t*0.055+0.14*sin(phase*0.37)+k*p.twist);
        // Composed shears produce rolling eddies rather than rigid rotation.
        v.x += p.turbulence*0.07*sin(v.y*5.0+sin(t*0.31+k*0.2));
        v.y += p.turbulence*0.07*sin(v.x*6.0-cos(t*0.27+k*0.3));
        v += p.warp*vec2f(sin(phase+v.y*3.0),cos(phase*0.8+v.x*3.0));
        v.y *= p.elongation*(1.0+0.14*sin(phase*0.61));
        let r = length(v);
        let a = atan2(v.y,v.x);
        let lobes = mix(cos(3.0*a+phase*0.33),cos(7.0*a-phase*0.21),p.petals);
        let folds = sin(5.0*a+2.3*sin(3.0*a-phase*0.4)+phase);
        let swallow = p.peristalsis*0.075*sin(9.0*r-1.3*t+2.0*sin(3.0*a+phase*0.2));
        let radius = (0.94-depth*0.73)*(1.0+0.13*lobes+p.fold*folds+0.035*sin(11.0*a+phase)+swallow+p.emergence*0.18*(life-0.2));
        let d = r-radius;
        let edge = exp(-abs(d)/max(aa*1.2,0.0025));
        let halo = exp(-abs(d)/max(p.halo,0.001));
        let inside = 1.0-smoothstep(-aa,aa,d);
        let band = exp(-abs(d+0.035)/max(p.membrane,0.001))*inside;
        let ribphase = (35.0+65.0*p.intricacy)*p.rib_density*r + 5.0*sin(6.0*a+phase)+3.0*sin(9.0*r-phase);
        let ribs = pow(0.5+0.5*cos(ribphase),14.0);
        let lace = pow(0.5+0.5*sin(48.0*a+12.0*r+phase),18.0);
        let flowing = 0.5+0.5*sin(12.0*r-2.0*t+3.0*sin(4.0*a+phase));
        let hue = p.hue+k*p.dispersion+0.1*t+0.16*folds+p.iridescence*(0.38*sin(a+phase)+2.4*d)+p.emergence*life*0.8;
        let tint = mix(vec3f(0.72,0.34,0.58),pearl(hue),p.iridescence);
        let opacity = band*(1.0-p.transparency);
        col *= 1.0-opacity;
        col += tint*(0.22*edge+0.04*halo+band*(0.045+0.13*ribs*p.intricacy+0.08*lace*p.lace))*(0.65+0.35*flowing);
        col += vec3f(1.0,0.81,0.53)*edge*0.035;
        col += pearl(hue+0.2)*band*p.emergence*(0.3*life+0.55*length(grad));
    }
    let heart = exp(-r0*r0/0.006)*(0.8+0.2*sin(t*1.7));
    col += p.core*vec3f(0.72,0.39,0.19)*heart;
    col = vec3f(1.0)-exp(-col*p.bloom*1.6);
    return vec4f(pow(max(col,vec3f(0.0)),vec3f(0.88)),1.0);
}
