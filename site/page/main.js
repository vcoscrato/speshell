// Three screens, each a workspace whose first window is the page's own card. Without the desktop, they have pictures.
import * as desk from './desk.js';

const root = document.documentElement;
const steps = [...document.querySelectorAll('.step')];
const calmly = matchMedia('(prefers-reduced-motion: reduce)').matches;

for (const button of document.querySelectorAll('[data-copy]')) {
  button.addEventListener('click', async () => {
    await navigator.clipboard.writeText(button.dataset.copy);
    button.textContent = 'Copied';
    setTimeout(() => (button.textContent = 'Copy'), 1600);
  });
}

// ── The settings on the page: a click gives a line its other value ──

const values = [...document.querySelectorAll('[data-values]')];

function setting(button) {
  const text = desk.shell.read(desk.CONFIG);
  const { section, key } = button.dataset;
  const at = text.indexOf(`\n${key} = `, text.indexOf(`[${section}]`)) + key.length + 4;
  const end = text.indexOf('\n', at);
  return { value: text.slice(at, end), set: (value) => desk.shell.write(desk.CONFIG, text.slice(0, at) + value + text.slice(end)) };
}

function turn(button) {
  const { value, set } = setting(button);
  set(button.dataset.values.split(' ').find((v) => v !== value));
}

// ── What each screen shows by itself, once ──────────────────

/** What is under way: a newer one, or the visitor, ends it. */
let turnOf = 0;
const later = (ms, f) => {
  const mine = turnOf;
  setTimeout(() => mine === turnOf && f(), ms);
};
const scenes = {
  welcome() {
    const { api } = desk.open('terminal');
    later(500, () => api.type('fastfetch'));
    later(2600, () => api.type('speshell timer start 5m Tea'));
  },
  parts() {
    later(700, () => desk.msg('launcher open'));
    [...'docs'].forEach((c, i) => later(1700 + i * 110, () => desk.type(c)));
    later(2900, () => desk.type('Enter'));
  },
  yours() {
    const position = values.find((b) => b.dataset.key === 'position');
    const back = () => (turn(position), (undo = null));
    later(900, () => (turn(position), (undo = back)));
    later(3300, back);
    later(4300, () => desk.find('terminal')?.api.type('speshell theme list'));
  },
};
/** Ends a scene that was left halfway. */
let undo = null;

const played = new Set();
function play() {
  const { id } = steps[here];
  if (calmly || played.has(id)) return;
  played.add(id);
  scenes[id]();
}

let here = 0;
function arrive(n) {
  if (n === here) return;
  turnOf++;
  undo?.();
  here = n;
  document.activeElement?.blur();
  desk.use(false);
  desk.shell.calm();
  desk.go(n + 1);
  play();
}

const visit = (n) => scrollTo({ top: n * innerHeight, behavior: calmly ? 'instant' : 'smooth' });

let turned = 0;
function wheel(e) {
  const notch = e.deltaMode ? e.deltaY : Math.trunc(e.deltaY / 100);
  if (!notch || e.ctrlKey || e.defaultPrevented) return;
  for (let el = e.target; el instanceof Element; el = el.parentElement) {
    if (getComputedStyle(el).overflowY === 'auto' && (notch > 0 ? el.scrollTop + el.clientHeight < el.scrollHeight - 1 : el.scrollTop > 0)) return;
  }
  e.preventDefault();
  if (e.timeStamp - turned < 450) return;
  turned = e.timeStamp;
  visit(Math.max(0, Math.min(steps.length - 1, here + Math.sign(notch))));
}

// ── The parts ───────────────────────────────────────────────

const show = (line) => () => (desk.shell.calm(), later(120, () => desk.msg(line)));
const parts = {
  launcher: show('launcher open'),
  clipboard: show('clipboard open'),
  notes: show('notes open'),
  calendar: show('panel open clock'),
  weather: show('panel open weather'),
  dictation() {
    show('tool dictate')();
    later(9000, () => desk.msg('tool dictate'));
    later(10600, () => (desk.open('text'), desk.msg('tool dictate')));
  },
  sound: show('panel open audio'),
  wifi: show('panel open network'),
  lock: show('lock'),
};

function live() {
  root.classList.add('ready');
  desk.open('text', 2);
  const console = desk.open('terminal', 3);
  if (calmly) (desk.open('docs', 2), desk.open('terminal').api.run('fastfetch'));
  for (const button of document.querySelectorAll('[data-part]')) {
    button.addEventListener('click', () => {
      turnOf++;
      desk.use(true);
      parts[button.dataset.part]();
    });
  }
  const read = () => values.forEach((b) => (b.textContent = setting(b).value));
  values.forEach((b) => b.addEventListener('click', () => (turnOf++, (undo = null), turn(b))));
  desk.on('file', (path) => path === desk.CONFIG && read());

  const worn = [...document.querySelectorAll('[data-theme-id]')];
  const mark = () => worn.forEach((b) => b.setAttribute('aria-pressed', b.dataset.themeId === root.dataset.theme));
  worn.forEach((b) => b.addEventListener('click', () => (turnOf++, console.api.type('speshell theme set ' + b.dataset.themeId))));
  desk.on('theme', mark);
  mark();

  desk.on('use', () => turnOf++);
  desk.on('workspace', (space) => visit(space - 1));
  document.querySelector('[data-next]').addEventListener('click', () => visit(1));
  const follow = () => {
    desk.slide(scrollY / innerHeight);
    arrive(Math.min(steps.length - 1, Math.round(scrollY / innerHeight)));
  };
  addEventListener('scroll', follow, { passive: true });
  // A notch of a mouse's wheel is a screen; a touchpad scrolls between them.
  addEventListener('wheel', wheel, { passive: false });
  addEventListener('resize', follow);
  follow();
  play();
}

/** A tap on a part shows its picture. */
function still() {
  const picture = document.querySelector('#parts .still');
  const buttons = [...document.querySelectorAll('[data-part]')];
  const pick = (button) => {
    if (root.classList.contains('live')) return;
    picture.src = `pictures/${button.dataset.part}.jpg`;
    picture.alt = button.textContent;
    buttons.forEach((b) => b.setAttribute('aria-pressed', b === button));
  };
  buttons.forEach((b) => b.addEventListener('click', () => pick(b)));
  pick(buttons[0]);
  frozen(true);
}

const frozen = (on) => (document.querySelector('.config').inert = document.querySelector('.themes').inert = on);

async function begin() {
  if (await desk.start(steps.map((step) => step.querySelector('.card'))).catch((e) => console.error(e))) {
    frozen(false);
    document.querySelectorAll('[data-part]').forEach((b) => b.removeAttribute('aria-pressed'));
    return live();
  }
  console.warn('The desktop needs WebGL 2 on a graphics card: here are pictures instead.');
  root.classList.remove('live');
  still();
}

if (room.matches) begin();
else {
  still();
  // A tiled window that is given more room.
  const grown = () => {
    const seen = steps.findLastIndex((step) => step.getBoundingClientRect().top < innerHeight / 2);
    root.classList.add('live');
    scrollTo({ top: seen * innerHeight, behavior: 'instant' });
    begin();
  };
  room.addEventListener('change', grown, { once: true });
}
