const P = {
  chat: "M4 5h16v11H9l-5 4z",
  images: "M4 5h16v14H4zM4 16l5-5 4 4 3-3 4 4M15.5 9h.01",
  models: "M4 7l8-4 8 4-8 4zM4 12l8 4 8-4M4 17l8 4 8-4",
  settings: "M4 7h10M18 7h2M4 17h2M10 17h10M16 4.5v5M8 14.5v5",
  connect: "M9 7V3M15 7V3M6 7h12v4a6 6 0 0 1-12 0zM12 17v4",
  team: "M12 4v5M5 20v-5h14v5M12 9v6M9 4h6M3 20h4M17 20h4M10 20h4M12 15v5",
  plus: "M12 5v14M5 12h14",
  video: "M3 6h12v12H3zM15 10l6-3v10l-6-3",
  speech: "M5 10v4M9 6v12M13 3v18M17 8v8M21 11v2",
  library: "M4 4h7v9H4zM13 4h7v5h-7zM13 11h7v9h-7zM4 15h7v5H4z",
  send: "M12 19V5M6 11l6-6 6 6",
  stop: "M7 7h10v10H7z",
  folder: "M3 6h7l2 2h9v11H3z",
  file: "M6 3h8l4 4v14H6zM14 3v4h4",
  clip: "M8 12l6-6a3 3 0 0 1 4 4l-8 8a5 5 0 0 1-7-7l7-7",
  x: "M6 6l12 12M18 6L6 18",
  check: "M5 13l4 4L19 7",
  down: "M12 4v12M6 11l6 6 6-6M5 20h14",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5",
  pause: "M8 5v14M16 5v14",
  play: "M7 5l12 7-12 7z",
  chevron: "M9 6l6 6-6 6",
  copy: "M9 9h11v11H9zM5 15H4V4h11v1",
  undo: "M9 7L4 12l5 5M4 12h10a6 6 0 0 1 0 12",
  retry: "M20 11a8 8 0 1 0-2 6M20 4v7h-7",
  open: "M14 4h6v6M20 4l-9 9M18 14v6H4V6h6",
  search: "M11 4a7 7 0 1 0 0 14 7 7 0 0 0 0-14zM16 16l5 5",
  terminal: "M5 7l5 5-5 5M12 18h7",
  pencil: "M4 20l1-5L16 4l4 4L9 19z",
  dots: "M6 12h.01M12 12h.01M18 12h.01",
  panel: "M4 5h16v14H4zM14 5v14",
  mic: "M12 3a3 3 0 0 0-3 3v5a3 3 0 0 0 6 0V6a3 3 0 0 0-3-3zM6 11a6 6 0 0 0 12 0M12 17v4",
  share: "M12 15V3M7 8l5-5 5 5M5 13v8h14v-8",
  menu: "M4 7h16M4 12h16M4 17h10",
  phone: "M7 3h10v18H7zM11 18h2",
  brush: "M20 4L10 14M10 14a3.5 3.5 0 0 0-5 3c0 1.5-1 2-1 2 3 1.5 8 .5 8-3a3 3 0 0 0-2-2z",
  pin: "M9 3h6l-1 7 4 4H6l4-4zM12 14v7",
  fork: "M7 4v6a4 4 0 0 0 4 4h6M7 4v16M14 11l3 3-3 3",
  bolt: "M13 3L5 14h6l-1 7 8-11h-6z",
  key: "M14.500 4a5.500 5.500 0 1 0 0 11 5.500 5.500 0 0 0 0-11zM10.500 13.500L4 20M7 17l2.500 2.500M16 8.500h.01",
  cloud: "M7 18a4.500 4.500 0 0 1-.5-9A6 6 0 0 1 18 10.500a3.800 3.800 0 0 1-.5 7.500z",
  brain: "M9 4a3 3 0 0 0-3 3 3.500 3.500 0 0 0-1 6.500A3.500 3.500 0 0 0 9 19.500a2.500 2.500 0 0 0 3-2.500V6.500A2.500 2.500 0 0 0 9 4zM15 4a3 3 0 0 1 3 3 3.500 3.500 0 0 1 1 6.500 3.500 3.500 0 0 1-4 6 2.500 2.500 0 0 1-3-2.500",
  shield: "M12 3l8 3v6c0 5-3.500 8-8 9-4.500-1-8-4-8-9V6z",
  info: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 11v5M12 8v.01",
  scales: "M12 4v16M7 20h10M4 8h16M4 8l-2 6h5zM20 8l-3 6h5z",
  slash: "M4 5h16v14H4zM13.500 8.500l-3 7",
  hand: "M8 12V6a1.500 1.500 0 0 1 3 0v5V4.500a1.500 1.500 0 0 1 3 0V11V6a1.500 1.500 0 0 1 3 0v8a6 6 0 0 1-6 6c-3 0-4-1.500-6.500-5.500a1.500 1.500 0 0 1 2.500-1.700z",
  warn: "M12 4l9 16H3zM12 10v5M12 17.5v.01",
} as const;
export type IconName = keyof typeof P;
export const Icon = ({ name, size = 18 }: { name: IconName; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width={name === "dots" ? 3 : 1.7} stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
    <path d={P[name]} />
  </svg>
);

/** The app mark. The light breathes while a model is at work. */
export const Mark = ({ size = 28, lit = false }: { size?: number; lit?: boolean }) => (
  <svg class={lit ? "mark lit" : "mark"} width={size} height={size} viewBox="64 0 384 480" fill="none" aria-hidden="true">
    <path d="M256 0v176" stroke="currentColor" stroke-width="26" />
    <path d="M124 298a132 132 0 0 1 264 0z" fill="currentColor" />
    <path d="M104 304h304" stroke="currentColor" stroke-width="28" stroke-linecap="round" />
    <g class="light">
      <path d="M196 334a60 60 0 0 0 120 0z" fill="currentColor" />
      <path d="M256 424v38M166 398l-26 30M346 398l26 30" stroke="currentColor" stroke-width="24" stroke-linecap="round" />
    </g>
  </svg>
);
