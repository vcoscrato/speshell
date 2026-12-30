// Three workspaces, each with one of the page's own cards as its first window. Without the desktop, they are pictures below each other.
let desk;

const root = document.documentElement;
const steps = [...document.querySelectorAll('.step')];

const stage = document.getElementById('stage');
const room = matchMedia('(min-width: 740px) and (min-height: 600px)');

document.addEventListener('click', async (event) => {
  const button = event.target.closest('[data-copy]');
  if (!button) return;
  try {
    await navigator.clipboard.writeText(button.dataset.copy);
    button.textContent = 'Copied';
  } catch {
    getSelection().selectAllChildren(button.previousElementSibling);
    button.textContent = 'Selected';
  }
  clearTimeout(button.reset);
  button.reset = setTimeout(() => (button.textContent = 'Copy'), 1600);
});

// ── The settings on the page: a click gives a line its other value ──

function setting({ section, key }) {
  const text = desk.shell.read(desk.CONFIG);
  const lines = text.split('\n');
  const start = lines.indexOf(`[${section}]`);
  const prefix = key + ' = ';
  for (let i = start + 1; start >= 0 && i < lines.length && !lines[i].startsWith('['); i++) {
    if (lines[i].startsWith(prefix)) {
      return {
        value: lines[i].slice(prefix.length),
        set(value) {
          lines[i] = prefix + value;
          desk.shell.write(desk.CONFIG, lines.join('\n'));
        },
      };
    }
  }
}

function turn(button) {
  const entry = setting(button.dataset);
  if (entry) entry.set(button.dataset.values.split(' ').find((v) => v !== entry.value));
}

// ── The bar or the dashboard ────────────────────────────────

const bar = () => setting({ section: 'Bar', key: 'enabled' });
const hasBar = () => bar().value === 'true';

function choose(either) {
  stage.querySelectorAll('[data-either]').forEach((b) => b.setAttribute('aria-pressed', b.dataset.either === either));
  desk.swap(either === 'dashboard', () => {
    bar().set(String(either === 'bar'));
    desk.msg(either === 'bar' ? 'dashboard close' : 'dashboard open');
  });
}

// ── The parts ───────────────────────────────────────────────

/** What is under way: a newer one, or the visitor, ends it. */
let turnOf = 0;
const later = (ms, f) => {
  const mine = turnOf;
  setTimeout(() => mine === turnOf && f(), ms);
};
const show = (line) => () => (desk.shell.calm(false), later(120, () => desk.msg(line)));
/** A panel hangs from the bar, or is in the dashboard. */
const panel = (name) => () => (hasBar() ? show('panel open ' + name)() : (desk.shell.calm(true), desk.msg('dashboard open ' + name)));
const parts = {
  launcher: show('launcher open'),
  dashboard: show('dashboard open'),
  clipboard: show('clipboard open'),
  notes: show('notes open'),
  calendar: panel('clock'),
  weather: panel('weather'),
  dictation() {
    show('tool dictate')();
    later(9000, () => desk.msg('tool dictate'));
    later(10600, () => (desk.open('text'), desk.msg('tool dictate')));
  },
  sound: panel('audio'),
  wifi: panel('network'),
  lock: show('lock'),
};

function live() {
  stage.querySelectorAll('[inert].config, [inert].themes').forEach((el) => (el.inert = false));
  desk.open('terminal').api.run('fastfetch');
  desk.open('text', 2);
  desk.open('docs', 2);
  desk.open('terminal', 3).api.run('speshell theme list');
  for (const button of stage.querySelectorAll('[data-part]')) {
    button.removeAttribute('aria-pressed');
    button.addEventListener('click', () => {
      desk.use(true);
      desk.side(!hasBar());
      parts[button.dataset.part]();
    });
  }
  const either = [...stage.querySelectorAll('[data-either]')];
  either.forEach((b) => b.addEventListener('click', () => (desk.use(true), choose(b.dataset.either))));
  const values = [...stage.querySelectorAll('[data-values]')];
  const read = () => {
    values.forEach((b) => {
      const entry = setting(b.dataset);
      b.disabled = !entry;
      if (entry) b.textContent = entry.value;
    });
    either.forEach((b) => b.setAttribute('aria-pressed', (b.dataset.either === 'bar') === hasBar()));
  };
  read();
  values.forEach((b) => b.addEventListener('click', () => turn(b)));
  desk.on('file', (path) => path === desk.CONFIG && read());

  const worn = [...stage.querySelectorAll('[data-theme-id]')];
  const mark = () => worn.forEach((b) => b.setAttribute('aria-pressed', b.dataset.themeId === root.dataset.theme));
  worn.forEach((b) => b.addEventListener('click', () => desk.open('terminal').api.type('speshell theme set ' + b.dataset.themeId)));
  desk.on('theme', mark);
  mark();

  desk.on('use', () => turnOf++);
  desk.on('go', () => desk.side(!hasBar()));
  stage.querySelector('[data-next]').addEventListener('click', () => (desk.shell.calm(false), desk.go(2)));
}

/** A tap on a part, or on the bar or the dashboard, shows its picture. */
function still() {
  for (const step of steps.slice(0, 2)) {
    const picture = step.querySelector('.still');
    const buttons = [...step.querySelectorAll('[data-picture]')];
    const pick = (button) => {
      picture.src = `pictures/${button.dataset.picture}.jpg`;
      picture.alt = button.textContent;
      buttons.forEach((b) => b.setAttribute('aria-pressed', b === button));
    };
    buttons.forEach((b) => b.addEventListener('click', () => pick(b)));
    pick(buttons[0]);
  }
}

// Keep the page usable while the desktop loads, on a small screen, or if any part fails.
async function begin() {
  try {
    desk = await import('./desk.js');
    const cards = steps.map((step) => step.querySelector('.card').cloneNode(true));
    if (!(await desk.start(cards))) return;
    live();
    const shown = () => (hasBar() ? 'bar' : 'dashboard');
    const fit = () => {
      if (room.matches) {
        const seen = steps.findLastIndex((step) => step.getBoundingClientRect().top < innerHeight / 2);
        desk.go(seen + 1);
      } else {
        turnOf++;
        if (root.classList.contains('live')) steps[0].querySelector(`[data-either=${shown()}]`).click();
      }
      stage.inert = !room.matches;
      root.classList.toggle('live', room.matches);
      // What was picked from the pictures is what the desktop shows.
      const { either } = steps[0].querySelector('[data-either][aria-pressed=true]').dataset;
      if (either !== shown()) choose(either);
    };
    room.addEventListener('change', fit);
    fit();
    root.classList.add('ready');
  } catch (error) {
    console.error('The desktop could not start.', error);
  }
}

still();
if (room.matches) begin();
else room.addEventListener('change', begin, { once: true });
