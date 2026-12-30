// The page as the shell's computer: its screen, its workspaces with their windows, and its keyboard.
import init, * as shell from './shell/shell.js';
import { apps } from './apps.js';

export { shell };
export const CONFIG = '/home/you/.config/speshell/config.ini';
const GAP = 10;
/** The dashboard's width, with the space around it. */
const DASHBOARD = 456;

const root = document.documentElement;
const stage = document.getElementById('stage');
let running = false;
/** Whether the visitor, and not the page, is using the desktop. */
let using = false;
/** Whether the shell waits for words. */
let taken = false;
/** The workspace whose windows leave room at the left. */
let kept = { space: 0, room: 0 };
/** Whether the cards are on the right, and the other windows on the left. */
let mirrored = false;
const listeners = { file: [], theme: [], use: [], go: [] };

export const on = (what, f) => listeners[what].push(f);
const tell = (what, ...args) => listeners[what].forEach((f) => f(...args));

/** What the shell answers to `speshell msg LINE`. */
export const msg = (line) => (running ? shell.msg(line) : '');

// ── Workspaces, side by side, and their windows ─────────────

const strip = document.createElement('div');
let spaces = [];
let active = 1;
/** Newest focus first. */
let windows = [];
let made = 0;
/** How high the window last pressed is over the others. */
let lifted = 0;

const here = (space = active) => windows.filter((w) => w.space === space);
export const find = (app, space = active) => here(space).find((w) => w.app === app);

/** Tells the shell what is open. */
function report() {
  if (!running) return;
  const list = windows.map((w) => ({ id: w.id, app_id: w.app, title: w.title, workspace: w.space }));
  const workspaces = spaces.map((_, i) => ({ id: i + 1, active: i + 1 === active, title: here(i + 1).map((w) => w.title).join(', ') }));
  shell.desk(JSON.stringify({ windows: list, workspaces }));
}

// ── The bar and the dashboard change places ─────────────────

const BAR = 'speshell-bar';
const PANEL = 'speshell-panel';
/** Where one of them is when out of sight: past its own edge. */
function away({ classList, offsetTop: top, offsetHeight: height }) {
  if (classList.contains(PANEL)) return 'translateX(-110%)';
  return `translateY(${top > stage.clientHeight / 2 ? stage.clientHeight - top : -top - height}px)`;
}
const calm = matchMedia('(prefers-reduced-motion: reduce)');
const frame = () => new Promise(requestAnimationFrame);
const shown = (name) => stage.querySelector(`canvas.${name}:not(.leaving)`);
const glide = (el, from, to = 'none') => el.animate({ transform: [from, to] }, { duration: 1000, easing: 'cubic-bezier(.45, .05, .4, 1)', fill: 'both' });
/** Pictures of the shell's windows that are leaving, by name. */
const leaving = {};
/** The page's windows on their way. */
let gliding = [];

/** Leaves a picture of one of the shell's windows where it is, as the window itself closes at once. */
function leave(name) {
  const own = shown(name);
  if (!own) return;
  const { transform, visibility } = getComputedStyle(own);
  const copy = own.cloneNode();
  copy.getContext('2d').drawImage(own, 0, 0);
  copy.classList.add('leaving');
  copy.style.transform = visibility === 'hidden' ? away(own) : transform;
  leaving[name]?.remove();
  leaving[name] = copy;
  own.after(copy);
}

/** Has the windows change sides, each held where it was until its glide plays. */
function mirror() {
  const left = ({ el }) => el.getBoundingClientRect().left;
  const before = here().map((w) => [w, left(w)]);
  gliding.forEach((g) => g.cancel());
  mirrored = !mirrored;
  strip.classList.add('placing');
  layout();
  gliding = before.map(([w, was]) => glide(w.el, `translateX(${was - left(w)}px)`));
  gliding.forEach((g) => g.pause());
  strip.classList.remove('placing');
}

