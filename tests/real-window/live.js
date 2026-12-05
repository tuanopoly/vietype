// webhost.exe runs this script in a page from the internet, for the "editors" part of
// RealWindowTest.cs. It finds the editor of the page, gives it the focus and shows its text
// in the window title, as page.html does: vietype-live|<state>|<text>|. The state is "r"
// while the editor has the focus. A space shows as "_" and a new line as "~". The script
// sends nothing anywhere. RealWindowTest.cs puts the CSS selector of the editor in place of
// %SELECTOR%.
(() => {
  const selector = '%SELECTOR%';
  const main = window.top === window;
  // U+00A0 is a space to the reader. U+200B and U+FEFF are marks that some editors keep in
  // an empty line; they show nothing.
  const clean = s => (s || '').replace(/ /g, ' ').replace(/[​﻿]/g, '')
    .replace(/\r?\n/g, '~').replace(/\|/g, '/').replace(/ /g, '_');
  let state = '-', text = '', asked = false;
  const paint = () => {
    const title = 'vietype-live|' + state + '|' + text + '|';
    if (document.title !== title) document.title = title;
  };
  if (main) addEventListener('message', e => {
    if (e.data && e.data.vietype === 1) { state = e.data.state; text = e.data.text; paint(); }
  });
  setInterval(() => {
    const el = document.querySelector(selector);
    if (!el) { if (main) paint(); return; }
    if (!asked && document.readyState === 'complete') { asked = true; el.focus(); }
    const active = document.activeElement;
    const now = active && (active === el || el.contains(active)) ? 'r' : 'found';
    const value = clean(el.innerText);
    if (main) { state = now; text = value; paint(); }
    else window.top.postMessage({ vietype: 1, state: now, text: value }, '*');
  }, 100);
})();
