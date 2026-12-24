// The page as the shell's computer: its screen, its workspaces with their windows, and its keyboard.
import init, * as shell from './shell/shell.js';
import { apps } from './apps.js';

export { shell };
export const CONFIG = '/home/you/.config/speshell/config.ini';
const OUTPUT = 'DP-1';
const GAP = 10;

const root = document.documentElement;
const stage = document.getElementById('stage');
let running = false;
/** Whether the visitor, and not the page, is using the desktop. */
let using = false;
/** Whether the shell waits for words. */
let taken = false;
const listeners = { workspace: [], file: [], theme: [], use: [] };

export const on = (what, f) => listeners[what].push(f);
const tell = (what, ...args) => listeners[what].forEach((f) => f(...args));

/** What the shell answers to `speshell msg LINE`. */
export const msg = (line) => (running ? shell.msg(line) : '');

// ── Workspaces, one above the other, and their windows ──────

const strip = document.createElement('div');
let spaces = [];
let active = 1;
/** Newest focus first. */
let windows = [];
let made = 0;

const here = (space = active) => windows.filter((w) => w.space === space);
export const find = (app, space = active) => here(space).find((w) => w.app === app);

/** Tells the shell what is open. */
function report() {
  if (!running) return;
  const list = windows.map((w) => ({ id: w.id, app_id: w.app, title: w.title, workspace: String(w.space), output: OUTPUT }));
  const workspaces = spaces.map((_, i) => ({ id: i + 1, active: i + 1 === active, occupied: here(i + 1).length > 0, title: here(i + 1).map((w) => w.title).join(', ') }));
  shell.desk(JSON.stringify({ focused: OUTPUT, windows: list, workspaces: { [OUTPUT]: workspaces } }));
}

/** The card floats on the left, without reaching the middle, where the launcher opens. One more window floats in the corner; several share the room, newest first. */
function layout() {
  const style = getComputedStyle(stage);
  const [top, bottom] = ['--reserved-top', '--reserved-bottom'].map((name) => parseFloat(style.getPropertyValue(name)) || 0);
  const [y, w, h] = [top + GAP, stage.clientWidth, stage.clientHeight - top - bottom - 2 * GAP];
  const edge = Math.max(16, Math.min(40, w * 0.024));
  const card = Math.max(296, Math.min(372, (w - 640) / 2 - edge - 20));
  const x = Math.round(edge + card + 24);
  const place = ({ el }, sides) => Object.entries(sides).forEach(([side, length]) => (el.style[side] = length + 'px'));
  spaces.forEach((_, i) => {
    const [first, ...others] = here(i + 1).sort((a, b) => a.made - b.made);
    if (!first) return;
    place(first, { left: edge, top: y + h / 2, width: card });
    if (others.length === 1) {
      const [width, height] = others[0].alone.map((size, n) => Math.min(size, [w - x - edge, h][n]));
      return place(others[0], { left: w - edge - width, top: y + h + GAP - edge - height, width, height });
    }
    const whole = others.reduce((sum, o) => sum + o.share, 0);
    let at = y;
    for (const o of others.reverse()) {
      const height = ((h - (others.length - 1) * GAP) * o.share) / whole;
      place(o, { left: x, top: at, width: w - x - GAP, height });
      at += height + GAP;
    }
  });
}

function mark() {
  const [first] = here();
  windows.forEach((w) => w.el.classList.toggle('focused', w === first));
}

function changed() {
  mark();
  report();
}

export function focus(window) {
  if (windows[0] === window) return;
  windows = [window, ...windows.filter((w) => w !== window)];
  changed();
}

function add(el, window) {
  Object.assign(window, { id: 'w' + ++made, made, el });
  el.classList.add('window', window.app + '-window');
  el.setAttribute('aria-label', window.title);
  el.addEventListener('pointerenter', () => window.space === active && windows.includes(window) && focus(window));
  windows = window.space === active ? [window, ...windows] : [...windows, window];
  spaces[window.space - 1].append(el);
  layout();
  changed();
  return window;
}

/** Opens an app on a workspace, or finds it there. */
export function open(app, space = active) {
  const there = find(app, space);
  if (there) return focus(there), there;
  const el = document.createElement('section');
  const { make, ...about } = apps[app];
  const window = { app, space, ...about };
  window.api = make(el, () => close(window));
  return add(el, window);
}

export function close(window) {
  windows = windows.filter((w) => w !== window);
  window.el.classList.add('gone');
  setTimeout(() => window.el.remove(), 180);
  layout();
  changed();
}

/** Makes the page's own cards the first window of each workspace. */
function settle(cards) {
  strip.className = 'spaces';
  stage.append(strip);
  spaces = cards.map((_, i) => {
    const space = document.createElement('div');
    space.className = 'space';
    space.style.top = i * 100 + '%';
    space.inert = i > 0;
    strip.append(space);
    return space;
  });
  cards.forEach((el, i) => add(el, { app: 'speshell', space: i + 1, title: el.querySelector('h1, h2').textContent }));
}

