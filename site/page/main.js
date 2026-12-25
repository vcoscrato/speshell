// Three workspaces, each with one of the page's own cards as its first window. Without the desktop, they are pictures below each other.
import * as desk from './desk.js';

const root = document.documentElement;
const steps = [...document.querySelectorAll('.step')];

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

// ── The parts ───────────────────────────────────────────────

/** What is under way: a newer one, or the visitor, ends it. */
let turnOf = 0;
const later = (ms, f) => {
  const mine = turnOf;
  setTimeout(() => mine === turnOf && f(), ms);
};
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
  desk.open('terminal').api.run('fastfetch');
  desk.open('text', 2);
  desk.open('docs', 2);
  desk.open('terminal', 3).api.run('speshell theme list');
  for (const button of document.querySelectorAll('[data-part]')) {
    button.addEventListener('click', () => {
      desk.use(true);
      parts[button.dataset.part]();
    });
  }
  const read = () => values.forEach((b) => (b.textContent = setting(b).value));
  values.forEach((b) => b.addEventListener('click', () => turn(b)));
  desk.on('file', (path) => path === desk.CONFIG && read());

  const worn = [...document.querySelectorAll('[data-theme-id]')];
  const mark = () => worn.forEach((b) => b.setAttribute('aria-pressed', b.dataset.themeId === root.dataset.theme));
  worn.forEach((b) => b.addEventListener('click', () => desk.open('terminal').api.type('speshell theme set ' + b.dataset.themeId)));
  desk.on('theme', mark);
  mark();

  desk.on('use', () => turnOf++);
  document.querySelector('[data-next]').addEventListener('click', () => desk.go(2));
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
    begin().then(() => desk.go(seen + 1));
  };
  room.addEventListener('change', grown, { once: true });
}