/** Has the bar and the dashboard change places, which `change` tells the shell. What comes is drawn out of sight first, so that everything then moves as one. */
export async function swap(dashboard, change) {
  if (dashboard === mirrored) return change();
  const [going, coming] = dashboard ? [BAR, PANEL] : [PANEL, BAR];
  leave(going);
  stage.classList.add('swapping');
  find('speshell').el.style.zIndex = ++lifted;
  mirror();
  const mine = gliding;
  change();
  // The shell reads its config a moment later.
  for (let n = 0; n < 90 && (shown(going) || !shown(coming)); n++) await frame();
  await frame();
  await frame();
  if (mine !== gliding) return;
  stage.classList.remove('swapping');
  const [arriving, gone, was] = [shown(coming), leaving[going], leaving[coming]];
  const moves = [...mine];
  if (arriving) {
    moves.push(glide(arriving, was ? getComputedStyle(was).transform : away(arriving)));
    // What takes the pointer for it is smaller, and goes as far.
    moves.push(glide(arriving.nextElementSibling, getComputedStyle(arriving).transform));
  }
  if (gone) moves.push(glide(gone, gone.style.transform, away(gone)));
  was?.remove();
  delete leaving[coming];
  for (const move of moves) {
    move.onfinish = () => {
      if (move.effect.target === gone) gone.remove();
      if (leaving[going] === gone) delete leaving[going];
      move.cancel();
    };
    if (calm.matches) move.finish();
    else move.play();
  }
}

/** Has the cards leave the dashboard its side, where it was the config that changed. */
export function side(dashboard) {
  if (dashboard === mirrored) return;
  mirrored = dashboard;
  layout();
}

/** The card floats halfway up on the left, or on the right when mirrored, without reaching the middle, where the launcher opens. One more window floats in the corner, or beside a mirrored card; several share the room, newest first. One that was dragged stays where it was put. */
function layout() {
  const style = getComputedStyle(stage);
  const [top, right, bottom, reserved] = ['top', 'right', 'bottom', 'left'].map((side) => parseFloat(style.getPropertyValue('--reserved-' + side)) || 0);
  const [y, w, h] = [top + GAP, stage.clientWidth - right, stage.clientHeight - top - bottom - 2 * GAP];
  const from = (space) => reserved + (space === kept.space ? kept.room : 0);
  for (const { el, at, space } of windows.filter((o) => o.at)) {
    const left = from(space);
    const within = (v, low, high) => Math.max(low, Math.min(high, v)) + 'px';
    el.style.left = within(at[0], left + 80 - el.offsetWidth, w - 80);
    el.style.top = within(at[1], top, top + h - 40);
  }
  const side = (space, left, width) => (mirrored ? from(space) + w - left - width : left);
  const place = ({ el }, sides) => Object.entries(sides).forEach(([side, length]) => (el.style[side] = length + 'px'));
  spaces.forEach((_, i) => {
    const [first, ...rest] = here(i + 1).sort((a, b) => a.made - b.made);
    if (!first) return;
    const left = from(i + 1);
    const edge = left + Math.max(16, Math.min(40, (w - left) * 0.024));
    const card = Math.max(296, Math.min(372, (w - left - 640) / 2 - edge + left - 20));
    // Where two don't fit side by side, they are one over the other.
    const beside = Math.round(edge + card + 24);
    const x = w - beside < 320 ? edge : beside;
    place(first, { width: card });
    if (!first.at) place(first, { left: side(i + 1, edge, card), top: Math.max(y, (stage.clientHeight - first.el.offsetHeight) / 2) });
    const others = rest.filter((o) => !o.at);
    if (others.length === 1) {
      const beyond = w - x - DASHBOARD - GAP;
      const most = mirrored && beyond > 460 ? beyond : w - x - edge + left;
      const [width, height] = others[0].alone.map((size, n) => Math.min(size, [most, h][n]));
      return place(others[0], { left: side(i + 1, mirrored ? x : w - edge + left - width, width), top: Math.max(y, y + h + GAP - edge + left - height), width, height });
    }
    const whole = others.reduce((sum, o) => sum + o.share, 0);
    let at = y;
    for (const o of others.reverse()) {
      const height = ((h - (others.length - 1) * GAP) * o.share) / whole;
      place(o, { left: side(i + 1, x, w - x - GAP), top: at, width: w - x - GAP, height });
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
  el.style.zIndex = ++lifted;
  el.classList.add('window', window.app + '-window');
  el.setAttribute('aria-label', window.title);
  el.addEventListener('pointerdown', (e) => drag(window, e));
  el.addEventListener('pointerenter', () => window.space === active && windows.includes(window) && focus(window));
  windows = window.space === active ? [window, ...windows] : [...windows, window];
  spaces[window.space - 1].append(el);
  layout();
  changed();
  return window;
}

/** Raises a window that is pressed, and moves it with a pointer that holds it by its edge or anywhere empty. */
function drag(window, down) {
  const { el } = window;
  el.style.zIndex = ++lifted;
  if (down.button || down.target.closest('a, button, input, textarea, code, pre, p, h4, .fetch')) return;
  if (el.offsetWidth > el.clientWidth && down.offsetX >= el.clientWidth) return;
  const grip = [down.clientX - el.offsetLeft, down.clientY - el.offsetTop];
  const move = (e) => {
    if (!window.at) {
      if (Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) < 5) return;
      el.style.width = el.offsetWidth + 'px';
    }
    el.classList.add('held');
    window.at = [e.clientX - grip[0], e.clientY - grip[1]];
    layout();
  };
  const end = () => {
    el.classList.remove('held');
    for (const kind of ['pointerup', 'pointercancel']) el.removeEventListener(kind, end);
    el.removeEventListener('pointermove', move);
  };
  el.setPointerCapture(down.pointerId);
  el.addEventListener('pointermove', move);
  for (const kind of ['pointerup', 'pointercancel']) el.addEventListener(kind, end);
}

/** Finds an app on a workspace, or opens it there. */
export function open(app, space = active) {
  const there = find(app, space);
  if (!there) return launch(app, space);
  there.el.style.zIndex = ++lifted;
  focus(there);
  return there;
}

/** Opens another window of an app. */
function launch(app, space = active) {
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
    space.style.left = i * 100 + '%';
    space.inert = i > 0;
    strip.append(space);
    return space;
  });
  cards.forEach((el, i) => add(el, { app: 'speshell', space: i + 1, title: el.querySelector('h1, h2').textContent }));
}

