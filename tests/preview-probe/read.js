/** Return a serializable observation from this document, not a second browser or a DOM replica. */
(open) => {
  const menu = document.querySelector('[aria-controls="navigation"]');
  const nav = document.querySelector('#navigation');
  if (open && menu.getClientRects().length && menu.getAttribute('aria-expanded') === 'false') menu.click();
  const bounds = nav.getBoundingClientRect();
  return {
    page: window.probePage.id,
    note: document.getElementById('note').value,
    heading: document.querySelector('h1').textContent,
    visible: document.visibilityState === 'visible' && innerWidth > 0 && innerHeight > 0,
    width: innerWidth,
    drawer: menu.getAttribute('aria-expanded') === 'true' && bounds.width > 0 &&
      bounds.left > 0 && Math.abs(bounds.right - innerWidth) < 1,
    navigation: bounds.width > 0,
    errors: window.probePage.errors,
    clicks: window.probePage.clicks,
  };
}
