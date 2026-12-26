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

function setting(button) {
  const text = desk.shell.read(desk.CONFIG);
  const { section, key } = button.dataset;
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
  const entry = setting(button);
  if (entry) entry.set(button.dataset.values.split(' ').find((v) => v !== entry.value));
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
  dashboard: show('dashboard open'),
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
  stage.querySelectorAll('[inert].config, [inert].themes').forEach((el) => (el.inert = false));
  desk.open('terminal').api.run('fastfetch');
  desk.open('text', 2);
  desk.open('docs', 2);
  desk.open('terminal', 3).api.run('speshell theme list');
  for (const button of stage.querySelectorAll('[data-part]')) {
    button.removeAttribute('aria-pressed');
    button.addEventListener('click', () => {
      desk.use(true);
      parts[button.dataset.part]();
    });
  }
  const values = [...stage.querySelectorAll('[data-values]')];
  const read = () => values.forEach((b) => {
    const entry = setting(b);
    b.disabled = !entry;
    if (entry) b.textContent = entry.value;
  });
  read();
  values.forEach((b) => b.addEventListener('click', () => turn(b)));
  desk.on('file', (path) => path === desk.CONFIG && read());

  const worn = [...stage.querySelectorAll('[data-theme-id]')];
  const mark = () => worn.forEach((b) => b.setAttribute('aria-pressed', b.dataset.themeId === root.dataset.theme));
  worn.forEach((b) => b.addEventListener('click', () => desk.open('terminal').api.type('speshell theme set ' + b.dataset.themeId)));
  desk.on('theme', mark);
  mark();

  desk.on('use', () => turnOf++);
  stage.querySelector('[data-next]').addEventListener('click', () => desk.go(2));
}

/** A tap on a part shows its picture. */
function still() {
  const picture = document.querySelector('#parts .still');
  const buttons = [...document.querySelectorAll('[data-part]')];
  const pick = (button) => {
    picture.src = `pictures/${button.dataset.part}.jpg`;
    picture.alt = button.textContent;
    buttons.forEach((b) => b.setAttribute('aria-pressed', b === button));
  };
  buttons.forEach((b) => b.addEventListener('click', () => pick(b)));
  pick(buttons[0]);
}

// Keep the page usable while the desktop loads, on a small screen, or if any part fails.
async function begin() {
  try {
    desk = await import('./desk.js');
    const cards = steps.map((step) => step.querySelector('.card').cloneNode(true));
    if (!(await desk.start(cards))) return;
    live();
    const fit = () => {
      if (room.matches) {
        const seen = steps.findLastIndex((step) => step.getBoundingClientRect().top < innerHeight / 2);
        desk.go(seen + 1);
      } else {
        turnOf++;
      }
      stage.inert = !room.matches;
      root.classList.toggle('live', room.matches);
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