/** Slides to a workspace, where there is one. */
export function go(space) {
  if (space === active || !spaces[space - 1]) return;
  active = space;
  document.activeElement?.blur();
  strip.style.transform = `translateX(${-100 * (space - 1)}%)`;
  spaces.forEach((el, i) => (el.inert = i + 1 !== active));
  changed();
  tell('go');
}

// ── What the shell asks of the page ─────────────────────────

const SITE = 'https://speshell.vcoscrato.com/docs';
/** The calls in the calendar are made up. */
const CALL = /^https:\/\/(meet\.google\.com|zoom\.us)\//;

const host = {
  run([program, ...args]) {
    if (program === 'terminal') launch('terminal').api.run(args.slice(1).join(' '));
    else if (!args.length) return;
    // The config file is on the last screen.
    else if (args[0].startsWith('/')) go(spaces.length);
    else if (args[0] === SITE) open('docs');
    else if (CALL.test(args[0])) shell.notify('speshell', 'Speshell', 'No one to call', 'The calendar on this page is made up.');
    else window.open(args[0], '_blank', 'noopener');
  },
  focus(id) {
    const window = windows.find((w) => w.id === id);
    if (!window) return;
    go(window.space);
    window.el.style.zIndex = ++lifted;
    focus(window);
  },
  workspace: go,
  room(space, room) {
    kept = { space, room };
    layout();
  },
  paste: (text) => here().find((w) => w.api?.insert)?.api.insert(text),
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
  keyboard(has) {
    taken = has;
    if (has && using) stage.focus({ preventScroll: true });
  },
  /** Only when the visitor asked for it: a page has no business in anyone's clipboard. */
  copied: (text) => void (navigator.userActivation?.isActive && navigator.clipboard?.writeText(text).catch(() => {})),
  brightness: (percent) => stage.style.setProperty('--dark', (1 - percent / 100) * 0.75),
};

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

const turns = { PageUp: -1, PageDown: 1 };

/** How far the wheel went, when it last moved, and when it last turned to a workspace: 0 once it has rested. */
let [travel, moved, turned] = [0, 0, 0];

