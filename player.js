const tour = document.querySelector('.tour');
const views = tour.querySelectorAll('button');
for (const item of views) {
  item.onclick = () => {
    tour.dataset.current = item.dataset.view;
    for (const other of views) other.setAttribute('aria-pressed', other === item);
  };
}

const dialog = document.querySelector('dialog');
const video = dialog.querySelector('video');
const chapters = document.querySelector('#chapters');
const demo = [
  ['clipboard', 2.76, 'Who copies the script?'],
  ['script', 8.82, 'Save the line on a task'],
  ['setup', 12.74, 'Connect Codex'],
  ['note', 18.11, 'Read the direction']
];
const walkthrough = [
  ['handoff', 17.57, 'Hand off the script', 36.6],
  ['connect', 22.17, 'Connect a fresh chat', 41.2],
  ['access', 33.04, 'Approve the voice tool', 52.07],
  ['editor', 45.61, 'Pass the job to the editor', 67.57]
];
const play = () => video.play().catch(() => video.focus());
function openFilm(cut, hash, start) {
  const quick = cut === 'demo';
  const full = cut === 'full';
  const file = quick ? 'Zack-Last-Line' : full ? 'Zack-Same-Job' : 'Zack-Same-Job-60';
  const scenes = quick ? demo : walkthrough;
  video.pause();
  video.classList.toggle('long', !quick);
  video.poster = quick ? 'last-line.webp' : 'Same-Job-Player.jpg';
  video.src = file + '.mp4';
  video.replaceChildren();
  for (const [lang, label] of [['en','English'],['de','Deutsch']]) {
    const track = document.createElement('track');
    track.kind = lang === 'en' ? 'captions' : 'subtitles';
    track.srclang = lang;
    track.label = label;
    track.src = file + '.' + lang + '.vtt';
    video.append(track);
    document.getElementById(lang).href = file + '.' + lang + '.srt';
  }
  document.querySelector('#download').href = video.src;
  document.querySelector('#title').textContent = quick ? 'The Last Line' : 'New chat. Same job.';
  document.querySelector('#disclosure').textContent = quick
    ? 'Demo workspace with two agent accounts. Animated chats and a voiceover generated with ElevenLabs.'
    : 'Demo workspace. The request for voiceover access is a re-creation.';
  for (const tab of dialog.querySelectorAll('[data-film]')) {
    if (tab.dataset.film === cut) tab.setAttribute('aria-current', 'page');
    else tab.removeAttribute('aria-current');
  }
  chapters.replaceChildren();
  for (const [id, shortTime, title, longTime] of scenes) {
    const seconds = full ? longTime : shortTime;
    const button = document.createElement('button');
    const label = document.createElement('span');
    label.textContent = Math.floor(seconds/60) + ':' + String(Math.floor(seconds%60)).padStart(2,'0');
    button.append(label, title);
    button.dataset.start = seconds;
    button.onclick = () => {
      history.replaceState(null, '', '?cut=' + cut + '#' + id);
      video.currentTime = seconds;
      play();
      if (video.getBoundingClientRect().top < 0) video.scrollIntoView({block:'start'});
    };
    chapters.append(button);
    if (hash === id) {
      video.preload = 'metadata';
      video.currentTime = seconds;
    }
  }
  if (!dialog.open) dialog.showModal();
  dialog.scrollTop = 0;
  if (start) play();
}
video.ontimeupdate = () => {
  const active = Array.from(chapters.children).reverse().find(item => video.currentTime >= Number(item.dataset.start));
  for (const button of chapters.children) {
    if (button === active) button.setAttribute('aria-current', 'time');
    else button.removeAttribute('aria-current');
  }
};
function followLink() {
  const hash = location.hash.slice(1);
  const cut = new URLSearchParams(location.search).get('cut');
  if (['demo','short','full'].includes(cut)) openFilm(cut, hash, false);
  else if (walkthrough.some(([id]) => id === hash)) openFilm('short', hash, false);
  else if (demo.some(([id]) => id === hash)) openFilm('demo', hash, false);
  else dialog.close();
}
for (const link of document.querySelectorAll('[data-film]')) {
  link.onclick = event => {
    if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    const cut = link.dataset.film;
    history.replaceState(null, '', '?cut=' + cut);
    openFilm(cut, '', true);
  };
}
dialog.querySelector('.close').onclick = () => dialog.close();
dialog.onclick = event => {
  if (event.target === dialog) dialog.close();
};
dialog.onclose = () => {
  video.pause();
  history.replaceState(null, '', location.pathname);
};
followLink();
window.addEventListener('hashchange', followLink);

const sky = document.createElement('canvas');
document.querySelector('.space').append(sky);
const ctx = sky.getContext('2d');
const stars = Array.from({length:460}, () => [Math.random(),Math.random(),Math.random()**3]);
new ResizeObserver(() => {
  sky.width = sky.clientWidth * 2;
  sky.height = sky.clientHeight * 2;
  for (const [x,y,size] of stars) {
    ctx.fillStyle = 'rgba(230,241,255,' + (.18 + .62 * size) + ')';
    ctx.beginPath();
    ctx.arc(x*sky.width,y*sky.height,.65+1.9*size,0,Math.PI*2);
    ctx.fill();
  }
}).observe(sky);
