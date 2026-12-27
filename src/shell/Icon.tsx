/** Compact stroke icons for the desktop toolbars. All artwork is local. */
const paths = {
  left: 'M4 4h16a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1ZM9 4v16',
  main: 'M5 4h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H9l-5 3v-3a2 2 0 0 1-1-2V6a2 2 0 0 1 2-2ZM7 9h10M7 13h6',
  parallel: 'M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6ZM18 9a9 9 0 0 1-9 9',
  conversations: 'M3 11a9 9 0 1 1 2.5 7M3 5v6h6M12 7v5l3.5 2',
  newChat: 'M13 4H5a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2h13a2 2 0 0 0 2-2v-8M10 14l1-4 8-8 3 3-8 8-4 1Z',
  right: 'M4 4h16a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1ZM15 4v16',
  folder: 'M3 17V6a2 2 0 0 1 2-2h5l2 3h6a2 2 0 0 1 2 2v1M3 18l2-7h17l-2 7a2 2 0 0 1-2 1H5a2 2 0 0 1-2-1Z',
  add: 'M3 17V6a2 2 0 0 1 2-2h5l2 3h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2ZM12 10v6m-3-3h6',
  search: 'M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0ZM16 16l5 5',
  chevron: 'm9 6 6 6-6 6',
  preview: 'M3 5h18v14H3zM3 9h18M6 7h.1M9 7h.1M8 19v2m8-2v2',
  browser: 'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM3 12h18M12 3c3 3 4 6 4 9s-1 6-4 9c-3-3-4-6-4-9s1-6 4-9Z',
  office: 'M13 18H5a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v2M8 21h5m-3-3v3m6-10h5v10h-5z',
  user: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM15 10a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM6 18q6-6 12 0',
  pin: 'M9 3h10l-2 3-1 6 3 3H5l3-3 1-6-2-3h2Zm3 12v6',
  edit: 'm4 16 12-12 4 4L8 20l-5 1 1-5Zm10-10 4 4',
  remove: 'M5 12h14',
  cloud: 'M6.5 18.5H17a5 5 0 0 0 0-10 6 6 0 0 0-11.5 1 4.55 4.55 0 0 0 1 9Z',
  archive: 'M3 4h18v4H3zM5 8v12h14V8M10 12h4',
  gear: 'm10 3 .5-1h3L14 4l2 1 2-1 2 2-1 2 1 2 2 .5v3l-2 .5-1 2 1 2-2 2-2-1-2 1-.5 2h-3l-.5-2-2-1-2 1-2-2 1-2-1-2-2-.5v-3L4 10l1-2-1-2 2-2 2 1 2-1zM15.5 12a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0Z',
  close: 'M6 6l12 12M18 6 6 18',
  wrap: 'M4 6h16M4 12h13a3 3 0 0 1 0 6h-4m2-2.5L12.5 18l2.5 2.5M4 18h4',
  code: 'm8 6-6 6 6 6M16 6l6 6-6 6M14 4l-4 16',
  copy: 'M9 9h11v11H9zM15 9V4H4v11h5',
  attach: 'm20 11-8.5 8.5a5 5 0 0 1-7-7L13 4a3.4 3.4 0 0 1 5 5l-8.5 8.5a1.7 1.7 0 0 1-2.5-2.5L15 7.5',
  actual: 'M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7',
  external: 'M14 4h6v6M20 4l-9 9M18 14v6H4V6h6',
  file: 'M5 3h9l5 5v13H5zM14 3v5h5M9 12h6M9 16h5',
  changes: 'M5 3h11l3 3v15H5zM9 10h6m-3-3v6m-3 3h6',
  download: 'M4 4h16v12H4zM9 20h6M12 7v6m-3-3 3 3 3-3',
  retry: 'M3 11a9 9 0 1 1 2 7M3 5v6h6',
  expand: 'm5 5 5 5m-5 0h5V5m9 14-5-5m5 0h-5v5',
  check: 'm4 12 5 5L20 6',
  sun: 'M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5',
  moon: 'M20.5 14A9 9 0 0 1 10 3.5 9 9 0 1 0 20.5 14Z',
  palette: 'M21 11a9 9 0 1 0-9 10c4 0-1-6 3-6h3q3 0 3-4ZM7 11h.5M10 7h.5M15 8h.5M7 15h.5',
  language: 'M3 6h11M8 3v3m3 0q-1 8-8 11M5 9q2 4 6 6m1 5 4.5-11L21 20m-7-4h5',
  feedback: 'M3 5h18v13H9l-6 4Zm5 5h8m-8 4h5',
  general: 'M3 7h5m4 0h9M3 17h10m4 0h4M12 7a2 2 0 1 1-4 0 2 2 0 0 1 4 0Zm5 10a2 2 0 1 1-4 0 2 2 0 0 1 4 0Z',
  provider: 'M14 2 5 14h6l-1 8 9-12h-6z',
  shield: 'M12 3 5 6v5.5c0 4.3 2.9 7.7 7 9.5 4.100-1.800 7-5.200 7-9.5V6zM9 12l2 2 4-4',
  tools: 'm14 5 3-3 5 5-3 3m-4-4-5 5m3 3 5-5M5 14l-3 3 5 5 3-3m-4-4 5-5m3 3-5 5',
  keyboard: 'M2 6h20v13H2zM5 10h1m3 0h1m3 0h1m3 0h1M5 13h1m3 0h1m3 0h1m3 0h1M8 16h8',
  info: 'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM12 11v5m0-9v.5',
  turn: 'M4 3h7v11H4zM14 13h7v7H10v-3M15 4a5 5 0 0 1 5 5m-2-2 2 2 2-2',
  plus: 'M12 4v16M4 12h16',
  more: 'M5.5 12a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0M11.25 12a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0M17 12a.75.75 0 1 0 1.5 0a.75.75 0 1 0-1.5 0',
};

export type IconName = keyof typeof paths;

/** Use the surrounding control's text colour and accessible label. */
export function Icon({ name, size = 16 }: { name: IconName; size?: number }) {
  return <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor"
    strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
    <path d={paths[name]} />
  </svg>;
}
