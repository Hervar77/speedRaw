// Slider for before and after, and the choice of film looks. Nothing is stored or sent.

const compare = document.querySelector('.compare');
if (compare) {
  const range = compare.querySelector('input');
  const path = compare.querySelector('path');
  const read = (name) => compare.dataset[name].split(',').map(Number);
  const [before, after] = [read('before'), read('after')];

  const show = () => {
    const share = range.value / 100;
    compare.style.setProperty('--place', `${range.value}%`);
    // The histogram belongs to the picture as it is visible right now.
    const mixed = after.map((value, i) => before[i] * share + value * (1 - share));
    const top = Math.max(...mixed);
    const step = 128 / (mixed.length - 1);
    const line = mixed.map((value, i) => `L${(i * step).toFixed(2)} ${(56 - (value / top) * 52).toFixed(2)}`);
    path.setAttribute('d', `M0 56${line.join('')}L128 56Z`);
  };
  range.addEventListener('input', show);
  show();
}

const look = document.querySelector('img.look');
for (const button of document.querySelectorAll('.choices button')) {
  button.addEventListener('click', () => {
    look.src = `/assets/look-${button.value}.webp`;
    for (const other of button.parentElement.children) {
      other.setAttribute('aria-pressed', String(other === button));
    }
  });
  // Loaded as soon as somebody shows interest, so that switching does not flicker.
  button.addEventListener('pointerenter', () => { new Image().src = `/assets/look-${button.value}.webp`; }, { once: true });
}