/** The wheel over the desktop, or over a window with nothing left to scroll, goes to the next workspace. */
function wheel(e) {
  if (e.defaultPrevented || e.ctrlKey || taken || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
  for (let el = e.target; el !== stage; el = el.parentElement) {
    if (getComputedStyle(el).overflowY === 'auto' && (e.deltaY > 0 ? el.scrollTop + el.clientHeight < el.scrollHeight - 1 : el.scrollTop > 0)) return;
  }
  e.preventDefault();
  const step = e.deltaMode ? 100 * Math.sign(e.deltaY) : e.deltaY;
  if (e.timeStamp - moved > 150) [travel, turned] = [0, 0];
  moved = e.timeStamp;
  // What a touchpad still rolls after a turn is no other.
  if (turned && (Math.abs(step) < 100 || e.timeStamp - turned < 300)) return;
  travel += step;
  if (Math.abs(travel) < 100) return;
  use(true);
  go(active + Math.sign(travel));
  [travel, turned] = [0, e.timeStamp];
}

const typing = () => document.activeElement?.matches('textarea, input');

/** Starts the shell on the stage, with a workspace for each card; false when this browser can't. */
export async function start(cards) {
  const get = (name) => fetch(name).then((r) => (r.ok ? r : Promise.reject(new Error(name))));
  const fonts = ['NotoSans-Regular', 'NotoSans-Medium', 'NotoSans-Bold', 'NotoSans-Italic'];
  const [files, faces] = await Promise.all([
    get('shell/files.json').then((r) => r.text()),
    Promise.all(fonts.map((f) => get(`fonts/${f}.ttf`).then(async (r) => new Uint8Array(await r.arrayBuffer())))),
    init(),
  ]);
  const changes = [];
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) changes.push(['mode = maximum', 'mode = saver']);
  if (innerWidth < 1320) changes.push(['width = 640', 'width = 560']);

  const size = () => shell.screen(stage, stage.clientWidth, stage.clientHeight, devicePixelRatio);
  size();
  if (!shell.start(host, configured(files, changes), faces)) return false;
  running = true;
  settle(cards);
  COPIES.forEach((text, i) => setTimeout(() => shell.copied(text), 120 * i));
  new ResizeObserver(() => (size(), layout())).observe(stage);
  new MutationObserver(layout).observe(stage, { attributes: true, attributeFilter: ['style'] });

  /** Whether the press under way has clicked already. */
  let clicked = false;
  stage.addEventListener('pointerdown', (e) => {
    use(true);
    clicked = false;
    // A card's button does what it says at once, where elsewhere the first click closes what is open. A touch may not copy or open a page yet.
    if (!e.target.matches('.speshell-dim') || e.pointerType !== 'mouse' || e.button || e.altKey || e.ctrlKey || e.shiftKey || e.metaKey) return;
    const [, below] = document.elementsFromPoint(e.clientX, e.clientY);
    const under = below?.closest('.card a, .card button');
    if (!under) return;
    e.stopPropagation();
    under.click();
    clicked = true;
  }, true);
  // With what was open gone, the press may end on the button too.
  stage.addEventListener('click', (e) => {
    if (!clicked || !e.isTrusted || !e.detail) return;
    clicked = false;
    e.preventDefault();
    e.stopPropagation();
  }, true);
  document.addEventListener('copy', () => {
    if (stage.inert) return;
    const field = document.activeElement;
    const text = typing() ? field.value.slice(field.selectionStart, field.selectionEnd) : String(getSelection());
    if (text) shell.copied(text);
  });
  document.addEventListener('paste', (e) => {
    if (stage.inert) return;
    const text = e.clipboardData?.getData('text/plain');
    if (text && taken && !typing() && shell.paste(text)) e.preventDefault();
  });
  stage.addEventListener('wheel', wheel, { passive: false });
  document.addEventListener('keydown', (e) => {
    if (stage.inert || e.altKey || e.defaultPrevented || e.isComposing) return;
    if (e.ctrlKey || e.metaKey) {
      if (e.shiftKey || e.key.toLowerCase() !== 'k') return;
      e.preventDefault();
      use(true);
      shell.msg('launcher toggle');
    } else if (!e.shiftKey && !taken && !typing() && turns[e.key]) {
      e.preventDefault();
      use(true);
      go(active + turns[e.key]);
    } else if (taken && document.activeElement === document.body && ((e.key.length === 1 && e.key !== ' ') || ['Escape', 'Enter', 'Backspace'].includes(e.key))) {
      // The shell is waiting for words, though nobody clicked it.
      e.preventDefault();
      use(true);
      stage.focus({ preventScroll: true });
      shell.typeText(e.key);
    }
  });
  return true;
}
