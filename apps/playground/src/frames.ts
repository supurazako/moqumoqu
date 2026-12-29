const FRAME_COLORS = [
  "#1a73e8",
  "#188038",
  "#9334e6",
  "#e37400",
  "#d93025",
  "#00897b",
];

export function makeFrameSvg(seq: number): string {
  const background = FRAME_COLORS[(seq - 1) % FRAME_COLORS.length];
  const blockX = ((seq * 17) % 112) + 16;
  return [
    '<svg xmlns="http://www.w3.org/2000/svg" width="160" height="90" viewBox="0 0 160 90">',
    `<rect width="160" height="90" fill="${background}"/>`,
    '<rect x="0" y="66" width="160" height="24" fill="#000" opacity="0.16"/>',
    `<rect x="${blockX}" y="14" width="26" height="42" fill="#fff" opacity="0.28"/>`,
    `<circle cx="${blockX + 13}" cy="35" r="11" fill="none" stroke="#fff" stroke-width="3"/>`,
    '<text x="10" y="82" fill="#fff" font-family="Roboto,Arial,sans-serif" font-size="15" font-weight="700">Frame ',
    `${seq}</text>`,
    '<text x="10" y="18" fill="#fff" font-family="Roboto,Arial,sans-serif" font-size="8" opacity="0.85">MOQT frame</text>',
    "</svg>",
  ].join("");
}

export function frameImage(payload: Uint8Array): string {
  return `data:image/svg+xml;base64,${Buffer.from(payload).toString("base64")}`;
}
