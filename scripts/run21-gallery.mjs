// Local QA tool. Expects the Run 21 screenshot directories under target/run21/.
// Screenshots and the generated report stay outside source control.
import { mkdir, open, readdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const output = path.join(root, 'docs/overnight/Run21-gallery.html');
const sources = [
  { platform: 'Windows', name: 'Матрица размеров', dir: 'matrix' },
  { platform: 'Windows', name: 'Сценарии интерфейса', dir: 'screens' },
  { platform: 'Linux', name: 'Демо под Xvfb', dir: 'linux-desktop/screens' },
];
const stateNames = {
  root: 'Список хостов',
  'host-panel': 'Карточка хоста',
  'new-tab': 'Новая вкладка',
  'settings-appearance': 'Настройки оформления',
  'host-key': 'Проверка ключа хоста',
  password: 'Запрос пароля SSH',
  terminal: 'Терминал SSH',
  'saved-host': 'Сохранение хоста',
  'sftp-connect': 'Подключение SFTP',
  'sftp-list': 'Список файлов SFTP',
};

function parseName(platform, name) {
  if (platform === 'Linux') {
    const match = /^demo-(dark|light)(?:-([a-z0-9-]+))?\.png$/i.exec(name);
    if (!match) return null;
    return { theme: match[1].toLowerCase(), zoom: '', state: match[2]?.toLowerCase() ?? 'root' };
  }
  const match = /^(\d+x\d+)-(dark|light)(?:-(\d+))?-([a-z0-9-]+)\.png$/i.exec(name);
  if (!match) return null;
  const [, size, theme, zoom = '100', state] = match;
  return { size, theme: theme.toLowerCase(), zoom, state: state.toLowerCase() };
}

// The capture jobs can still be writing PNGs while the gallery is generated.
async function dimensions(filename) {
  const file = await open(filename, 'r');
  try {
    const { size } = await file.stat();
    if (size < 45) return null;
    const header = Buffer.alloc(24);
    const footer = Buffer.alloc(12);
    await file.read(header, 0, header.length, 0);
    await file.read(footer, 0, footer.length, size - footer.length);
    if (header.subarray(0, 16).toString('hex') !== '89504e470d0a1a0a0000000d49484452' ||
        footer.toString('hex') !== '0000000049454e44ae426082') return null;
    const width = header.readUInt32BE(16);
    const height = header.readUInt32BE(20);
    return width && height ? { width, height } : null;
  } finally {
    await file.close();
  }
}

async function readSource(source) {
  const dir = path.join(root, 'target/run21', source.dir);
  let entries;
  try {
    entries = await readdir(dir, { withFileTypes: true });
  } catch (error) {
    if (error.code === 'ENOENT') return [];
    throw error;
  }
  const shots = [];
  for (const entry of entries) {
    if (!entry.isFile()) continue;
    const parsed = parseName(source.platform, entry.name);
    if (!parsed) continue;
    const filename = path.join(dir, entry.name);
    let pixels;
    try {
      pixels = await dimensions(filename);
    } catch (error) {
      if (error.code === 'ENOENT') continue;
      throw error;
    }
    if (!pixels) {
      console.warn('Пропущен неполный или повреждённый PNG — ' + path.join(source.dir, entry.name));
      continue;
    }
    const url = path.relative(path.dirname(output), filename).split(path.sep).map(encodeURIComponent).join('/');
    shots.push({
      platform: source.platform,
      source: source.name,
      name: entry.name,
      url,
      ...pixels,
      ...parsed,
      size: parsed.size ?? (pixels.width + 'x' + pixels.height),
      title: stateNames[parsed.state] ?? parsed.state,
    });
  }
  return shots;
}

const collator = new Intl.Collator('ru', { numeric: true });
const shots = (await Promise.all(sources.map(readSource))).flat().sort(
  (a, b) => collator.compare(a.title, b.title) ||
    collator.compare(a.platform, b.platform) ||
    collator.compare(a.size, b.size) ||
    collator.compare(a.zoom, b.zoom) ||
    collator.compare(a.source, b.source) ||
    collator.compare(a.theme, b.theme),
);
const pairKey = (shot, theme) => JSON.stringify([shot.source, shot.platform, shot.state, shot.size, shot.zoom, theme]);
const indices = new Map(shots.map((shot, index) => [pairKey(shot, shot.theme), index]));
for (const shot of shots) {
  shot.pair = indices.get(pairKey(shot, shot.theme === 'dark' ? 'light' : 'dark')) ?? -1;
}
const manifest = JSON.stringify(shots).replaceAll('<', '\\u003c');

const html = `<!doctype html>
<html lang="ru">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Снимки Shell++ · Run 21</title>
<style>
  * { box-sizing: border-box }
  :root { color-scheme: dark; font: 16px/1.5 system-ui, sans-serif; color: #e8eff3; background: #10191f }
  body { margin: 0 }
  header { border-bottom: 1px solid #33454e; background: #15232b }
  .wrap { max-width: 90rem; margin-inline: auto; padding: 1.4rem clamp(1rem, 3vw, 2.5rem) }
  h1 { margin: .15rem 0 0; font-size: clamp(1.9rem, 5vw, 3.25rem); letter-spacing: -.045em; line-height: 1.05 }
  .product { color: #9de7d1; font-weight: 650; margin: 0 0 .55rem }
  h2 { font-size: 1.3rem; margin: 0 }
  .muted, small { color: #b7c8d0 }
  header p:last-child { margin-bottom: .15rem }
  .filters { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 10rem), 1fr)); gap: .75rem }
  label { display: grid; gap: .25rem; min-width: 0; font-size: .9rem }
  input, select, button {
    min-height: 2.75rem; min-width: 0; border: 1px solid #4d6671; border-radius: .55rem;
    background: #1d2d36; font: inherit; color: #e8eff3; padding: .45rem .7rem;
  }
  input, select { font-size: 1rem; width: 100% }
  button { cursor: pointer }
  button:hover, button[aria-pressed=true] { border-color: #9de7d1; background: #244843 }
  button:disabled { opacity: .48; cursor: default }
  :focus-visible { outline: 2px solid #a8ffe5; outline-offset: 3px }
  .bar, .tools { display: flex; flex-wrap: wrap; align-items: center; gap: .6rem }
  .bar { margin-block: 1rem; justify-content: space-between }
  .counts { margin: 0; font-variant-numeric: tabular-nums }
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 19rem), 1fr)); gap: 1rem }
  .card { min-width: 0; background: #17262e; border: 1px solid #33454e; border-radius: .8rem; overflow: hidden }
  .thumb {
    border: 0; border-radius: 0; padding: 0; width: 100%; display: block;
    background: #0c1419; aspect-ratio: 16 / 10;
  }
  .thumb:focus-visible { outline-offset: -3px }
  .thumb img { display: block; width: 100%; height: 100%; object-fit: contain }
  .detail { padding: .7rem .85rem; display: grid; gap: .25rem; overflow-wrap: anywhere }
  .detail strong { line-height: 1.25 }
  .empty { border: 1px dashed #4d6671; border-radius: .65rem; padding: 1rem }
  dialog {
    width: min(94vw, 94rem); max-width: none; max-height: 92dvh; padding: clamp(.7rem, 2vw, 1.5rem);
    border: 1px solid #4d6671; border-radius: .8rem; background: #10191f; color: inherit;
  }
  dialog::backdrop { background: rgb(2 7 11 / .85) }
  dialog .bar { margin: 0 0 .75rem }
  dialog .counts { margin-top: .2rem }
  dialog h2, figcaption { overflow-wrap: anywhere }
  .preview { display: grid; gap: .7rem; grid-template-columns: minmax(0, 1fr) }
  .preview.paired { grid-template-columns: repeat(2, minmax(0, 1fr)) }
  figure { margin: 0; min-width: 0; background: #17262e; border-radius: .6rem; padding: .5rem }
  figure img { display: block; width: 100%; height: auto; max-height: 68dvh; object-fit: contain }
  figcaption { padding: .4rem .1rem 0; font-size: .9rem }
  figcaption a { color: #9de7d1; text-underline-offset: .15em }
  [hidden] { display: none !important }
  @media (max-width: 44rem) {
    .preview.paired { grid-template-columns: minmax(0, 1fr) }
  }
</style>
</head>
<body>
<header>
  <div class="wrap">
    <p class="product">Shell++ · Run 21</p>
    <h1>Галерея снимков</h1>
    <p class="muted">Матрица размеров окна, сценарии интерфейса Windows и демо Linux под Xvfb.</p>
  </div>
</header>
<main class="wrap">
  <noscript><p>Для фильтров и просмотра снимков требуется JavaScript.</p></noscript>
  <div id="gallery" hidden>
    <form id="filters">
      <div class="filters">
        <label>Поиск <input id="query" type="search" placeholder="Например, SFTP"></label>
        <label>Платформа <select id="platform"></select></label>
        <label>Тема <select id="theme"></select></label>
        <label>Размер <select id="size"></select></label>
        <label>Масштаб <select id="zoom"></select></label>
        <label>Состояние <select id="state"></select></label>
      </div>
      <div class="bar">
        <p id="counts" class="counts" role="status"></p>
        <button type="reset">Сбросить фильтры</button>
      </div>
    </form>
    <div id="grid" class="grid"></div>
    <p id="empty" class="empty" hidden></p>
  </div>
</main>
<dialog id="viewer" aria-labelledby="viewer-title">
  <div class="bar">
    <div>
      <h2 id="viewer-title"></h2>
      <p class="counts muted" id="position" aria-live="polite"></p>
    </div>
    <div class="tools">
      <button id="prev" type="button" aria-label="Предыдущий кадр" title="Стрелка влево">←</button>
      <button id="next" type="button" aria-label="Следующий кадр" title="Стрелка вправо">→</button>
      <button id="compare" type="button" aria-pressed="false">Сравнить темы</button>
      <button id="close" type="button" title="Esc" autofocus>Закрыть</button>
    </div>
  </div>
  <div id="preview" class="preview"></div>
</dialog>
<script type="application/json" id="manifest">${manifest}</script>
<script>
  const $ = (id) => document.getElementById(id);
  const shots = JSON.parse($('manifest').textContent);
  const collator = new Intl.Collator('ru', { numeric: true });
  const number = new Intl.NumberFormat('ru');
  const themeName = { dark: 'Тёмная', light: 'Светлая' };
  const sizeName = (size) => size.replace('x', ' × ');
  const zoomName = (zoom) => zoom ? zoom + ' %' : 'Не указан';
  const selectors = {
    platform: (shot) => shot.platform,
    theme: (shot) => themeName[shot.theme],
    size: (shot) => sizeName(shot.size),
    zoom: (shot) => zoomName(shot.zoom),
    state: (shot) => shot.title,
  };
  const fields = Object.keys(selectors);
  const cards = [];
  const viewer = $('viewer');
  let visible = [];
  let current = 0;
  let comparing = false;

  function node(tag, className, value) {
    const element = document.createElement(tag);
    if (className) element.className = className;
    if (value) element.textContent = value;
    return element;
  }

  function screenshot(shot) {
    const img = node('img');
    img.width = shot.width;
    img.height = shot.height;
    img.alt = shot.title + ' · ' + themeName[shot.theme] + ' тема';
    return img;
  }

  function description(shot) {
    return [shot.platform, themeName[shot.theme] + ' тема', sizeName(shot.size),
      shot.zoom ? zoomName(shot.zoom) : 'Масштаб не указан', shot.source].join(' · ');
  }

  for (const field of fields) {
    const options = new Map(shots.map((shot) => [shot[field], selectors[field](shot)]));
    $(field).add(new Option('Все', '*'));
    for (const [value, label] of [...options].sort((a, b) => collator.compare(a[1], b[1]))) {
      $(field).add(new Option(label, value));
    }
  }

  const list = document.createDocumentFragment();
  for (const [index, shot] of shots.entries()) {
    const card = node('article', 'card');
    const button = node('button', 'thumb');
    button.type = 'button';
    button.setAttribute('aria-label', 'Открыть кадр · ' + shot.title + ' · ' + description(shot));
    const img = screenshot(shot);
    img.loading = 'lazy';
    img.decoding = 'async';
    img.src = shot.url;
    button.append(img);
    button.addEventListener('click', () => {
      current = visible.indexOf(index);
      comparing = false;
      show();
      viewer.showModal();
    });
    const detail = node('div', 'detail');
    detail.append(node('strong', '', shot.title), node('small', '', description(shot)));
    card.append(button, detail);
    cards.push(card);
    list.append(card);
  }
  $('grid').append(list);

  function normalize(value) {
    return value.toLocaleLowerCase('ru').replaceAll('ё', 'е');
  }

  function update() {
    const terms = normalize($('query').value).trim().split(/\\s+/).filter(Boolean);
    const selected = fields.map((field) => [field, $(field).value]);
    visible = [];
    for (const [index, shot] of shots.entries()) {
      const info = normalize([shot.title, shot.name, shot.state.replaceAll('-', ' '), description(shot)].join(' '));
      const match = terms.every((term) => info.includes(term)) &&
        selected.every(([field, value]) => value === '*' || shot[field] === value);
      cards[index].hidden = !match;
      if (match) visible.push(index);
    }
    const groups = new Set(visible.flatMap((index) => {
      const pair = shots[index].pair;
      return pair < 0 ? [] : [Math.min(index, pair)];
    }));
    $('counts').textContent = 'Кадры ' + number.format(visible.length) + ' из ' +
      number.format(shots.length) + ' · Пар тем доступно ' + number.format(groups.size);
    $('empty').hidden = visible.length > 0;
    $('empty').textContent = shots.length ? 'По этим фильтрам кадров нет.' : 'Снимки пока не найдены.';
  }
  $('filters').addEventListener('submit', (event) => event.preventDefault());
  $('filters').addEventListener('input', update);
  $('filters').addEventListener('reset', () => requestAnimationFrame(update));
  update();
  $('gallery').hidden = false;

  function figure(shot) {
    const frame = node('figure');
    const img = screenshot(shot);
    img.src = shot.url;
    const caption = node('figcaption', '', themeName[shot.theme] + ' тема · ');
    const link = node('a', '', 'Открыть PNG');
    link.href = shot.url;
    link.target = '_blank';
    link.rel = 'noopener';
    link.title = shot.name;
    caption.append(link);
    frame.append(img, caption);
    return frame;
  }

  function show() {
    const shot = shots[visible[current]];
    const canCompare = shot.pair >= 0;
    const paired = comparing && canCompare;
    const displayed = paired ? [shot, shots[shot.pair]].sort(
      (a, b) => a.theme.localeCompare(b.theme),
    ) : [shot];
    $('viewer-title').textContent = shot.title;
    $('position').textContent = (current + 1) + ' / ' + visible.length + ' · ' + description(shot);
    $('prev').disabled = current === 0;
    $('next').disabled = current === visible.length - 1;
    $('compare').disabled = !canCompare;
    $('compare').setAttribute('aria-pressed', paired);
    $('preview').classList.toggle('paired', paired);
    $('preview').replaceChildren(...displayed.map(figure));
  }

  function step(delta) {
    const next = current + delta;
    if (next < 0 || next >= visible.length) return;
    current = next;
    show();
  }
  $('prev').addEventListener('click', () => step(-1));
  $('next').addEventListener('click', () => step(1));
  $('compare').addEventListener('click', () => {
    comparing = !comparing;
    show();
  });
  $('close').addEventListener('click', () => viewer.close());
  viewer.addEventListener('keydown', (event) => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
      event.preventDefault();
      step(event.key === 'ArrowLeft' ? -1 : 1);
    }
  });
</script>
</body>
</html>
`;

if (shots.length === 0) {
  throw new Error('No Run 21 screenshots found in target/run21/{matrix,screens,linux-desktop/screens}');
}
await mkdir(path.dirname(output), { recursive: true });
await writeFile(output, html, 'utf8');
console.log(path.relative(root, output));
for (const source of sources) {
  const count = shots.filter((shot) => shot.source === source.name).length;
  console.log(source.name + ' (' + source.platform + ') — ' + count);
}
console.log('Всего кадров — ' + shots.length + ', пар тем — ' + shots.filter((shot) => shot.theme === 'dark' && shot.pair >= 0).length);
