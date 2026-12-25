// The windows on the desktop beside the page's own: a terminal for the shell's commands, a browser with
// the docs, and somewhere to type.
import { on, shell } from './desk.js';

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const root = document.documentElement;

// ── Terminal ────────────────────────────────────────────────

const HOME = '/home/you';
const path = (p = '') => (p.startsWith('/') ? p : `${HOME}/${p.replace(/^~?\/?/, '')}`).replace(/\/$/, '');

function fetched() {
  const el = document.createElement('div');
  el.className = 'fetch';
  const { theme } = root.dataset;
  const name = shell.msg('theme list').split('\n').map((l) => l.split('\t')).find(([id]) => id === theme)?.[1];
  const facts = { OS: 'Arch Linux', WM: 'Hyprland', Shell: 'Speshell', Theme: name, Memory: '@MEMORY@ MiB', CPU: '0% at rest' };
  const colors = ['red', 'peach', 'yellow', 'green', 'teal', 'sky', 'blue', 'pink'];
  el.innerHTML = `<img src="themes/${theme}.svg" alt=""><dl>${Object.entries(facts).map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join('')}</dl><p>${colors.map((c) => `<i style="background:var(--${c})"></i>`).join('')}</p>`;
  return el;
}

function answer(line) {
  const [name, ...args] = line.split(/\s+/);
  const rest = args.join(' ');
  switch (name) {
    case 'speshell': return shell.cli(rest);
    case 'fastfetch': return fetched();
    case 'help': return 'speshell  fastfetch  ls  cat  clear  exit';
    case 'ls': return shell.list(path(args.find((a) => !a.startsWith('-')))).filter((n) => !n.startsWith('.') || /^-\w*a/.test(rest)).join('  ');
    case 'cat': return shell.read(path(rest))?.trimEnd() ?? `cat: ${rest}: No such file or directory`;
    case 'sudo': case 'pacman': case 'paru': case 'yay': case 'speshell-system': return 'That one is for your own computer.';
    default: return `${name}: command not found`;
  }
}

function terminal(el, close) {
  el.innerHTML = '<div role="log"></div><label><b>❯</b><input spellcheck="false" autocomplete="off" autocapitalize="off" aria-label="Command"></label>';
  const [log, field] = [el.querySelector('div'), el.querySelector('input')];
  const past = [];
  let at = 0;
  const print = (what, kind = 'p') => {
    let line = what;
    if (typeof what === 'string') {
      line = document.createElement(kind);
      line.textContent = what;
    }
    log.append(line);
    el.scrollTop = el.scrollHeight;
  };
  const run = (text) => {
    const line = text.trim();
    if (!line) return;
    field.value = '';
    at = past.push(line);
    if (line === 'clear') return log.replaceChildren();
    if (line === 'exit') return close();
    print(line, 'h4');
    const out = answer(line);
    if (out) print(out);
  };
  field.addEventListener('keydown', (e) => {
    const step = { ArrowUp: -1, ArrowDown: 1 }[e.key];
    if (e.key === 'Enter') run(field.value);
    if (!step) return;
    e.preventDefault();
    at = Math.max(0, Math.min(past.length, at + step));
    field.value = past[at] ?? '';
  });
  el.addEventListener('click', () => getSelection().isCollapsed && field.focus({ preventScroll: true }));
  let turn = 0;
  return {
    run,
    insert: (text) => (field.value += text),
    /** Types a command as someone at the keyboard would. */
    async type(line) {
      const mine = ++turn;
      for (let n = 1; n <= line.length; n++) {
        field.value = line.slice(0, n);
        await wait(38);
        if (mine !== turn) return;
      }
      await wait(260);
      if (mine === turn) run(line);
    },
  };
}

// ── Browser ─────────────────────────────────────────────────

function docs(el) {
  el.innerHTML = '<p>speshell.vcoscrato.com/docs</p><iframe src="docs.html" title="Docs"></iframe>';
  const frame = el.querySelector('iframe');
  const wear = () => frame.contentDocument && (frame.contentDocument.documentElement.style.cssText = root.style.cssText + ';overscroll-behavior: contain');
  frame.addEventListener('load', () => {
    wear();
    for (const link of frame.contentDocument.querySelectorAll('a:not([href^="#"])')) link.target = link.getAttribute('href') === './' ? '_self' : '_blank';
    frame.contentDocument.querySelector('a[href="./"]').removeAttribute('href');
  });
  on('theme', wear);
  // The wheel turns the page's screens until the docs are clicked.
  el.addEventListener('click', () => el.classList.add('held'));
  document.addEventListener('pointermove', (e) => el.contains(e.target) || el.classList.remove('held'));
  return {};
}

// ── Somewhere to type ───────────────────────────────────────

function text(el) {
  el.innerHTML = '<textarea spellcheck="false" placeholder="Type, paste or dictate here" aria-label="Text"></textarea>';
  const field = el.querySelector('textarea');
  return {
    async insert(words) {
      if (field.value && !/\s$/.test(field.value)) field.value += '\n';
      for (const word of words.split(/(?<= )/)) {
        field.value += word;
        field.scrollTop = field.scrollHeight;
        await wait(18);
      }
    },
  };
}

/** Each has its share of the height beside others, and its size alone. */
export const apps = {
  terminal: { title: 'Terminal', share: 2, alone: [640, 356], make: terminal },
  docs: { title: 'Docs', share: 4, alone: [1200, 1200], make: docs },
  text: { title: 'Text', share: 1, alone: [640, 180], make: text },
};