/** Moves the workspaces with the page: `at` is 1.5 halfway from the second to the third. */
export const slide = (at) => (strip.style.transform = `translateY(${-100 * at}%)`);

export function go(space) {
  active = space;
  spaces.forEach((el, i) => (el.inert = i + 1 !== active));
  changed();
}

// ── What the shell asks of the page ─────────────────────────

const SITE = 'https://speshell.vcoscrato.com/docs';
/** The calls in the calendar are made up. */
const CALL = /^https:\/\/(meet\.google\.com|zoom\.us)\//;

const host = {
  run(_, [program, ...args]) {
    if (program === 'terminal') open('terminal').api.run(args.join(' '));
    else if (program !== 'xdg-open') tell('workspace', spaces.length);
    else if (args[0] === SITE) open('docs');
    else if (CALL.test(args[0])) shell.notify('speshell', 'Speshell', 'No one to call', 'The calendar on this page is made up.', []);
    else window.open(args[0], '_blank', 'noopener');
  },
  focus(id) {
    const window = windows.find((w) => w.id === id);
    if (!window) return;
    if (window.space !== active) tell('workspace', window.space);
    focus(window);
  },
  workspace: (_, space) => tell('workspace', space),
  paste: (_, text) => here().find((w) => w.api?.insert)?.api.insert(text),
  worn(theme, version, colors) {
    root.dataset.theme = theme;
    root.style.colorScheme = version;
    for (const color of colors) {
      const [name, value] = color.split(' ');
      root.style.setProperty('--' + name, value);
    }
    tell('theme', theme);
  },
  changed: (path) => tell('file', path),
  keyboard(_, has) {
    taken = has;
    if (has && using) stage.focus({ preventScroll: true });
  },
  /** Only when the visitor asked for it: a page has no business in anyone's clipboard. */
  copied: (text) => void (navigator.userActivation?.isActive && navigator.clipboard?.writeText(text).catch(() => {})),
  brightness: (percent) => stage.style.setProperty('--dark', (1 - percent / 100) * 0.75),
};

export const type = (text) => shell.typeText(OUTPUT, text);

export function use(now) {
  using = now;
  if (now) tell('use');
}

/** What was copied before the visitor came. */
const COPIES = ['#efa57d', 'speshell theme set water', 'The last train back leaves at 18:10 from platform 4.', 'https://wiki.hypr.land'];

/** Changes lines of the made-up config before the shell first reads it. */
function configured(files, changes) {
  const list = JSON.parse(files);
  const config = list.find(([path]) => path === CONFIG);
  for (const [line, instead] of changes) config[1] = config[1].replace(line, instead);
  return JSON.stringify(list);
}

const typing = () => document.activeElement?.matches('textarea, input');

/** Starts the shell on the stage, with a workspace for each card; false when this browser can't. */
export async function start(cards) {
  const get = (name) => fetch(name).then((r) => (r.ok ? r : Promise.reject(new Error(name))));
  const fonts = ['NotoSans-Regular', 'NotoSans-Medium', 'NotoSans-Bold', 'NotoSans-Italic'];
  const [files, ...faces] = await Promise.all([
    get('shell/files.json').then((r) => r.text()),
    ...fonts.map((f) => get(`fonts/${f}.ttf`).then(async (r) => new Uint8Array(await r.arrayBuffer()))),
    init(),
  ]);
  const changes = [];
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) changes.push(['mode = maximum', 'mode = saver']);
  if (innerWidth < 1320) changes.push(['width = 640', 'width = 560']);

  const size = () => shell.screen(OUTPUT, stage, stage.clientWidth, stage.clientHeight, devicePixelRatio);
  size();
  if (!shell.start(host, configured(files, changes), faces)) return false;
  running = true;
  shell.show(OUTPUT, true);
  settle(cards);
  COPIES.forEach((text, i) => setTimeout(() => shell.copied(text), 120 * i));
  new ResizeObserver(() => (size(), layout())).observe(stage);
  new MutationObserver(layout).observe(stage, { attributes: true, attributeFilter: ['style'] });

  stage.addEventListener('pointerdown', () => use(true), true);
  document.addEventListener('copy', () => {
    const field = document.activeElement;
    const text = typing() ? field.value.slice(field.selectionStart, field.selectionEnd) : String(getSelection());
    if (text) shell.copied(text);
  });
  document.addEventListener('paste', (e) => {
    const text = e.clipboardData?.getData('text/plain');
    if (text && taken && !typing() && shell.paste(OUTPUT, text)) e.preventDefault();
  });
  document.addEventListener('keydown', (e) => {
    if (e.shiftKey || e.altKey) return;
    if (e.ctrlKey || e.metaKey) {
      if (e.key.toLowerCase() !== 'k') return;
      e.preventDefault();
      use(true);
      shell.msg('launcher toggle');
    } else if (taken && document.activeElement === document.body && ((e.key.length === 1 && e.key !== ' ') || ['Escape', 'Enter', 'Backspace'].includes(e.key))) {
      // The shell is waiting for words, though nobody clicked it.
      e.preventDefault();
      use(true);
      stage.focus({ preventScroll: true });
      type(e.key);
    }
  });
  return true;
}
